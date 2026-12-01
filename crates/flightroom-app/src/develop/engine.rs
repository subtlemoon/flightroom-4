//! The Develop engine on its own thread: opens a photo as 3.x's Develop does
//! (the RAW file decoded, a 2048 px overview on the graphics card) and draws
//! the view, the latest settings only, so dragging a slider never queues up.

use flightroom_core::raw::Raw;
use flightroom_engine::color::{self, TempTint};
use flightroom_engine::export::{self, Regions};
use flightroom_engine::gpu::Gpu;
use flightroom_engine::info::Info;
use flightroom_engine::params::Settings;
use flightroom_engine::render::{self, Geometry, Renderer, Source};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

/// Where the view is: the whole photo fitted, or a part of it at `k` (1 = full size).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Fit,
    Part { k: f64, tx: u32, ty: u32 },
}

pub enum Job {
    Open { id: String, path: PathBuf, sidecar: Option<String> },
    Draw { gen: u64, id: String, s: Box<Settings>, w: u32, h: u32, place: Place },
}

pub struct Opened {
    pub id: String,
    pub as_shot: TempTint,
    pub settings: Settings,
    /// Why 4.0 can't show this photo's edits right yet (masks, a look, Retouch layers).
    pub problem: Option<String>,
    /// The developed frame's full size (oriented, cropped).
    pub frame: [f64; 2],
    pub camera: String,
}

pub enum Done {
    Opened(Box<Opened>),
    /// RGBA, top row first; `full`: the whole picture's size at this scale.
    Drawn { gen: u64, id: String, w: u32, h: u32, rgba: Vec<u8>, place: Place, full: [u32; 2] },
    Failed { id: String, err: String },
    Graphics(String),
}

pub struct Engine {
    tx: Sender<Job>,
    pub rx: Receiver<Done>,
}

struct Photo {
    id: String,
    raw: Raw,
    info: Info,
    geo: Geometry,
}

/// The RAW file's parts, the last one kept (panning asks for much the same part again and again).
struct Parts<'a> {
    raw: &'a Raw,
    last: &'a mut Option<([usize; 6], Source)>,
}

impl Regions for Parts<'_> {
    fn part(&mut self, x: usize, y: usize, w: usize, h: usize, ow: usize, oh: usize) -> Result<Source, String> {
        let key = [x, y, w, h, ow, oh];
        if let Some((k, s)) = self.last.as_ref() {
            if *k == key {
                return Ok(Source { w: s.w, h: s.h, data: s.data.clone() });
            }
        }
        let s = (&mut &*self.raw).part(x, y, w, h, ow, oh)?;
        *self.last = Some((key, Source { w: s.w, h: s.h, data: s.data.clone() }));
        Ok(s)
    }
}

impl Engine {
    pub fn start(ctx: egui::Context) -> Engine {
        let (tx, jobs) = channel::<Job>();
        let (done, rx) = channel::<Done>();
        std::thread::Builder::new()
            .name("develop".into())
            .spawn(move || run(jobs, done, ctx))
            .expect("develop thread");
        Engine { tx, rx }
    }

    pub fn send(&self, j: Job) {
        let _ = self.tx.send(j);
    }
}

fn run(jobs: Receiver<Job>, done: Sender<Done>, ctx: egui::Context) {
    let gpu = match Gpu::new(false).or_else(|_| Gpu::new(true)) {
        Ok(g) => g,
        Err(e) => {
            let _ = done.send(Done::Graphics(e));
            return;
        }
    };
    let _ = done.send(Done::Graphics(gpu.adapter_name.clone()));
    let gpu: &'static Gpu = Box::leak(Box::new(gpu));
    let mut ren = Renderer::new(gpu, false);
    let mut photo: Option<Photo> = None;
    let mut last_part: Option<([usize; 6], Source)> = None;
    while let Ok(first) = jobs.recv() {
        // Only the newest photo and the newest drawing matter.
        let mut open = None;
        let mut draw = None;
        for j in std::iter::once(first).chain(jobs.try_iter()) {
            match j {
                Job::Open { .. } => {
                    open = Some(j);
                    draw = None;
                }
                Job::Draw { .. } => draw = Some(j),
            }
        }
        if let Some(Job::Open { id, path, sidecar }) = open {
            photo = None;
            last_part = None;
            match open_photo(&mut ren, &id, &path, sidecar.as_deref()) {
                Ok((p, o)) => {
                    photo = Some(p);
                    let _ = done.send(Done::Opened(Box::new(o)));
                }
                Err(err) => {
                    let _ = done.send(Done::Failed { id, err });
                }
            }
            ctx.request_repaint();
        }
        if let Some(Job::Draw { gen, id, s, w, h, place }) = draw {
            let Some(p) = photo.as_ref().filter(|p| p.id == id) else { continue };
            match draw_view(&mut ren, p, &s, w, h, place, &mut last_part) {
                Ok((rw, rh, rgba, full)) => {
                    let _ = done.send(Done::Drawn { gen, id, w: rw, h: rh, rgba, place, full });
                }
                Err(err) => {
                    let _ = done.send(Done::Failed { id, err });
                }
            }
            ctx.request_repaint();
        }
    }
}

