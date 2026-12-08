//! The Develop engine on its own thread: opens a photo as 3.x's Develop does
//! (the RAW file decoded, a 2048 px overview on the graphics card) and draws
//! the view, the latest settings only, so dragging a slider never queues up.
//! AI masks are worked out from a picture it draws (on another thread), and AI
//! Denoise runs beside it, its result then blended into the photo.

use flightroom_ai::Ai;
use flightroom_core::raw::Raw;
use flightroom_engine::color::{self, TempTint};
use flightroom_engine::export::{self, Regions};
use flightroom_engine::gpu::Gpu;
use flightroom_engine::info::Info;
use flightroom_engine::mood::Recipe;
use flightroom_engine::params::Settings;
use flightroom_engine::render::{self, Geometry, MaskView, Renderer, Source};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

/// Transform sliders a mask picture leaves out (develop.jsx TRANSFORM_KEYS that are sliders).
const TRANSFORM: [&str; 8] = [
    "perspVertical",
    "perspHorizontal",
    "perspRotate",
    "perspAspect",
    "perspScale",
    "perspX",
    "perspY",
    "distortion",
];

/// Where the view is: the whole photo fitted, or a part of it at `k` (1 = full size).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Fit,
    Part { k: f64, tx: u32, ty: u32 },
}

pub enum Job {
    Open {
        id: String,
        path: PathBuf,
        sidecar: Option<String>,
    },
    Draw {
        gen: u64,
        id: String,
        s: Box<Settings>,
        w: u32,
        h: u32,
        place: Place,
        view: Option<MaskView>,
    },
    /// AI masks for the photo with these settings (task: subject, landscape, people).
    Ai {
        id: String,
        s: Box<Settings>,
        task: String,
    },
    /// Works out AI Denoise for the photo.
    Denoise { id: String },
    /// AI grade: the vision model's look at the photo with these settings.
    Look { id: String, s: Box<Settings> },
    /// AI grade: grades the photo from `base` to the recipe.
    Grade {
        id: String,
        base: Box<Settings>,
        r: Box<Recipe>,
    },
    /// Retouch: the photo upright and uncropped (with its layers or without), for a tool that reads it.
    Picture {
        id: String,
        s: Box<Settings>,
        edge: u32,
        layers: bool,
        want: super::retouch::Want,
    },
    /// Saves a Retouch document (a Photoshop file in Retouch's folder) with these settings.
    SaveDoc { id: String, s: Box<Settings> },
    /// A developed picture (full size, uncropped settings as given) as a new Retouch document.
    ToDocument { id: String, s: Box<Settings>, name: String },
    /// AI Denoise finished (from its own thread).
    Denoised {
        id: String,
        data: Option<Arc<Vec<u16>>>,
        err: Option<String>,
    },
}

pub struct Opened {
    pub id: String,
    pub as_shot: TempTint,
    pub settings: Settings,
    /// Why 4.0 can't show this photo's edits right yet (a look).
    pub problem: Option<String>,
    /// The developed frame's full size (oriented, cropped).
    pub frame: [f64; 2],
    pub camera: String,
    /// An AI Denoise result is kept for this photo.
    pub denoised: bool,
    /// AI Denoise works on camera RAW files only.
    pub raw_file: bool,
    /// The sensor's size and the photo's orientation (to place mask handles).
    pub sensor: [f64; 2],
    pub orientation: u32,
    /// A Photoshop document's layers rebuilt for Retouch, what didn't come along,
    /// and whether Photoshop changed it since Flightroom saved it.
    pub psd: Option<(Vec<serde_json::Value>, Vec<String>, bool)>,
    /// One of Retouch's documents (saved into as it's worked on).
    pub document: bool,
}

