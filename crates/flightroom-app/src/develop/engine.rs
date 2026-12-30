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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
        /// J: clipping shown.
        clip: bool,
        /// Cropping: the whole photo, turned by the angle, instead of the crop.
        frame: Option<flightroom_engine::render::Frame>,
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
    /// Auto white balance, Auto tone or the white balance selector, worked out from the photo.
    Auto { id: String, s: Box<Settings>, what: Auto },
    /// Away from Develop for a while: lets go of the photo and the pictures made for it.
    Release,
    /// AI Denoise finished (from its own thread).
    Denoised {
        id: String,
        data: Option<Arc<Vec<u16>>>,
        err: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Auto {
    Wb,
    Tone,
    /// The white balance selector at this point of the frame (-1..1, +y down).
    Pick([f64; 2]),
}

pub struct Opened {
    pub id: String,
    pub as_shot: TempTint,
    pub settings: Settings,
    /// Why 4.0 can't show this photo's edits right yet (a look).
    pub problem: Option<String>,
    pub camera: String,
    /// An AI Denoise result is kept for this photo.
    pub denoised: bool,
    /// AI Denoise works on camera RAW files only.
    pub raw_file: bool,
    /// The sensor's size and the photo's orientation (to place mask handles).
    pub sensor: [f64; 2],
    pub orientation: u32,
    /// The camera's lens correction (for the crop's fit, as the stage draws).
    pub lens: Option<flightroom_core::lens::Lens>,
    /// A Photoshop document's layers rebuilt for Retouch, what didn't come along,
    /// and whether Photoshop changed it since Flightroom saved it.
    pub psd: Option<(Vec<serde_json::Value>, Vec<String>, bool)>,
    /// One of Retouch's documents (saved into as it's worked on).
    pub document: bool,
    /// The camera's model and the shot ("ISO 100  50mm  f/4  1/250"), as 3.x's panel shows them.
    pub model: Option<String>,
    pub shot: String,
}

pub enum Done {
    /// What Auto (or the selector) sets, or a note when it can't.
    Auto { id: String, set: Vec<(&'static str, f64)>, wb: Option<&'static str>, err: Option<String> },
    /// A Retouch document saved (or why not).
    SavedDoc { id: String, err: Option<String> },
    /// A new Retouch document made from the photo (its path, or why not).
    Document(Result<std::path::PathBuf, String>),
    Opened(Box<Opened>),
    /// RGBA, top row first; `full`: the whole picture's size at this scale.
    /// The histogram's small render in Melissa RGB (the histogram and Vectorscope count it).
    /// `pre`: the same without the tone curve (what goes into it, drawn behind the curve).
    Hist { id: String, w: u32, h: u32, rgba: Vec<u8>, pre: Vec<u8> },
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
    done: Sender<Done>,
    ctx: egui::Context,
    /// Counts the photos asked for: only the last one is opened.
    asked: Arc<AtomicU64>,
}

/// How often a photo that must download first is tried before saying it can't be.
const DOWNLOAD_TRIES: usize = 3;

/// Reads the whole file, so it's on this computer (OneDrive's online-only files download as
/// they're read) and in the system's cache when the engine opens it. False once `wanted` says stop.
fn bring_here(path: &std::path::Path, wanted: &dyn Fn() -> bool) -> std::io::Result<bool> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if !wanted() {
            return Ok(false);
        }
        match f.read(&mut buf) {
            Ok(0) => return Ok(true),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

struct Photo {
    id: String,
    raw: Arc<Raw>,
    info: Info,
    geo: Geometry,
    /// The AI Denoise result, once it's wanted, and how much of it is in the overview now.
    denoised: Option<Arc<Vec<u16>>>,
    dn_shown: f64,
    /// The overview's camera colours, small (Auto, the white balance selector).
    grid: Option<flightroom_engine::auto::Grid>,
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
        let src = Source {
            w: w as u32,
            h: h as u32,
            data,
        };
        self.grid = Some(flightroom_engine::auto::sample_grid(&src, 320));
        Some(src)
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
        let (said, window) = (done.clone(), ctx.clone());
        std::thread::Builder::new()
            .name("develop".into())
            .spawn(move || run(jobs, me, done, ctx, ai, dirs, c))
            .expect("develop thread");
        Engine { tx, rx, cancel, done: said, ctx: window, asked: Default::default() }
    }

    pub fn send(&self, j: Job) {
        let _ = self.tx.send(j);
    }

    /// Opens a photo once its files are on this computer. They're read on a thread of their
    /// own first: one that's still downloading from OneDrive takes as long as it takes, and
    /// the engine stays free to open any other photo meanwhile.
    pub fn open(&self, id: String, path: PathBuf, sidecar: PathBuf) {
        use flightroom_core::catalog::cloud_only;
        let n = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, done, ctx, asked) = (self.tx.clone(), self.done.clone(), self.ctx.clone(), self.asked.clone());
        let read = move || {
            let wanted = || asked.load(Ordering::SeqCst) == n;
            if cloud_only(&path) || cloud_only(&sidecar) {
                // Going past it with the arrow keys doesn't start its download.
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            let mut tries = 0;
            let xmp = loop {
                if !wanted() {
                    return;
                }
                let r = match bring_here(&path, &wanted) {
                    Ok(false) => return,
                    // Any other trouble with the file: the engine says what's the matter with it.
                    Err(e) if cloud_only(&path) => Err(e.to_string()),
                    _ => flightroom_core::library::open_sidecar(&sidecar),
                };
                tries += 1;
                match r {
                    Ok(x) => break x,
                    Err(_) if tries < DOWNLOAD_TRIES => std::thread::sleep(std::time::Duration::from_secs(2)),
                    Err(e) => {
                        if wanted() {
                            let err = format!("This photo is only online and couldn't be downloaded ({e}).\nCheck OneDrive and the internet connection, then click here to try again.");
                            let _ = done.send(Done::Failed { id, err });
                            ctx.request_repaint();
                        }
                        return;
                    }
                }
            };
            if wanted() {
                let _ = tx.send(Job::Open { id, path, sidecar: xmp });
            }
        };
        std::thread::Builder::new().name("open photo".into()).spawn(read).expect("open thread");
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
                    // "psd:<layer>" pictures come from this document.
                    flightroom_engine::raster::set_document(p.raw.psd.is_some().then(|| path.clone()));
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
                Job::Auto { id, s, what } => {
                    let Some(p) = photo.as_ref().filter(|p| p.id == id) else {
                        continue;
                    };
                    let _ = done.send(auto(p, &s, what));
                    ctx.request_repaint();
                }
                Job::Release => {
                    photo = None;
                    last_part = None;
                    doc_cache.clear();
                    ren = Renderer::new(gpu, false);
                }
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
            clip,
            frame,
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
            ren.show_clip = clip;
            let shown = draw_view_in(&mut ren, p, &s, w, h, place, &mut last_part, frame);
            ren.show_clip = false;
            match shown {
                Ok((rw, rh, rgba, full)) => {
                    let _ = done.send(Done::Drawn {
                        gen,
                        id: id.clone(),
                        w: rw,
                        h: rh,
                        rgba,
                        place,
                        full,
                    });
                    // 3.x draws the histogram from its own small render, in Melissa RGB, so the
                    // Vectorscope sees colours outside sRGB (not piled on sRGB's edge).
                    if place == Place::Fit && rw > 0 && rh > 0 {
                        let k = (256.0 / rw.max(rh) as f64).min(1.0);
                        let (hw, hh) = (((rw as f64 * k).round() as u32).max(1), ((rh as f64 * k).round() as u32).max(1));
                        ren.melissa = true;
                        ren.mask_view = None;
                        let mut part = None;
                        if let Ok((w2, h2, px, _)) = draw_view(&mut ren, p, &s, hw, hh, Place::Fit, &mut part) {
                            let mut flat = s.clone();
                            for c in flat.curves.iter_mut() {
                                *c = flightroom_engine::params::LINEAR_CURVE.to_vec();
                            }
                            for k in ["pShadows", "pDarks", "pLights", "pHighlights"] {
                                flat.set(k, 0.0);
                            }
                            let pre = draw_view(&mut ren, p, &flat, hw, hh, Place::Fit, &mut part).map(|r| r.2).unwrap_or_default();
                            let _ = done.send(Done::Hist { id: id.clone(), w: w2, h: h2, rgba: px, pre });
                        }
                        ren.melissa = false;
                    }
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
        grid: None,
    };
    let src = p
        .source(settings.g("aiDenoise"), dirs)
        .expect("a first overview");
    ren.set_source(src);
    let Photo { raw, info, .. } = &p;
    let denoised = !raw.rendered() && p.dn_file(dirs).1.is_some();
    let problem = ren.prepare(info, &settings).err().map(|_| {
        "4.0 can't show this photo's edits yet. Edit it in 3.x for now.".to_string()
    });
    let opened = Opened {
        id: id.to_string(),
        as_shot,
        camera: info.camera.clone(),
        denoised,
        raw_file: !raw.rendered(),
        sensor: [info.width as f64, info.height as f64],
        orientation: info.orientation,
        lens: info.lens.clone(),
        settings,
        problem,
        psd,
        document: super::psdsave::is_document(&path.to_string_lossy()),
        model: None,
        shot: String::new(),
    };
    let mut opened = opened;
    if let Ok(f) = flightroom_core::photolib::FileSource::open(path) {
        let m = flightroom_core::photolib::read_photo_info(&f, &flightroom_core::photolib::ext_of(&path.to_string_lossy()));
        opened.model = m.model.clone();
        let mut v = Vec::new();
        if let Some(i) = m.iso {
            v.push(format!("ISO {}", i.round()));
        }
        if let Some(fl) = m.focal_length {
            v.push(format!("{}mm", fl.round()));
        }
        if let Some(n) = m.f_number {
            v.push(format!("f/{}", (n * 10.0).round() / 10.0));
        }
        if let Some(t) = m.exposure.filter(|t| *t > 0.0) {
            v.push(if t >= 1.0 { format!("{}s", (t * 10.0).round() / 10.0) } else { format!("1/{}", (1.0 / t).round()) });
        }
        opened.shot = v.join("  ");
    }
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
/// 3.x autoWb, pick (wbFrom) and autoTone.
fn auto(p: &Photo, s: &Settings, what: Auto) -> Done {
    use flightroom_engine::auto::{auto_tone, wb_from};
    let id = p.id.clone();
    let Some(g) = &p.grid else {
        return Done::Auto { id, set: vec![], wb: None, err: None };
    };
    if what == Auto::Tone {
        let set = g.stats(&p.info, s).map(|st| auto_tone(&p.info, s, &st).to_vec()).unwrap_or_default();
        return Done::Auto { id, set, wb: None, err: None };
    }
    let (cam, name) = match what {
        Auto::Pick([fx, fy]) => {
            let f = p.geo.frame(s.crop.as_ref());
            let [ox, oy] = flightroom_engine::render::ap(&p.geo.frame_to_oriented(&f), fx, fy);
            let [u, w] = flightroom_engine::render::source_map(&p.geo, s)(ox, oy);
            (g.at(u, w), "Custom")
        }
        _ => (g.average(), "Auto"),
    };
    match wb_from(&p.info, &s.profile, cam) {
        Some((temp, tint)) => Done::Auto { id, set: vec![("temp", temp), ("tint", tint)], wb: Some(name), err: None },
        None => Done::Auto { id, set: vec![], wb: None, err: Some("Pick a spot that isn't pure black or clipped".into()) },
    }
}

fn draw_view(
    ren: &mut Renderer,
    p: &Photo,
    s: &Settings,
    w: u32,
    h: u32,
    place: Place,
    last: &mut Option<([usize; 7], Source)>,
) -> Result<(u32, u32, Vec<u8>, [u32; 2]), String> {
    draw_view_in(ren, p, s, w, h, place, last, None)
}

#[allow(clippy::too_many_arguments)]
fn draw_view_in(
    ren: &mut Renderer,
    p: &Photo,
    s: &Settings,
    w: u32,
    h: u32,
    place: Place,
    last: &mut Option<([usize; 7], Source)>,
    frame: Option<flightroom_engine::render::Frame>,
) -> Result<(u32, u32, Vec<u8>, [u32; 2]), String> {
    ren.prepare(&p.info, s)?;
    let f = frame.unwrap_or_else(|| p.geo.frame(s.crop.as_ref()));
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

// --- Export (3.x export.jsx, export.js, develop.rs export_*) -----------------------------

/// A photo to export, with its settings when they're newer than its sidecar (open in Develop).
pub struct ExportItem {
    pub photo: flightroom_core::library::Photo,
    pub settings: Option<Box<Settings>>,
}

#[derive(Clone)]
pub struct ExportOpts {
    pub folder: PathBuf,
    /// 0: full size.
    pub long_edge: f64,
    pub quality: u8,
    pub replace: bool,
}

pub enum ExportMsg {
    /// Photo i of n is being exported (`part`: how far, 0-1).
    At { i: usize, name: String, part: f32 },
    Finished { saved: Vec<PathBuf>, failed: Vec<String>, stopped: bool },
}

/// Exports photos as JPEGs on a thread (and graphics device) of its own.
pub fn export_batch(items: Vec<ExportItem>, opts: ExportOpts, cancel: Arc<AtomicBool>, ctx: egui::Context) -> Receiver<ExportMsg> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("export".into()).spawn(move || {
        let send = |m: ExportMsg| {
            let _ = tx.send(m);
            ctx.request_repaint();
        };
        let gpu = match Gpu::new(false).or_else(|_| Gpu::new(true)) {
            Ok(g) => g,
            Err(e) => {
                send(ExportMsg::Finished { saved: Vec::new(), failed: vec![format!("No graphics: {e}")], stopped: false });
                return;
            }
        };
        let mut ren = Renderer::new(&gpu, false);
        let (write, read) = crate::config::denoise_dirs();
        let dirs = DenoiseDirs { write, read };
        let doc = flightroom_engine::raster::document();
        let (mut saved, mut failed) = (Vec::new(), Vec::new());
        let n = items.len();
        for (i, it) in items.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let name = it.photo.name.clone();
            let id = it.photo.id.clone();
            send(ExportMsg::At { i, name: name.clone(), part: 0.0 });
            let r = export_one(&mut ren, gpu.max_tex, &it, &opts, &dirs, &cancel, &mut |part| {
                let _ = tx.send(ExportMsg::At { i, name: name.clone(), part });
            });
            match r {
                Ok(p) => {
                    crate::exported::set_exported(&[&id], true);
                    saved.push(p)
                }
                Err(e) if e == "cancelled" => {}
                Err(e) => failed.push(format!("{name}: {e}")),
            }
            let _ = n;
        }
        flightroom_engine::raster::set_document(doc);
        send(ExportMsg::Finished { saved, failed, stopped: cancel.load(Ordering::Relaxed) });
    });
    rx
}

fn export_one(ren: &mut Renderer, max_tex: u32, it: &ExportItem, o: &ExportOpts, dirs: &DenoiseDirs, cancel: &AtomicBool, progress: &mut dyn FnMut(f32)) -> Result<PathBuf, String> {
    let p = &it.photo;
    let file = p.raw.clone().unwrap_or_else(|| flightroom_core::library::photo_file(&p.id).to_string());
    let sidecar = flightroom_core::library::open_sidecar(std::path::Path::new(&p.sidecar))?;
    let (mut ph, opened) = open_photo(ren, &p.id, std::path::Path::new(&file), sidecar.as_deref(), dirs)?;
    flightroom_engine::raster::set_document(ph.raw.psd.is_some().then(|| std::path::PathBuf::from(&file)));
    if let Some(pr) = opened.problem.filter(|_| it.settings.is_none()) {
        return Err(pr);
    }
    let mut s = it.settings.as_deref().cloned().unwrap_or(opened.settings);
    // A Photoshop file never opened in Retouch: its layers as Photoshop has them.
    if it.settings.is_none() {
        if let Some((layers, _, changed)) = opened.psd {
            if changed || s.layers.is_empty() {
                s.layers = layers;
            }
        }
    }
    if let Some(src) = ph.source(s.g("aiDenoise"), dirs) {
        ren.set_source(src);
    }
    let dn = ph.denoised.as_deref().filter(|_| ph.dn_shown > 0.0).map(|d| (d.as_slice(), ph.dn_shown as f32 / 100.0));
    let mut last = None;
    let mut parts = Parts { raw: &ph.raw, dn, last: &mut last };
    let pic = export::export(ren, &ph.info, &s, o.long_edge, max_tex, &mut parts, |a, b| progress(a as f32 / b.max(1) as f32))?;
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    // The name: the photo's, "Copy N" for a virtual copy; numbered when taken unless replacing.
    let name = match p.copy {
        Some(c) => format!("{} Copy {c}", flightroom_core::photolib::base_of(&p.name)),
        None => flightroom_core::photolib::base_of(&p.name).to_string(),
    };
    let safe: String = name.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    std::fs::create_dir_all(&o.folder).map_err(|e| format!("Couldn't create {}: {e}", o.folder.display()))?;
    let mut path = o.folder.join(format!("{safe}.jpg"));
    let mut k = 2;
    while !o.replace && path.exists() {
        path = o.folder.join(format!("{safe}-{k}.jpg"));
        k += 1;
    }
    let mut out = Vec::with_capacity(pic.rgb.len() / 4);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, o.quality.clamp(10, 100));
    if o.quality >= 90 {
        enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
    }
    if let Some(exif) = camera_exif(std::path::Path::new(&file)) {
        let _ = enc.add_app_segment(1, &exif);
    }
    enc.encode(&pic.rgb, pic.w as u16, pic.h as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    drop(pic);
    ph.denoised = None;
    flightroom_core::library::atomic_write(&path, &out).map_err(|e| e.to_string())?;
    Ok(path)
}

/// The Exif block of the camera's own preview, marked upright (exports are
/// already turned), so exports keep the camera, lens and exposure details.
fn camera_exif(p: &std::path::Path) -> Option<Vec<u8>> {
    use flightroom_core::photolib as lib;
    let f = lib::FileSource::open(p).ok()?;
    let info = lib::read_photo_info(&f, &lib::ext_of(&p.to_string_lossy()));
    let from_preview = info.preview.and_then(|part| {
        let head = lib::Source::get(&f, part.offset, (part.length.unwrap_or(256 * 1024) as usize).min(256 * 1024));
        let seg = lib::jpeg_segments(&head).into_iter().find(|s| lib::is_exif(&head, s))?;
        let mut exif = head[seg.data_start..seg.end].to_vec();
        set_orientation_upright(&mut exif[6..]);
        Some(exif)
    });
    // Some cameras (Nikon) put no Exif in their previews: one made from what the file says.
    from_preview.or_else(|| (info.make.is_some() || info.model.is_some()).then(|| exif_from(&info)))
}

/// A small Exif block (camera, lens, exposure, time) from a photo's details.
fn exif_from(i: &flightroom_core::photolib::PhotoInfo) -> Vec<u8> {
    enum V {
        Ascii(String),
        Short(u16),
        Long(u32),
        Rational(u32, u32),
    }
    fn rational(x: f64) -> V {
        if x <= 0.0 || !x.is_finite() {
            return V::Rational(0, 1);
        }
        if x < 1.0 {
            // Shutter speeds: 1/n.
            let n = (1.0 / x).round();
            if (1.0 / n - x).abs() < x * 0.01 {
                return V::Rational(1, n as u32);
            }
        }
        V::Rational((x * 1000.0).round() as u32, 1000)
    }
    fn ifd(tags: &[(u16, V)], at: usize, next: u32) -> Vec<u8> {
        // entries, then their data after them
        let data_at = at + 2 + tags.len() * 12 + 4;
        let (mut head, mut data) = (Vec::new(), Vec::new());
        head.extend((tags.len() as u16).to_le_bytes());
        for (tag, v) in tags {
            head.extend(tag.to_le_bytes());
            let (kind, count, bytes): (u16, u32, Vec<u8>) = match v {
                V::Ascii(s) => {
                    let mut b = s.as_bytes().to_vec();
                    b.push(0);
                    (2, b.len() as u32, b)
                }
                V::Short(x) => (3, 1, x.to_le_bytes().to_vec()),
                V::Long(x) => (4, 1, x.to_le_bytes().to_vec()),
                V::Rational(a, b) => (5, 1, [a.to_le_bytes(), b.to_le_bytes()].concat()),
            };
            head.extend(kind.to_le_bytes());
            head.extend(count.to_le_bytes());
            if bytes.len() <= 4 {
                let mut b = bytes;
                b.resize(4, 0);
                head.extend(b);
            } else {
                head.extend(((data_at + data.len()) as u32).to_le_bytes());
                data.extend(&bytes);
                if data.len() % 2 == 1 {
                    data.push(0);
                }
            }
        }
        head.extend(next.to_le_bytes());
        head.extend(data);
        head
    }
    let mut t0: Vec<(u16, V)> = Vec::new();
    if let Some(m) = &i.make {
        t0.push((0x10f, V::Ascii(m.clone())));
    }
    if let Some(m) = &i.model {
        t0.push((0x110, V::Ascii(m.clone())));
    }
    t0.push((0x112, V::Short(1)));
    let mut te: Vec<(u16, V)> = Vec::new();
    if let Some(x) = i.exposure {
        te.push((0x829a, rational(x)));
    }
    if let Some(x) = i.f_number {
        te.push((0x829d, rational(x)));
    }
    if let Some(x) = i.iso {
        te.push((0x8827, V::Short(x.round().clamp(0.0, 65535.0) as u16)));
    }
    if let Some(d) = &i.taken_at {
        let d: String = d.chars().take(19).map(|c| match c {
            '-' => ':',
            'T' => ' ',
            c => c,
        }).collect();
        te.push((0x9003, V::Ascii(d)));
    }
    if let Some(x) = i.focal_length {
        te.push((0x920a, rational(x)));
    }
    if let Some(l) = &i.lens {
        te.push((0xa434, V::Ascii(l.clone())));
    }
    // IFD0 with a pointer to the Exif IFD (its place worked out from IFD0's size).
    t0.push((0x8769, V::Long(0)));
    let first = ifd(&t0, 8, 0);
    let exif_at = 8 + first.len() + first.len() % 2;
    t0.pop();
    t0.push((0x8769, V::Long(exif_at as u32)));
    let mut tiff = b"II*\0\x08\0\0\0".to_vec();
    tiff.extend(ifd(&t0, 8, 0));
    tiff.resize(exif_at, 0);
    tiff.extend(ifd(&te, exif_at, 0));
    let mut out = b"Exif\0\0".to_vec();
    out.extend(tiff);
    out
}

fn set_orientation_upright(tiff: &mut [u8]) {
    if tiff.len() < 8 {
        return;
    }
    let le = &tiff[0..2] == b"II";
    let u16_at = |b: &[u8], o: usize| if le { u16::from_le_bytes([b[o], b[o + 1]]) } else { u16::from_be_bytes([b[o], b[o + 1]]) };
    let ifd = if le { u32::from_le_bytes([tiff[4], tiff[5], tiff[6], tiff[7]]) } else { u32::from_be_bytes([tiff[4], tiff[5], tiff[6], tiff[7]]) } as usize;
    if ifd + 2 > tiff.len() {
        return;
    }
    let n = u16_at(tiff, ifd) as usize;
    for i in 0..n {
        let e = ifd + 2 + i * 12;
        if e + 12 > tiff.len() {
            return;
        }
        if u16_at(tiff, e) == 0x112 {
            let one = if le { 1u16.to_le_bytes() } else { 1u16.to_be_bytes() };
            tiff[e + 8] = one[0];
            tiff[e + 9] = one[1];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rss_mb() -> u64 {
        #[cfg(target_os = "linux")]
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        #[cfg(target_os = "linux")]
        unsafe {
            malloc_trim(0)
        };
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS"))?.split_whitespace().nth(1)?.parse::<u64>().ok())
            .unwrap_or(0)
            / 1024
    }

    /// Opening photos again and again keeps memory flat (FR4_SHOOT = a folder of photos; FR4_DRAW=1 also draws).
    #[test]
    #[ignore]
    fn opens_stay_flat() {
        let dir = std::env::var("FR4_SHOOT").unwrap();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x != "xmp")).collect();
        files.sort();
        let ai = Arc::new(Ai::new(std::env::temp_dir().join("fr4-no-models")));
        let e = Engine::start(egui::Context::default(), ai, DenoiseDirs { write: std::env::temp_dir().join("fr4-dn"), read: vec![] });
        let draw = std::env::var("FR4_DRAW").is_ok();
        for round in 0..8 {
            for (i, f) in files.iter().enumerate() {
                let id = format!("{i}");
                e.send(Job::Open { id: id.clone(), path: f.clone(), sidecar: None });
                let s = loop {
                    match e.rx.recv().unwrap() {
                        Done::Opened(o) => break Some(o.settings.clone()),
                        Done::Failed { err, .. } => panic!("{err}"),
                        _ => {}
                    }
                };
                if draw {
                    e.send(Job::Draw { gen: 1, id, s: Box::new(s.unwrap()), w: 1200, h: 800, place: Place::Fit, view: None, clip: false, frame: None });
                    loop {
                        if let Done::Drawn { .. } = e.rx.recv().unwrap() {
                            break;
                        }
                    }
                }
            }
            println!("round {round}: RAM {} MB", rss_mb());
        }
        // The same photo drawn again and again with changes.
        e.send(Job::Open { id: "x".into(), path: files[0].clone(), sidecar: None });
        let s = loop {
            if let Done::Opened(o) = e.rx.recv().unwrap() {
                break o.settings.clone();
            }
        };
        for round in 0..6 {
            for i in 0..16 {
                let mut s = s.clone();
                s.set("exposure", (i % 2) as f64 * 0.5);
                e.send(Job::Draw { gen: 1, id: "x".into(), s: Box::new(s), w: 1200, h: 800, place: Place::Fit, view: None, clip: false, frame: None });
                loop {
                    if let Done::Drawn { .. } = e.rx.recv().unwrap() {
                        break;
                    }
                }
            }
            println!("redraw round {round}: RAM {} MB", rss_mb());
        }
    }
}

// --- Retouch: photos placed as layers ---------------------------------------------------

/// Develops photos (RAW or not, with their sidecar's edits) on this thread, for
/// placing in Retouch: each one upright, at most `edge` px on its long side, as
/// 8-bit RGB. A graphics device is made for the first one and let go at the end.
pub(super) fn develop_pictures(jobs: Vec<(PathBuf, Option<String>)>, edge: f64, mut each: impl FnMut(usize, Result<(u32, u32, Vec<u8>), String>)) {
    let gpu = match Gpu::new(false).or_else(|_| Gpu::new(true)) {
        Ok(g) => g,
        Err(e) => {
            for i in 0..jobs.len() {
                each(i, Err(format!("No graphics: {e}")));
            }
            return;
        }
    };
    let mut ren = Renderer::new(&gpu, false);
    let (write, read) = crate::config::denoise_dirs();
    let dirs = DenoiseDirs { write, read };
    for (i, (file, sidecar)) in jobs.into_iter().enumerate() {
        let r = (|| {
            let id = file.to_string_lossy().to_string();
            let (mut ph, opened) = open_photo(&mut ren, &id, &file, sidecar.as_deref(), &dirs)?;
            if let Some(pr) = opened.problem {
                return Err(pr);
            }
            let s = opened.settings;
            if let Some(src) = ph.source(s.g("aiDenoise"), &dirs) {
                ren.set_source(src);
            }
            let dn = ph.denoised.as_deref().filter(|_| ph.dn_shown > 0.0).map(|d| (d.as_slice(), ph.dn_shown as f32 / 100.0));
            let mut last = None;
            let mut parts = Parts { raw: &ph.raw, dn, last: &mut last };
            let pic = export::export(&mut ren, &ph.info, &s, edge, gpu.max_tex, &mut parts, |_, _| {})?;
            Ok((pic.w, pic.h, pic.rgb))
        })();
        each(i, r);
    }
}