fn open_photo(ren: &mut Renderer, id: &str, path: &std::path::Path, sidecar: Option<&str>) -> Result<(Photo, Opened), String> {
    let raw = Raw::decode_raw(path, String::new())?;
    let info = Info::open(&raw, path, sidecar)?;
    let as_shot = color::as_shot_temp_tint(info.as_shot, &info.matrices);
    let sv = &info.saved;
    let settings = Settings::from_xmp(&sv.settings, &sv.curves, as_shot, &sv.own, sv.look.as_deref());
    let (w, h, data) = raw.overview(2048, None);
    ren.set_source(Source { w: w as u32, h: h as u32, data });
    let geo = Geometry::new(info.width as f64, info.height as f64, info.orientation, info.lens.clone());
    let problem = ren.prepare(&info, &settings).err().map(|e| {
        let what = if e.contains("mask") {
            "masks"
        } else if e.contains("look") {
            "a creative profile (look)"
        } else {
            "Retouch layers"
        };
        format!("This photo has {what}, which 4.0 can't show yet. Edit it in 3.x for now.")
    });
    let f = geo.frame(settings.crop.as_ref());
    let opened = Opened { id: id.to_string(), as_shot, frame: [2.0 * f.hw, 2.0 * f.hh], camera: info.camera.clone(), settings, problem };
    Ok((Photo { id: id.to_string(), raw, info, geo }, opened))
}

#[allow(clippy::type_complexity)]
fn draw_view(ren: &mut Renderer, p: &Photo, s: &Settings, w: u32, h: u32, place: Place, last: &mut Option<([usize; 6], Source)>) -> Result<(u32, u32, Vec<u8>, [u32; 2]), String> {
    ren.prepare(&p.info, s)?;
    let f = p.geo.frame(s.crop.as_ref());
    let (k, tx, ty, full) = match place {
        Place::Fit => {
            let k = (w as f64 / (2.0 * f.hw)).min(h as f64 / (2.0 * f.hh)).min(1.0);
            (k, 0, 0, None)
        }
        Place::Part { k, tx, ty } => (k, tx, ty, Some(())),
    };
    let ew = 1f64.max(color::js_round(2.0 * f.hw * k)) as u32;
    let eh = 1f64.max(color::js_round(2.0 * f.hh * k)) as u32;
    let (tw, th) = if full.is_some() { (w.min(ew), h.min(eh)) } else { (ew, eh) };
    let (tx, ty) = (tx.min(ew - tw), ty.min(eh - th));
    let px = if full.is_some() {
        let mut parts = Parts { raw: &p.raw, last };
        export::part(ren, &p.info, s, &p.geo, &f, k, ew, eh, [tx, ty, tw, th], &mut parts)?
    } else {
        ren.set_hi(None);
        let (ewf, ehf) = (ew as f64, eh as f64);
        let o2f = render::mat(1.0 / (k * f.hw), 0.0, (-ewf / 2.0) / (k * f.hw), 0.0, -1.0 / (k * f.hh), (ehf - ehf / 2.0) / (k * f.hh));
        ren.render_tile(&p.info, s, &p.geo, &f, &o2f, ew, eh)?
    };
    // Read back bottom row first: turned the right way up.
    let row = (tw * 4) as usize;
    let mut rgba = Vec::with_capacity(px.len());
    for r in (0..th as usize).rev() {
        rgba.extend_from_slice(&px[r * row..(r + 1) * row]);
    }
    Ok((tw, th, rgba, [ew, eh]))
}