pub enum Done {
    /// A Retouch document saved (or why not).
    SavedDoc { id: String, err: Option<String> },
    /// A new Retouch document made from the photo (its path, or why not).
    Document(Result<std::path::PathBuf, String>),
    Opened(Box<Opened>),
    /// RGBA, top row first; `full`: the whole picture's size at this scale.
    Drawn {
        gen: u64,
        id: String,
        w: u32,
        h: u32,
        rgba: Vec<u8>,
        place: Place,
        full: [u32; 2],
    },
    Failed {
        id: String,
        err: String,
    },
    Graphics(String),
    /// AI masks: each one's name and its w x h bytes (the photo upright, uncropped).
    AiMasks {
        id: String,
        task: String,
        w: u32,
        h: u32,
        masks: Vec<(String, Vec<u8>)>,
        secs: f64,
    },
    AiFailed {
        #[allow(dead_code)]
        id: String,
        #[allow(dead_code)]
        task: String,
        err: String,
    },
    DenoiseProgress {
        id: String,
        done: usize,
        total: usize,
    },
    Denoised {
        id: String,
    },
    DenoiseFailed {
        #[allow(dead_code)]
        id: String,
        err: String,
    },
    /// What the vision model saw.
    Saw {
        id: String,
        text: Result<String, String>,
    },
    GradeStep {
        id: String,
        step: usize,
        steps: usize,
    },
    /// The grade, with its last render (RGBA, top row first) for the subject's own grade.
    Graded {
        id: String,
        settings: Box<Settings>,
        last: Vec<u8>,
        w: u32,
        h: u32,
        /// Colourfulness after the grade, as a multiple of before.
        chroma: f64,
    },
    GradeFailed {
        id: String,
        err: String,
    },
    /// Retouch's picture (RGBA, top row first), or None when it couldn't be drawn.
    Picture {
        id: String,
        pic: Option<(u32, u32, Vec<u8>)>,
        want: super::retouch::Want,
    },
}

pub struct Engine {
    tx: Sender<Job>,
    pub rx: Receiver<Done>,
    /// Stops AI Denoise.
    pub cancel: Arc<AtomicBool>,
}

struct Photo {
    id: String,
    raw: Arc<Raw>,
    info: Info,
    geo: Geometry,
    /// The AI Denoise result, once it's wanted, and how much of it is in the overview now.
    denoised: Option<Arc<Vec<u16>>>,
    dn_shown: f64,
}

/// Where AI Denoise results go (4.0's own folder) and are looked for (3.x's too).
pub struct DenoiseDirs {
    pub write: PathBuf,
    pub read: Vec<PathBuf>,
}

impl Photo {
    fn dn_file(&self, dirs: &DenoiseDirs) -> (PathBuf, Option<PathBuf>) {
        let name = flightroom_ai::cache::file_name(&self.raw.path, &self.raw.key);
        (
            dirs.write.join(&name),
            flightroom_ai::cache::find(&dirs.read, &name),
        )
    }

    /// The overview with this much AI Denoise in it (0-100), loading the result when needed.
    fn source(&mut self, dn: f64, dirs: &DenoiseDirs) -> Option<Source> {
        if dn > 0.0 && self.denoised.is_none() {
            let (_, found) = self.dn_file(dirs);
            self.denoised = found
                .and_then(|f| flightroom_ai::cache::read(&f, self.raw.w, self.raw.h))
                .map(Arc::new);
        }
        let dn = if self.denoised.is_some() { dn } else { 0.0 };
        if dn == self.dn_shown {
            return None;
        }
        self.dn_shown = dn;
        let d = self
            .denoised
            .as_deref()
            .filter(|_| dn > 0.0)
            .map(|d| (d.as_slice(), dn as f32 / 100.0));
        let (w, h, data) = self.raw.overview(2048, d);
        Some(Source {
            w: w as u32,
            h: h as u32,
            data,
        })
    }
}

/// The RAW file's parts, the last one kept (panning asks for much the same part again and again).
struct Parts<'a> {
    raw: &'a Raw,
    dn: Option<(&'a [u16], f32)>,
    last: &'a mut Option<([usize; 7], Source)>,
}

impl Regions for Parts<'_> {
    fn part(
        &mut self,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        ow: usize,
        oh: usize,
    ) -> Result<Source, String> {
        let key = [
            x,
            y,
            w,
            h,
            ow,
            oh,
            self.dn.map_or(0, |d| (d.1 * 1000.0) as usize),
        ];
        if let Some((k, s)) = self.last.as_ref() {
            if *k == key {
                return Ok(Source {
                    w: s.w,
                    h: s.h,
                    data: s.data.clone(),
                });
            }
        }
        let s = render::parse_frame(&self.raw.region(x, y, w, h, ow, oh, self.dn))?;
        *self.last = Some((
            key,
            Source {
                w: s.w,
                h: s.h,
                data: s.data.clone(),
            },
        ));
        Ok(s)
    }
}

impl Engine {
    pub fn start(ctx: egui::Context, ai: Arc<Ai>, dirs: DenoiseDirs) -> Engine {
        let (tx, jobs) = channel::<Job>();
        let (done, rx) = channel::<Done>();
        let cancel = Arc::new(AtomicBool::new(false));
        let (me, c) = (tx.clone(), cancel.clone());
        std::thread::Builder::new()
            .name("develop".into())
            .spawn(move || run(jobs, me, done, ctx, ai, dirs, c))
            .expect("develop thread");
        Engine { tx, rx, cancel }
    }

    pub fn send(&self, j: Job) {
        let _ = self.tx.send(j);
    }
}

fn run(
    jobs: Receiver<Job>,
    me: Sender<Job>,
    done: Sender<Done>,
    ctx: egui::Context,
    ai: Arc<Ai>,
    dirs: DenoiseDirs,
    cancel: Arc<AtomicBool>,
) {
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
    let mut last_part: Option<([usize; 7], Source)> = None;
    // Layer pixels and masks last written to a Retouch document.
    let mut doc_cache = std::collections::HashMap::new();
    while let Ok(first) = jobs.recv() {
        // Only the newest photo and the newest drawing matter; AI jobs all run.
        let mut open = None;
        let mut draw = None;
        let mut rest = Vec::new();
        for j in std::iter::once(first).chain(jobs.try_iter()) {
            match j {
                Job::Open { .. } => {
                    open = Some(j);
                    draw = None;
                }
                Job::Draw { .. } => draw = Some(j),
                _ => rest.push(j),
            }
        }
        // Documents are written before another photo opens (only the newest save of each).
        let (saves, rest): (Vec<Job>, Vec<Job>) = rest.into_iter().partition(|j| matches!(j, Job::SaveDoc { .. }));
        let mut seen = Vec::new();
        for j in saves.into_iter().rev() {
            let Job::SaveDoc { id, s } = j else { continue };
            if seen.contains(&id) {
                continue;
            }
            seen.push(id.clone());
            let Some(p) = photo.as_mut().filter(|p| p.id == id) else {
                continue;
            };
            if let Some(src) = p.source(s.g("aiDenoise"), &dirs) {
                ren.set_source(src);
            }
            last_part = None;
            let err = save_doc(&mut ren, gpu.max_tex, p, &s, &mut doc_cache).err();
            let _ = done.send(Done::SavedDoc { id, err });
            ctx.request_repaint();
        }
        if let Some(Job::Open { id, path, sidecar }) = open {
            photo = None;
            last_part = None;
            ren.forget_masks();
            match open_photo(&mut ren, &id, &path, sidecar.as_deref(), &dirs) {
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
        for j in rest {
            match j {
                Job::Ai { id, s, task } => {
                    let Some(p) = photo.as_mut().filter(|p| p.id == id) else {
                        continue;
                    };
                    if let Some(src) = p.source(s.g("aiDenoise"), &dirs) {
                        ren.set_source(src);
                    }
                    match flat(&mut ren, p, &s, None) {
                        Ok((w, h, rgba)) => {
                            let (ai, done, ctx) = (ai.clone(), done.clone(), ctx.clone());
                            let _ = std::thread::Builder::new().name("ai masks".into()).spawn(
                                move || {
                                    let t = Instant::now();
                                    let r = ai.masks_for(&task, w as usize, h as usize, &rgba);
                                    let secs = t.elapsed().as_secs_f64();
                                    let _ = done.send(match r {
                                        Ok(masks) => Done::AiMasks {
                                            id,
                                            task,
                                            w,
                                            h,
                                            masks,
                                            secs,
                                        },
                                        Err(err) => Done::AiFailed { id, task, err },
                                    });
                                    ctx.request_repaint();
                                },
                            );
                        }
                        Err(err) => {
                            let _ = done.send(Done::AiFailed { id, task, err });
                        }
                    }
                }
                Job::SaveDoc { .. } => {}
                Job::ToDocument { id, s, name } => {
                    let Some(p) = photo.as_mut().filter(|p| p.id == id) else {
                        continue;
                    };
                    if let Some(src) = p.source(s.g("aiDenoise"), &dirs) {
                        ren.set_source(src);
                    }
                    last_part = None;
                    let dn = p.denoised.as_deref().filter(|_| p.dn_shown > 0.0).map(|d| (d.as_slice(), p.dn_shown as f32 / 100.0));
                    let mut parts = Parts { raw: &p.raw, dn, last: &mut None };
                    let r = export::export(&mut ren, &p.info, &s, 0.0, gpu.max_tex, &mut parts, |_, _| {})
                        .and_then(|pic| super::psdsave::from_picture(&name, pic.w as usize, pic.h as usize, &pic.rgb));
                    let _ = done.send(Done::Document(r));
                    ctx.request_repaint();
                }
                Job::Picture { id, s, edge, layers, want } => {
                    let Some(p) = photo.as_mut().filter(|p| p.id == id) else {
                        continue;
                    };
                    if let Some(src) = p.source(s.g("aiDenoise"), &dirs) {
                        ren.set_source(src);
                    }
                    last_part = None;
                    let mut f = (*s).clone();
                    if !layers {
                        f.layers.clear();
                    }
                    let pic = flat_with(&mut ren, p, &f, Some(edge), layers).ok();
                    let _ = done.send(Done::Picture { id, pic, want });
                    ctx.request_repaint();
                }
                Job::Look { id, s } => {
                    let Some(p) = photo.as_mut().filter(|p| p.id == id) else {
                        continue;
                    };
                    if let Some(src) = p.source(s.g("aiDenoise"), &dirs) {
                        ren.set_source(src);
                    }
                    last_part = None;
                    match flat(&mut ren, p, &s, Some(flightroom_ai::vision::VISION_EDGE as u32)) {
                        Ok((w, h, rgba)) => {
                            let (ai, done, ctx) = (ai.clone(), done.clone(), ctx.clone());
                            let _ = std::thread::Builder::new().name("ai look".into()).spawn(move || {
                                let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
                                let text = ai.describe(w as usize, h as usize, &rgb);
                                let _ = done.send(Done::Saw { id, text });
                                ctx.request_repaint();
                            });
                        }
                        Err(err) => {
                            let _ = done.send(Done::Saw { id, text: Err(err) });
                        }
                    }
                }
                Job::Grade { id, base, r } => {
                    let Some(p) = photo.as_mut().filter(|p| p.id == id) else {
                        continue;
                    };
                    if let Some(src) = p.source(base.g("aiDenoise"), &dirs) {
                        ren.set_source(src);
                    }
                    last_part = None;
                    let p = &*p;
                    let mut size = (0, 0);
                    let res = flightroom_engine::mood::solve_grade(
                        &base,
                        &r,
                        |st| {
                            let (w, h, px) = flat(&mut ren, p, st, Some(GRADE_EDGE))?;
                            size = (w, h);
                            Ok(px)
                        },
                        |step, steps| {
                            let _ = done.send(Done::GradeStep { id: id.clone(), step, steps });
                            ctx.request_repaint();
                        },
                    );
                    let _ = done.send(match res {
                        Ok(g) => Done::Graded {
                            id,
                            chroma: if g.before.c > 0.0 { g.after.c / g.before.c } else { 1.0 },
                            settings: Box::new(g.settings),
                            last: g.last,
                            w: size.0,
                            h: size.1,
                        },
                        Err(err) => Done::GradeFailed { id, err },
                    });
                    ctx.request_repaint();
                }
                Job::Denoise { id } => {
                    let Some(p) = photo.as_ref().filter(|p| p.id == id) else {
                        continue;
                    };
                    let (raw, ai, done, ctx, me, cancel) = (
                        p.raw.clone(),
                        ai.clone(),
                        done.clone(),
                        ctx.clone(),
                        me.clone(),
                        cancel.clone(),
                    );
                    let (file, _) = p.dn_file(&dirs);
                    cancel.store(false, Ordering::Relaxed);
                    let _ =
                        std::thread::Builder::new()
                            .name("ai denoise".into())
                            .spawn(move || {
                                let id2 = id.clone();
                                let r = flightroom_ai::denoise(
                                    &ai,
                                    (raw.w, raw.h),
                                    raw.wb,
                                    |x, y, w, h| raw.demosaic(x, y, w, h, None),
                                    &cancel,
                                    |d, t| {
                                        let _ = done.send(Done::DenoiseProgress {
                                            id: id2.clone(),
                                            done: d,
                                            total: t,
                                        });
                                        ctx.request_repaint();
                                    },
                                );
                                // The model takes a lot of memory; it loads again next time.
                                ai.release();
                                let r = r.and_then(|out| {
                                    flightroom_ai::cache::write(&file, raw.w, raw.h, &out)
                                        .map(|_| out)
                                });
                                let _ = me.send(match r {
                                    Ok(out) => Job::Denoised {
                                        id,
                                        data: Some(Arc::new(out)),
                                        err: None,
                                    },
                                    Err(e) => Job::Denoised {
                                        id,
                                        data: None,
                                        err: Some(e),
                                    },
                                });
                            });
                }
                Job::Denoised { id, data, err } => {
                    match (data, err) {
                        (Some(d), _) => {
                            if let Some(p) = photo.as_mut().filter(|p| p.id == id) {
                                p.denoised = Some(d);
                                p.dn_shown = -1.0;
                                last_part = None;
                            }
                            let _ = done.send(Done::Denoised { id });
                        }
                        (None, e) => {
                            let _ = done.send(Done::DenoiseFailed {
                                id,
                                err: e.unwrap_or_default(),
                            });
                        }
                    }
                    ctx.request_repaint();
                }
                _ => {}
            }
        }
        if let Some(Job::Draw {
            gen,
            id,
            s,
            w,
            h,
            place,
            view,
        }) = draw
        {
            let Some(p) = photo.as_mut().filter(|p| p.id == id) else {
                continue;
            };
            if let Some(src) = p.source(s.g("aiDenoise"), &dirs) {
                ren.set_source(src);
                last_part = None;
            }
            ren.mask_view = view;
            match draw_view(&mut ren, p, &s, w, h, place, &mut last_part) {
                Ok((rw, rh, rgba, full)) => {
                    let _ = done.send(Done::Drawn {
                        gen,
                        id,
                        w: rw,
                        h: rh,
                        rgba,
                        place,
                        full,
                    });
                }
                Err(err) => {
                    let _ = done.send(Done::Failed { id, err });
                }
            }
            ctx.request_repaint();
        }
    }
}

fn open_photo(
    ren: &mut Renderer,
    id: &str,
    path: &std::path::Path,
    sidecar: Option<&str>,
    dirs: &DenoiseDirs,
) -> Result<(Photo, Opened), String> {
    let is_raw = flightroom_core::photolib::RAW_EXTS
        .contains(&flightroom_core::photolib::ext_of(&path.to_string_lossy()).as_str());
    let raw = Arc::new(if is_raw {
        Raw::decode_raw(path, String::new())?
    } else {
        Raw::picture(path, String::new())?
    });
    let info = Info::open(&raw, path, sidecar)?;
    let as_shot = color::as_shot_temp_tint(info.as_shot, &info.matrices);
    let sv = &info.saved;
    let mut settings = Settings::from_xmp(
        &sv.settings,
        &sv.curves,
        as_shot,
        &sv.own,
        sv.look.as_deref(),
    );
    // A JPEG, PNG or Photoshop document is already sharpened and clean: Lightroom starts those at 0.
    if raw.rendered() {
        if !sv.settings.contains_key("Sharpness") {
            settings.set("sharpen", 0.0);
        }
        if !sv.settings.contains_key("ColorNoiseReduction") {
            settings.set("nrColor", 0.0);
        }
    }
    // A Photoshop document Flightroom saved: its layers as they were.
    let saved_psd = raw.psd.as_ref().and_then(|d| d.get("saved"));
    if !sv.own.contains_key("Layers") {
        if let Some(sp) = saved_psd.filter(|sp| sp["ok"] == true) {
            if let Some(text) = sp["layers"].as_str() {
                settings.layers = flightroom_engine::retouch::layers_from_text(text);
            }
        }
    }
    // A Photoshop document opened for the first time, or changed in Photoshop since
    // Flightroom saved it: its layers to rebuild in Retouch.
    let changed = saved_psd.is_some_and(|sp| sp["ok"] != true);
    let psd = raw
        .psd
        .as_ref()
        .filter(|d| (changed || (saved_psd.is_none() && !sv.own.contains_key("Layers"))) && d["layers"].as_array().is_some_and(|l| !l.is_empty()))
        .map(|d| {
            let bytes = std::fs::read(path).unwrap_or_default();
            let (layers, notes) = super::psdlayers::psd_layers(d, &|i| super::psdlayers::mask_grey(&bytes, i, 2048), &mut super::psdlayers::ids());
            (layers, notes, changed)
        })
        .filter(|p| !p.0.is_empty());
    // "psd:<layer>" pictures come from this document.
    flightroom_engine::raster::set_document(raw.psd.is_some().then(|| path.to_path_buf()));
    let geo = Geometry::new(
        info.width as f64,
        info.height as f64,
        info.orientation,
        info.lens.clone(),
    );
    let mut p = Photo {
        id: id.to_string(),
        raw,
        info,
        geo,
        denoised: None,
        dn_shown: -1.0,
    };
    let src = p
        .source(settings.g("aiDenoise"), dirs)
        .expect("a first overview");
    ren.set_source(src);
    let Photo { raw, info, geo, .. } = &p;
    let denoised = !raw.rendered() && p.dn_file(dirs).1.is_some();
    let problem = ren.prepare(info, &settings).err().map(|_| {
        "This photo has a creative profile (look), which 4.0 can't show yet. Edit it in 3.x for now.".to_string()
    });
    let f = geo.frame(settings.crop.as_ref());
    let opened = Opened {
        id: id.to_string(),
        as_shot,
        frame: [2.0 * f.hw, 2.0 * f.hh],
        camera: info.camera.clone(),
        denoised,
        raw_file: !raw.rendered(),
        sensor: [info.width as f64, info.height as f64],
        orientation: info.orientation,
        settings,
        problem,
        psd,
        document: super::psdsave::is_document(&path.to_string_lossy()),
    };
    Ok((p, opened))
}

/// What a document's layers drawing from below depend on: the Develop settings (as text, in a set order).
fn develop_key(s: &Settings) -> String {
    let mut d = s.clone();
    d.layers.clear();
    let mut n: Vec<(String, f64)> = std::mem::take(&mut d.n).into_iter().collect();
    n.sort_by(|a, b| a.0.cmp(&b.0));
    format!("{n:?}|{d:?}")
}

/// Saves the open Retouch document (psdsave.rs).
fn save_doc(ren: &mut Renderer, max_tex: u32, p: &Photo, s: &Settings, cache: &mut std::collections::HashMap<String, super::psdsave::Cached>) -> Result<(), String> {
    let size = format!("{}|{}x{}", p.id, p.info.width, p.info.height);
    let under = format!("{size}|{}", develop_key(s));
    let specs = super::psdsave::save_specs(&s.layers, &size, &under);
    let raw = p.raw.clone();
    super::psdsave::write_document(&p.raw.path, specs, &s.layers, cache, &mut |want| {
        export::render_document(ren, &p.info, s, want, max_tex, &mut &*raw, |_, _| {})
    })
}

/// AI grade measures its tries at this size (long edge): big enough to
/// measure, small enough to render a dozen times quickly.
const GRADE_EDGE: u32 = 480;

/// The photo upright and uncropped, without Transform or masks, at mask size
/// or `edge` on the long side: what AI masks are worked out from and AI grade
/// measures (develop.jsx renderFlat). RGBA, top row first.
fn flat(ren: &mut Renderer, p: &Photo, s: &Settings, edge: Option<u32>) -> Result<(u32, u32, Vec<u8>), String> {
    flat_with(ren, p, s, edge, false)
}

/// As `flat`, keeping the Retouch layers when asked.
fn flat_with(ren: &mut Renderer, p: &Photo, s: &Settings, edge: Option<u32>, layers: bool) -> Result<(u32, u32, Vec<u8>), String> {
    let mut f = s.clone();
    f.crop = None;
    f.masks.clear();
    if !layers {
        f.layers.clear();
    }
    for k in TRANSFORM {
        let d = flightroom_engine::params::sliders()
            .iter()
            .find(|sl| sl.key == k)
            .and_then(|sl| sl.def)
            .unwrap_or(0.0);
        f.set(k, d);
    }
    let (w, h) = match edge {
        None => flightroom_engine::masks::raster_size(p.geo.ow, p.geo.oh),
        Some(e) => {
            let k = e as f64 / p.geo.ow.max(p.geo.oh);
            (
                1f64.max(color::js_round(p.geo.ow * k)) as u32,
                1f64.max(color::js_round(p.geo.oh * k)) as u32,
            )
        }
    };
    ren.prepare(&p.info, &f)?;
    ren.set_hi(None);
    ren.mask_view = None;
    let fr = p.geo.frame(None);
    let k = w as f64 / (2.0 * fr.hw);
    let (wf, hf) = (w as f64, h as f64);
    let o2f = render::mat(
        1.0 / (k * fr.hw),
        0.0,
        (-wf / 2.0) / (k * fr.hw),
        0.0,
        -1.0 / (k * fr.hh),
        (hf - hf / 2.0) / (k * fr.hh),
    );
    let px = ren.render_tile(&p.info, &f, &p.geo, &fr, &o2f, w, h)?;
    let row = (w * 4) as usize;
    let mut rgba = Vec::with_capacity(px.len());
    for r in (0..h as usize).rev() {
        rgba.extend_from_slice(&px[r * row..(r + 1) * row]);
    }
    Ok((w, h, rgba))
}

#[allow(clippy::type_complexity)]
fn draw_view(
    ren: &mut Renderer,
    p: &Photo,
    s: &Settings,
    w: u32,
    h: u32,
    place: Place,
    last: &mut Option<([usize; 7], Source)>,
) -> Result<(u32, u32, Vec<u8>, [u32; 2]), String> {
    ren.prepare(&p.info, s)?;
    let f = p.geo.frame(s.crop.as_ref());
    let (k, tx, ty, full) = match place {
        Place::Fit => {
            let k = (w as f64 / (2.0 * f.hw))
                .min(h as f64 / (2.0 * f.hh))
                .min(1.0);
            (k, 0, 0, None)
        }
        Place::Part { k, tx, ty } => (k, tx, ty, Some(())),
    };
    let ew = 1f64.max(color::js_round(2.0 * f.hw * k)) as u32;
    let eh = 1f64.max(color::js_round(2.0 * f.hh * k)) as u32;
    let (tw, th) = if full.is_some() {
        (w.min(ew), h.min(eh))
    } else {
        (ew, eh)
    };
    let (tx, ty) = (tx.min(ew - tw), ty.min(eh - th));
    let px = if full.is_some() {
        let dn = p
            .denoised
            .as_deref()
            .filter(|_| p.dn_shown > 0.0)
            .map(|d| (d.as_slice(), p.dn_shown as f32 / 100.0));
        let mut parts = Parts {
            raw: &p.raw,
            dn,
            last,
        };
        export::part(
            ren,
            &p.info,
            s,
            &p.geo,
            &f,
            k,
            ew,
            eh,
            [tx as i64, ty as i64, tw as i64, th as i64],
            &flightroom_engine::retouch::render_layers(&s.layers, None),
            &mut parts,
        )?
    } else {
        ren.set_hi(None);
        let (ewf, ehf) = (ew as f64, eh as f64);
        let o2f = render::mat(
            1.0 / (k * f.hw),
            0.0,
            (-ewf / 2.0) / (k * f.hw),
            0.0,
            -1.0 / (k * f.hh),
            (ehf - ehf / 2.0) / (k * f.hh),
        );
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
