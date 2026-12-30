//! Develop (3.x src/components/develop.jsx): the photo drawn by 4.0's engine
//! (the same pipeline as 3.x, pixel for pixel), Lightroom's panels on the
//! right, and the edits saved to the sidecar as 3.x writes them.

pub mod copy;
mod copyui;
mod crop;
mod engine;
mod grade;
mod masking;
mod photomenu;
mod place;
mod psdlayers;
pub mod psdsave;
mod retouch;
mod rtmenu;
mod rtselect;
mod maskadjust;
mod rpanel;
mod scope;
mod tonecurve;
pub use masking::ai_ring;
pub use retouch::curve_box;
pub use engine::{export_batch, ExportItem, ExportMsg, ExportOpts};
pub mod panels;

use crate::app::Shared;
use crate::theme::{self, *};
use crate::widgets;
use egui::{Align2, CornerRadius, FontId, Key, Sense, Stroke, TextureHandle, Ui};
use engine::{Done, Engine, Job, Place};
use flightroom_core::library::{self, Photo};
use flightroom_engine::color::TempTint;
use flightroom_engine::params::{Settings, COLORS, LINEAR_CURVE};
use panels::{Change, SECTIONS};
use std::path::Path;
use std::time::{Duration, Instant};

const PANEL: f32 = 316.0;
const LEFT: f32 = 248.0;
const CELL: f32 = 96.0;
const STRIP: f32 = 112.0;

const PROFILES: [(&str, &str); 4] = [
    ("adobe", "Adobe Color"),
    ("standard", "Adobe Standard"),
    ("camera", "Camera Standard"),
    ("agx", "AgX (darktable)"),
];
const WB_PRESETS: [(&str, f64, f64); 9] = [
    ("As Shot", 0.0, 0.0),
    ("Auto", 0.0, 0.0),
    ("Daylight", 5500.0, 10.0),
    ("Cloudy", 6500.0, 10.0),
    ("Shade", 7500.0, 10.0),
    ("Tungsten", 2850.0, 0.0),
    ("Fluorescent", 3800.0, 21.0),
    ("Flash", 5500.0, 0.0),
    ("Custom", 0.0, 0.0),
];
const TONE_MAPPERS: [(&str, &str); 4] = [
    ("none", "Standard"),
    ("sigmoid", "Sigmoid"),
    ("agx", "AgX"),
    ("filmic", "Filmic RGB"),
];
const VIGNETTE_STYLES: [(f64, &str); 3] = [
    (1.0, "Highlight Priority"),
    (2.0, "Color Priority"),
    (3.0, "Paint Overlay"),
];
const GLOW_STYLES: [(f64, &str); 5] = [
    (2.0, "Bloom"),
    (1.0, "Diffusion"),
    (3.0, "Halation"),
    (4.0, "Motion"),
    (5.0, "Streak"),
];
const MIX_COLORS: [egui::Color32; 8] = [
    egui::Color32::from_rgb(0xe5, 0x4b, 0x4b),
    egui::Color32::from_rgb(0xf0, 0x8a, 0x3c),
    egui::Color32::from_rgb(0xe8, 0xd0, 0x45),
    egui::Color32::from_rgb(0x5c, 0xc0, 0x5c),
    egui::Color32::from_rgb(0x4c, 0xc6, 0xc6),
    egui::Color32::from_rgb(0x4d, 0x7d, 0xe0),
    egui::Color32::from_rgb(0x96, 0x6c, 0xd8),
    egui::Color32::from_rgb(0xd6, 0x5c, 0xb8),
];

struct Open {
    id: String,
    sidecar: String,
    as_shot: TempTint,
    s: Settings,
    problem: Option<String>,
    camera: String,
    model: Option<String>,
    shot: String,
    denoised: bool,
    raw_file: bool,
    sensor: [f64; 2],
    orientation: u32,
    lens: Option<flightroom_core::lens::Lens>,
    /// One of Retouch's documents: its work is saved into the Photoshop file.
    document: bool,
}

struct Shown {
    tex: TextureHandle,
    size: [u32; 2],
    place: Place,
    full: [u32; 2],
    before: bool,
}

pub struct Develop {
    engine: Option<Engine>,
    graphics: String,
    list: Vec<Photo>,
    cur: usize,
    open: Option<Open>,
    loading: Option<String>,
    /// The photo being opened was online only (OneDrive) when asked for.
    downloading: bool,
    error: Option<String>,
    shown: Option<Shown>,
    gen: u64,
    sent: Option<(
        u32,
        u32,
        Place,
        bool,
        Option<flightroom_engine::render::MaskView>,
        bool,
        Option<flightroom_engine::render::Frame>,
    )>,
    dirty: bool,
    /// The point of the frame at the stage's centre while zoomed (fractions of the frame).
    zoom: Option<(f64, f64)>,
    /// How far zoomed: screen pixels per developed pixel (1 = 100%).
    zk: f64,
    before: bool,
    /// Tone curve's Adjust tab (3.x flightroom-curve-mode); Color grading's view; wheels hidden while their eye is held.
    pub(crate) curve_mode: String,
    curve_mode_changed: bool,
    grade_view: String,
    grade_hidden: std::collections::HashSet<String>,
    /// J: clipped shadows and highlights shown.
    clip: bool,
    /// R: Crop & straighten (the whole photo shows, the crop on top).
    crop_mode: bool,
    crop_drag: Option<crop::Drag>,
    /// How far the photo has been moved behind the crop frame, in photo pixels on screen axes.
    crop_off: [f64; 2],
    /// For the crop test: the frame as last drawn.
    #[cfg(test)]
    pub crop_box: Option<egui::Rect>,
    crop_overlay_cfg: String,
    /// The rating and zoom keys (Settings), for the menus' hints.
    keys_cfg: Vec<String>,
    menu_act: Option<photomenu::MenuAct>,
    curve_drag: Option<usize>,
    /// The white balance selector (W) is on: a click on the photo sets the white balance.
    pub(super) picking: bool,
    /// The shown picture's pixels while Point Color samples from it.
    shown_px: Option<(u32, u32, Vec<u8>, Place)>,
    /// The filmstrip's developed thumbnail (3.x develop/thumbs.js): wanted from this draw on
    /// (after an edit), and the latest clean fitted picture made small (photo id, draw, JPEG).
    thumb_after: Option<u64>,
    thumb: Option<(String, u64, Vec<u8>)>,
    undo: Vec<Settings>,
    redo: Vec<Settings>,
    /// The settings at the start of a drag (one undo step for the whole drag).
    drag_start: Option<Settings>,
    save_at: Option<Instant>,
    /// A Retouch document has changes to write (since).
    doc_at: Option<Instant>,
    doc_saving: bool,
    docs: psdsave::Docs,
    export: Option<crate::export_dialog::ExportDialog>,
    hist: Box<[[u32; 256]; 3]>,
    /// The histogram without the tone curve (3.x bins.pre), behind the curve.
    hist_pre: Box<[[u32; 256]; 3]>,
    scope: scope::Scope,
    preview: Option<(TextureHandle, [u32; 2])>,
    /// The Stars… filter (3.x cull filter values: all, rated, unrated, stars:N+, stars:N).
    filter: String,
    scroll_strip: bool,
    /// How far the filmstrip is scrolled (for keeping the photo in view).
    strip_off: f32,
    pub(crate) mk: masking::Masking,
    /// AI Denoise running: tiles done, of how many, since when.
    dn_run: Option<(usize, usize, Instant)>,
    /// Its download just finished: start it.
    denoise_wanted: bool,
    gr: grade::Grade,
    rt: retouch::Rt,
    cp: copyui::Cp,
    /// The photo was let go of while away from Develop: open it again on return.
    released: bool,
}

impl Develop {
    pub fn new(ai: std::sync::Arc<flightroom_ai::Ai>) -> Self {
        Develop {
            engine: None,
            graphics: String::new(),
            list: Vec::new(),
            cur: 0,
            open: None,
            loading: None,
            downloading: false,
            error: None,
            shown: None,
            gen: 0,
            sent: None,
            dirty: false,
            zoom: None,
            zk: 1.0,
            before: false,
            curve_mode: String::new(),
            curve_mode_changed: false,
            grade_view: "3way".into(),
            grade_hidden: Default::default(),
            clip: false,
            crop_mode: false,
            crop_drag: None,
            crop_off: [0.0; 2],
            #[cfg(test)]
            crop_box: None,
            crop_overlay_cfg: String::new(),
            keys_cfg: Vec::new(),
            menu_act: None,
            curve_drag: None,
            picking: false,
            shown_px: None,
            thumb_after: None,
            thumb: None,
            undo: Vec::new(),
            redo: Vec::new(),
            drag_start: None,
            save_at: None,
            doc_at: None,
            doc_saving: false,
            docs: Default::default(),
            export: None,
            hist: Box::new([[0; 256]; 3]),
            hist_pre: Box::new([[0; 256]; 3]),
            scope: Default::default(),
            preview: None,
            filter: "all".into(),
            scroll_strip: true,
            strip_off: 0.0,
            mk: masking::Masking::new(ai),
            dn_run: None,
            denoise_wanted: false,
            gr: grade::Grade::default(),
            rt: retouch::Rt::default(),
            cp: Default::default(),
            released: false,
        }
    }

    /// Screenshot test: shows the masks panel and asks for one AI mask.
    #[cfg(test)]
    pub fn test_mask(&mut self, kind: Option<&str>) {
        self.mk.on = true;
        if let Some(k) = kind {
            self.run_ai(k, None);
        }
    }

    /// Screenshot test: runs AI Denoise at 50; then says when it is done.
    #[cfg(test)]
    pub fn test_denoise(&mut self, ctx: &egui::Context) {
        self.change(|s| s.set("aiDenoise", 50.0), true);
        self.start_denoise(ctx);
    }

    #[cfg(test)]
    pub fn test_denoise_state(&self) -> (bool, bool) {
        (self.dn_run.is_some(), self.open.as_ref().is_some_and(|o| o.denoised))
    }

    /// For the screenshots: an adjustment layer, as the Layers panel's button adds it.
    #[cfg(test)]
    pub fn test_adjust(&mut self, t: &str) {
        self.test_add_adjustment(t);
    }

    #[cfg(test)]
    pub fn test_crop(&self) -> flightroom_engine::params::Crop {
        self.open.as_ref().and_then(|o| o.s.crop).unwrap()
    }

    pub fn retouch_on(&self) -> bool {
        self.rt.on
    }

    pub fn set_retouch(&mut self, on: bool) {
        self.rt.on = on;
        if on {
            self.mk.on = false;
        }
    }

    #[cfg(test)]
    pub fn has_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn has_photo(&self) -> bool {
        !self.list.is_empty()
    }

    /// Lets go of the open photo and everything drawn for it (memory on the
    /// graphics card and in RAM), after a while away from Develop. It opens
    /// again when Develop is shown. Not while something is still working on it
    /// (then it answers false: try again later).
    pub fn release(&mut self) -> bool {
        if self.open.is_none() && self.loading.is_none() {
            return true;
        }
        let working = self.loading.is_some()
            || self.dn_run.is_some()
            || self.denoise_wanted
            || self.grade_working()
            || self.mk.busy.is_some()
            || self.save_at.is_some()
            || self.doc_at.is_some()
            || self.doc_saving
            || self.export.is_some();
        let Some(e) = self.engine.as_ref() else { return true };
        if working {
            return false;
        }
        e.send(Job::Release);
        self.open = None;
        self.shown = None;
        self.sent = None;
        self.zoom = None;
        self.undo.clear();
        self.redo.clear();
        self.mk.photo_changed();
        self.grade_photo_changed();
        self.released = true;
        true
    }

    /// The Export dialog, for the photo on screen (with its settings as they are now) or the others shown.
    pub(crate) fn open_export(&mut self) {
        let Some(o) = &self.open else { return };
        let Some(p) = self.list.iter().find(|p| p.id == o.id).cloned() else { return };
        let file = p.raw.clone().unwrap_or_else(|| library::photo_file(&p.id).to_string());
        let folder = Path::new(&file).parent().map_or(String::new(), |d| d.to_string_lossy().to_string());
        let rated: Vec<Photo> = self.list.iter().filter(|x| x.rating.unwrap_or(0) > 0).cloned().collect();
        let this = Some(ExportItem { photo: p, settings: Some(Box::new(o.s.clone())) });
        self.export = Some(crate::export_dialog::ExportDialog::new(crate::export_dialog::Choices { this, selected: Vec::new(), shown: Vec::new(), rated, folder }));
    }

    /// Shows these photos (a folder, or the Library's grid), starting at `at`.
    pub fn show(&mut self, sh: &mut Shared, ctx: &egui::Context, list: Vec<Photo>, at: usize) {
        self.flush(sh);
        self.list = list;
        self.filter = "all".into();
        self.cur = at.min(self.list.len().saturating_sub(1));
        self.scroll_strip = true;
        self.load(ctx);
    }

    fn engine(&mut self, ctx: &egui::Context) -> &Engine {
        let ai = self.mk.ai.clone();
        self.engine.get_or_insert_with(|| {
            let (write, read) = crate::config::denoise_dirs();
            Engine::start(ctx.clone(), ai, engine::DenoiseDirs { write, read })
        })
    }

    fn load(&mut self, ctx: &egui::Context) {
        let Some(p) = self.list.get(self.cur).cloned() else {
            return;
        };
        if self.open.as_ref().is_some_and(|o| o.id == p.id)
            || self.loading.as_deref() == Some(p.id.as_str())
        {
            return;
        }
        self.open = None;
        self.shown = None;
        self.zoom = None;
        self.crop_drag = None;
        self.crop_off = [0.0; 2];
        self.mk.photo_changed();
        self.grade_photo_changed();
        self.sent = None;
        self.error = None;
        self.undo.clear();
        self.redo.clear();
        let file = p
            .raw
            .clone()
            .unwrap_or_else(|| library::photo_file(&p.id).to_string());
        self.loading = Some(p.id.clone());
        self.downloading = flightroom_core::catalog::cloud_only(Path::new(&file));
        self.engine(ctx).open(p.id.clone(), file.into(), p.sidecar.clone().into());
    }

    fn go(&mut self, sh: &mut Shared, ctx: &egui::Context, to: isize) {
        if self.list.is_empty() {
            return;
        }
        let to = to.clamp(0, self.list.len() as isize - 1) as usize;
        if to != self.cur && self.dn_run.is_some() {
            sh.say("AI Denoise is running: cancel it first to go to another photo".into());
            return;
        }
        if to != self.cur {
            self.flush(sh);
            self.cur = to;
            self.scroll_strip = true;
            self.load(ctx);
        }
    }

    /// Writes a pending save now (moving to another photo, leaving Develop); a
    /// Retouch document is written into at once too.
    pub fn flush(&mut self, sh: &mut Shared) {
        self.flush_soon(sh);
        self.save_doc_now();
    }

    /// Writes a pending sidecar save; a Retouch document is written into a little later.
    fn flush_soon(&mut self, sh: &mut Shared) {
        if self.save_at.take().is_some() {
            if let Some(o) = &self.open {
                if o.problem.is_none() {
                    sh.save_develop(o.sidecar.clone(), flightroom_engine::save::to_xmp(&o.s));
                    // Edited: not as exported any more (3.x session.js edited).
                    crate::exported::set_exported(&[&o.id], false);
                    if let Some(p) = self.list.iter_mut().find(|p| p.id == o.id) {
                        p.developed = true;
                    }
                    if o.document {
                        self.doc_at = Some(Instant::now());
                    }
                }
            }
        }
    }

    /// Writes the open Retouch document now, when it has changes waiting.
    fn save_doc_now(&mut self) {
        if self.doc_at.take().is_none() {
            return;
        }
        if let (Some(o), Some(e)) = (&self.open, &self.engine) {
            if o.document {
                e.send(Job::SaveDoc { id: o.id.clone(), s: Box::new(o.s.clone()) });
                self.doc_saving = true;
            }
        }
    }

    fn take(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        let Some(e) = &self.engine else { return };
        let msgs: Vec<Done> = e.rx.try_iter().collect();
        for m in msgs {
            if self.grade_done(sh, &m) {
                continue;
            }
            match m {
                Done::Saw { .. } | Done::GradeStep { .. } | Done::Graded { .. } | Done::GradeFailed { .. } => {}
                Done::Graphics(name) => self.graphics = name,
                Done::Auto { id, set, wb, err } => {
                    if self.open.as_ref().is_some_and(|o| o.id == id) {
                        if let Some(e) = err {
                            sh.say(e);
                        } else if !set.is_empty() {
                            self.change(
                                move |s| {
                                    for (k, v) in set {
                                        s.set(k, v);
                                    }
                                    if let Some(w) = wb {
                                        s.wb = w.into();
                                    }
                                },
                                true,
                            );
                        }
                    }
                }
                Done::Picture { id, pic, want } => self.rt_picture(id, pic, want),
                Done::SavedDoc { id, err } => {
                    self.doc_saving = false;
                    if let Some(e) = err {
                        let name = self.list.iter().find(|p| p.id == id).map_or(id.clone(), |p| p.name.clone());
                        sh.say(format!("Couldn't save {name}: {e}"));
                    }
                }
                Done::Document(r) => match r {
                    Ok(path) => self.open_document(sh, &path),
                    Err(e) => sh.say(format!("Couldn't make the Retouch document: {e}")),
                },
                Done::Opened(o) => {
                    if self.loading.as_deref() != Some(o.id.as_str()) {
                        continue;
                    }
                    self.loading = None;
                    let mut o = o;
                    // A Photoshop document's layers, rebuilt in Retouch.
                    let mut psd_changed = false;
                    let mut psd_rebuilt = false;
                    if let Some((layers, notes, changed)) = o.psd.take() {
                        if changed || o.settings.layers.is_empty() {
                            psd_changed = changed;
                            psd_rebuilt = true;
                            let n = layers.len();
                            o.settings.layers = layers;
                            let more = if notes.len() > 2 { format!(" and {} more", notes.len() - 2) } else { String::new() };
                            let left = if notes.is_empty() { String::new() } else { format!(". Not carried over: {}{more}", notes[..notes.len().min(2)].join("; ")) };
                            sh.say(format!("{n} Photoshop layer{} opened in Retouch{left}", if n == 1 { "" } else { "s" }));
                        }
                    }
                    self.rt.reset(&o.settings.layers);
                    let sidecar = self
                        .list
                        .iter()
                        .find(|p| p.id == o.id)
                        .map(|p| p.sidecar.clone())
                        .unwrap_or_default();
                    self.open = Some(Open {
                        id: o.id,
                        sidecar,
                        as_shot: o.as_shot,
                        s: o.settings,
                        problem: o.problem,
                        camera: o.camera,
                        model: o.model,
                        shot: o.shot,
                        denoised: o.denoised,
                        raw_file: o.raw_file,
                        sensor: o.sensor,
                        orientation: o.orientation,
                        lens: o.lens,
                        document: o.document,
                    });
                    if psd_changed {
                        self.save_at = Some(Instant::now());
                    } else if psd_rebuilt && o.document {
                        // Photoshop's layers rebuilt: the document gets Flightroom's own copy of them.
                        self.doc_at = Some(Instant::now());
                    }
                    self.dirty = true;
                }
                Done::Drawn {
                    gen,
                    id,
                    w,
                    h,
                    rgba,
                    place,
                    full,
                } => {
                    if self.open.as_ref().is_none_or(|o| o.id != id) || gen + 50 < self.gen {
                        continue;
                    }
                    let img =
                        egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                    if place == Place::Fit {
                        self.set_preview(&ctx, &rgba, w as usize, h as usize);
                    }
                    self.shown_px = self.mk.sampling.then(|| (w, h, rgba.clone(), place));
                    // Clean (no Before, mask colour, clipping or crop frame) and after an edit: made small for the filmstrips.
                    let clean = self.sent.as_ref().is_some_and(|s| !s.3 && s.4.is_none() && !s.5 && s.6.is_none());
                    if place == Place::Fit && clean && self.thumb_after.is_some_and(|g| gen >= g) {
                        if let Some(j) = thumb_jpeg(&rgba, w as usize, h as usize) {
                            self.thumb = Some((id.clone(), gen, j));
                        }
                    }
                    let before = self.sent.as_ref().is_some_and(|s| s.3);
                    match &mut self.shown {
                        Some(s) if s.size == [w, h] => {
                            s.tex.set(img, egui::TextureOptions::LINEAR);
                            s.place = place;
                            s.full = full;
                            s.before = before;
                        }
                        _ => {
                            let tex =
                                ctx.load_texture("develop", img, egui::TextureOptions::LINEAR);
                            self.shown = Some(Shown {
                                tex,
                                size: [w, h],
                                place,
                                full,
                                before,
                            });
                        }
                    }
                }
                Done::AiMasks {
                    id,
                    task,
                    w,
                    h,
                    masks,
                    secs,
                } => self.ai_masks(sh, id, task, w, h, masks, secs),
                Done::AiFailed { err, .. } => self.ai_failed(sh, err),
                Done::DenoiseProgress { id, done, total } => {
                    if self.open.as_ref().is_some_and(|o| o.id == id) {
                        if let Some(r) = &mut self.dn_run {
                            r.0 = done;
                            r.1 = total;
                        }
                    }
                }
                Done::Denoised { id } => {
                    self.dn_run = None;
                    if let Some(o) = self.open.as_mut().filter(|o| o.id == id) {
                        o.denoised = true;
                    }
                    if self
                        .open
                        .as_ref()
                        .is_some_and(|o| o.id == id && o.s.g("aiDenoise") == 0.0)
                    {
                        self.change(|s| s.set("aiDenoise", 50.0), true);
                    }
                    self.dirty = true;
                    sh.say("AI Denoise is done".into());
                    sh.ai_done("AI Denoise is done", photo_name(&id));
                }
                Done::DenoiseFailed { err, .. } => {
                    self.dn_run = None;
                    if err != "cancelled" {
                        sh.say(format!("AI Denoise didn't work: {err}"));
                    }
                }
                Done::Hist { id, w, h, rgba, pre } => {
                    if self.open.as_ref().is_some_and(|o| o.id == id) {
                        let mut bins = [[0u32; 256]; 3];
                        for p in pre.chunks_exact(4) {
                            for c in 0..3 {
                                bins[c][p[c] as usize] += 1;
                            }
                        }
                        *self.hist_pre = bins;
                        self.histogram(&rgba);
                        self.scope.set_pixels(&rgba, w as usize, h as usize);
                    }
                }
                Done::Failed { id, err } => {
                    if self.loading.as_deref() == Some(id.as_str()) {
                        self.loading = None;
                    } else if self.open.as_ref().is_none_or(|o| o.id != id) {
                        // About a photo left behind meanwhile.
                        continue;
                    }
                    self.error = Some(err);
                    sh.say("Develop couldn't draw this photo".into());
                }
            }
        }
    }

    /// The left panel's small copy of the photo (about 448 px across).
    fn set_preview(&mut self, ctx: &egui::Context, rgba: &[u8], w: usize, h: usize) {
        if w == 0 || h == 0 {
            return;
        }
        let step = w.div_ceil(448).max(1);
        let (nw, nh) = (w.div_ceil(step), h.div_ceil(step));
        let mut px = Vec::with_capacity(nw * nh * 4);
        for y in (0..h).step_by(step) {
            for x in (0..w).step_by(step) {
                let i = (y * w + x) * 4;
                px.extend_from_slice(&rgba[i..i + 4]);
            }
        }
        let img = egui::ColorImage::from_rgba_unmultiplied([nw, nh], &px);
        match &mut self.preview {
            Some((t, size)) => {
                t.set(img, egui::TextureOptions::LINEAR);
                *size = [nw as u32, nh as u32];
            }
            None => self.preview = Some((ctx.load_texture("dev-preview", img, egui::TextureOptions::LINEAR), [nw as u32, nh as u32])),
        }
    }

    fn histogram(&mut self, rgba: &[u8]) {
        let mut h = [[0u32; 256]; 3];
        for p in rgba.chunks_exact(4) {
            h[0][p[0] as usize] += 1;
            h[1][p[1] as usize] += 1;
            h[2][p[2] as usize] += 1;
        }
        *self.hist = h;
    }

    /// Changes the settings (one undo step unless a drag is going on).
    pub(crate) fn change(&mut self, f: impl FnOnce(&mut Settings), done: bool) {
        let Some(o) = self.open.as_mut() else { return };
        if o.problem.is_some() {
            return;
        }
        if self.drag_start.is_none() {
            self.drag_start = Some(o.s.clone());
        }
        f(&mut o.s);
        self.thumb_after = Some(self.gen + 1);
        self.thumb = None;
        if done {
            if let Some(before) = self.drag_start.take() {
                self.undo.push(before);
                self.undo.truncate(200);
                self.redo.clear();
            }
        }
        self.dirty = true;
        self.save_at = Some(Instant::now());
    }

    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if std::mem::take(&mut self.released) {
            self.load(&ctx);
        }
        self.take(sh, &ctx);
        // A Retouch document: written into 2.5 s after the last change (rtdocs.jsx useAutosave).
        if let Some(at) = self.doc_at {
            if at.elapsed() > Duration::from_millis(2000) && self.drag_start.is_none() && self.save_at.is_none() {
                self.save_doc_now();
            } else {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
        }
        if let Some(at) = self.save_at {
            if at.elapsed() > Duration::from_millis(500) && self.drag_start.is_none() {
                self.flush_soon(sh);
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        // Saved, and drawn since the last edit: the filmstrips get the photo as developed.
        if self.save_at.is_none() && self.drag_start.is_none() {
            if let (Some(o), Some((tid, _, _))) = (&self.open, &self.thumb) {
                if *tid == o.id && o.problem.is_none() {
                    let (_, _, jpeg) = self.thumb.take().unwrap();
                    self.thumb_after = None;
                    sh.keep_thumb(o.id.clone(), o.sidecar.clone(), jpeg);
                }
            }
        }
        self.file_cmd(sh, &ctx);
        self.new_doc_dialog(sh, &ctx);
        if let Some(d) = &mut self.export {
            if !d.ui(&ctx, sh) {
                self.export = None;
            }
        }
        if self.list.is_empty() && self.rt.on {
            self.retouch_empty(ui);
            return;
        }
        if self.list.is_empty() {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show(ui, |ui| {
                ui.centered_and_justified(|ui| ui.label(widgets::dim("Pick a photo in Culling or the Library, then press D or choose Develop.")));
            });
            return;
        }
        self.take_ai(sh);
        self.grade_finish();
        self.grade_opts(sh);
        if std::mem::take(&mut self.denoise_wanted) {
            self.start_denoise(&ctx);
        }
        self.download_dialog(&ctx);
        self.copy_frame(&ctx, sh);
        if self.dn_run.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        self.keys(ui, sh);
        // Masking and cropping take turns; Retouch has no crop tool.
        if self.crop_mode && (self.mk.sel.is_some() || self.rt.on) {
            self.crop_mode = false;
            self.crop_drag = None;
            self.dirty = true;
        }
        self.crop_overlay_cfg.clone_from(&sh.cfg.crop_overlay);
        self.keys_cfg.clone_from(&sh.cfg.keys);
        self.mk.on = self.mk.sel.is_some() && !self.rt.on;
        egui::Panel::top("dev-bar")
            .exact_size(64.0)
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 20, right: 16, top: 0, bottom: 0 }))
            .show(ui, |ui| self.bar(ui, sh));
        if self.rt.on {
            // Pictures to place: ready ones become layers; files dropped from Explorer start.
            self.poll_place();
            self.place_dropped(&ctx);
        }
        if let Some(t) = self.rt.toast.take() {
            sh.say(t);
        }
        let (show_left, show_right, show_strip) = (sh.cfg.sidebar, sh.cfg.panel, sh.cfg.filmstrip);
        if self.rt.on {
            egui::Panel::top("rt-menus")
                .exact_size(28.0)
                .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(12, 2)))
                .show(ui, |ui| self.rt_menus(ui));
            egui::Panel::top("rt-opts")
                .exact_size(44.0)
                .frame(egui::Frame::new().fill(BG2).inner_margin(egui::Margin::symmetric(16, 0)))
                .show(ui, |ui| self.rt_options(ui));
            egui::Panel::left("rt-tools")
                .exact_size(52.0)
                .frame(egui::Frame::new().fill(BG2))
                .show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.rt_tools(ui)));
        } else if show_left {
            egui::Panel::left("dev-left")
                .exact_size(LEFT)
                .frame(egui::Frame::new().fill(BG2))
                .show(ui, |ui| self.left_panel(ui, sh));
        }
        if show_right {
            let side = egui::Panel::right("dev-panel")
                .exact_size(PANEL)
                .frame(egui::Frame::new().fill(BG2))
                .show(ui, |ui| {
                    if self.rt.on {
                        self.rt_panel(ui);
                    } else {
                        self.panel(ui, sh);
                    }
                });
            // A photo let go beside the layers: placed above the active one.
            if self.rt.on {
                if let Some(d) = place::StripDrag::dropped(&side.response) {
                    self.place_from_strip(d.0, place::Drop::Middle, &ctx);
                }
            }
        }
        if show_strip {
            egui::Panel::bottom("dev-strip")
                .exact_size(STRIP)
                .frame(egui::Frame::new().fill(BG2))
                .show(ui, |ui| self.filmstrip(ui, sh));
        }
        let stage = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(STAGE))
            .show(ui, |ui| {
                self.stage(ui);
                ui.max_rect()
            })
            .inner;
        // 3.x PanelHandle: the edges of the stage show and hide the panels (F7, F8, F6).
        let mut flip = None;
        if !self.rt.on && widgets::panel_handle(ui, widgets::Side::Left, show_left, stage.left(), stage.y_range(), if show_left { "Hide masks (F7)" } else { "Show masks (F7)" }) {
            flip = Some(0);
        }
        if widgets::panel_handle(ui, widgets::Side::Right, show_right, stage.right(), stage.y_range(), if show_right { "Hide adjustments (F8)" } else { "Show adjustments (F8)" }) {
            flip = Some(1);
        }
        if widgets::panel_handle(ui, widgets::Side::Bottom, show_strip, stage.bottom(), stage.x_range(), if show_strip { "Hide filmstrip (F6)" } else { "Show filmstrip (F6)" }) {
            flip = Some(2);
        }
        if let Some(k) = flip {
            let c = &mut sh.cfg;
            match k {
                0 => c.sidebar = !c.sidebar,
                1 => c.panel = !c.panel,
                _ => c.filmstrip = !c.filmstrip,
            }
            c.save();
        }
        if self.rt.on {
            self.rt_dialogs(&ctx);
        }
        self.menu_done(sh);
    }

    fn keys(&mut self, ui: &mut Ui, sh: &mut Shared) {
        if ui.ctx().memory(|m| m.focused().is_some()) {
            return;
        }
        let ctx = ui.ctx().clone();
        let ev = ui.input(|i| i.events.clone());
        for e in ev {
            if !self.rt.on {
                match e {
                    egui::Event::Copy => {
                        self.open_copy();
                        continue;
                    }
                    egui::Event::Paste(_) => {
                        self.paste();
                        continue;
                    }
                    _ => {}
                }
            }
            if self.rt.on {
                match e {
                    egui::Event::Copy => {
                        self.rt_copy(&ctx, false);
                        continue;
                    }
                    egui::Event::Cut => {
                        self.rt_copy(&ctx, true);
                        continue;
                    }
                    egui::Event::Paste(_) => {
                        self.rt_paste();
                        continue;
                    }
                    egui::Event::PasteImage(img) => {
                        self.place_clipboard(&img, &ctx);
                        continue;
                    }
                    _ => {}
                }
                // Space: held, the hand; tapped, zoom.
                if let egui::Event::Key { key: Key::Space, pressed, repeat: false, .. } = e {
                    if pressed {
                        self.rt.space = Some(false);
                    } else if self.rt.space.take() == Some(false) {
                        self.zoom = if self.zoom.is_some() { None } else { Some((0.5, 0.5)) };
                        self.zk = 1.0;
                    }
                    continue;
                }
            }
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = e
            else {
                continue;
            };
            if key == Key::E && modifiers.command && modifiers.shift {
                self.open_export();
                continue;
            }
            if key == Key::E && modifiers.command {
                self.rt.on = !self.rt.on;
                if self.rt.on {
                    self.mk.sel = None;
                }
                continue;
            }
            if self.rt.on && !(modifiers.command && matches!(key, Key::Z | Key::Y)) {
                self.rt_key(key, modifiers);
                continue;
            }
            // Rating and zoom keys come from Settings (3.x keys.js), the number row and pad alike.
            let name = key.name();
            let stars = sh.cfg.keys.iter().take(6).position(|k| k == name).map(|i| if i == 5 { 0 } else { i as i32 + 1 });
            let zoom_key = sh.cfg.keys.get(6).is_some_and(|k| k == name);
            let free = stars.is_none();
            let ready = self.open.as_ref().is_some_and(|o| o.problem.is_none());
            match key {
                Key::Z if modifiers.command && !modifiers.shift => self.step_undo(true),
                Key::Z if modifiers.command && modifiers.shift => self.step_undo(false),
                Key::Y if modifiers.command => self.step_undo(false),
                Key::A if modifiers.command => self.pick_all(),
                Key::Escape if self.picking => self.picking = false,
                Key::Escape if self.mk.sampling => {
                    self.mk.sampling = false;
                    self.shown_px = None;
                }
                k if crate::native::is_delete(k) && self.mk.sel.is_some() && !self.rt.on => {
                    if let Some((mid, _)) = self.mk.sel.take() {
                        self.edit_masks(move |ms| ms.retain(|x| x["id"].as_str() != Some(&mid)), true);
                    }
                }
                // Masks: K brush; [ ] the brush size.
                Key::K if free && ready && !self.before && !modifiers.command => {
                    self.tool("brush", None);
                }
                Key::OpenBracket | Key::CloseBracket if free && self.mk.sel.is_some() && self.sel_part_type().as_deref() == Some("brush") => {
                    let d = if key == Key::CloseBracket { 5.0 } else { -5.0 };
                    self.mk.brush.size = (self.mk.brush.size + d).clamp(1.0, 100.0);
                    masking::keep("brush.json", &self.mk.brush);
                }
                Key::W if !modifiers.command && !modifiers.alt && self.open.is_some() => self.picking = !self.picking,
                Key::Escape if !self.cp.picked.is_empty() => self.cp.picked.clear(),
                _ if modifiers.command || modifiers.alt => {}
                Key::Backslash => {
                    self.before = !self.before;
                    self.dirty = true;
                }
                Key::J => {
                    self.clip = !self.clip;
                    self.dirty = true;
                }
                Key::G if free => self.to_cull(sh),
                Key::R => self.toggle_crop(sh),
                // X while cropping: the ratio between landscape and portrait, as in Lightroom.
                Key::X if free && self.crop_mode => {
                    if let (Some(geo), Some(o)) = (self.geometry(), self.open.as_ref()) {
                        let c = crop::flipped(&geo, o.s.crop.as_ref());
                        self.set_crop(Some(c));
                    }
                }
                Key::M if free && ready && !self.before => {
                    self.tool(if modifiers.shift { "radial" } else { "linear" }, None);
                }
                Key::O if free && ready && !self.before => {
                    self.mk.overlay = !self.mk.overlay;
                    self.dirty = true;
                }
                Key::H if free && ready && !self.before && self.mk.sel.is_some() => self.mk.pins = !self.mk.pins,
                Key::Escape => {
                    if self.mk.sel.is_some() {
                        self.mk.sel = None;
                    } else {
                        if self.crop_mode {
                            self.crop_mode = false;
                            self.crop_drag = None;
                            self.dirty = true;
                        }
                        self.zoom = None;
                    }
                }
                Key::Enter if self.crop_mode => {
                    self.crop_mode = false;
                    self.crop_drag = None;
                    self.dirty = true;
                }
                _ if zoom_key => {
                    if !self.crop_mode {
                        self.zoom = if self.zoom.is_some() { None } else { Some((0.5, 0.5)) };
                        self.zk = 1.0;
                    }
                }
                _ if stars.is_some() => {
                    let n = stars.unwrap_or(0);
                    if let Some(p) = self.list.get_mut(self.cur) {
                        p.rating = Some(n);
                        let p = p.clone();
                        sh.rate(p, n);
                        sh.say(if n > 0 { format!("{} saved", "★".repeat(n as usize)) } else { "Stars cleared".into() });
                    }
                }
                Key::ArrowRight => self.step(sh, &ctx, 1),
                Key::ArrowLeft => self.step(sh, &ctx, -1),
                Key::Home => {
                    if let Some(&i) = self.visible().first() {
                        self.go(sh, &ctx, i as isize);
                    }
                }
                Key::End => {
                    if let Some(&i) = self.visible().last() {
                        self.go(sh, &ctx, i as isize);
                    }
                }
                _ => {}
            }
        }
    }

    fn step_undo(&mut self, back: bool) {
        let Some(o) = self.open.as_mut() else { return };
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some(s) = from.pop() {
            to.push(std::mem::replace(&mut o.s, s));
            self.dirty = true;
            self.save_at = Some(Instant::now());
        }
    }

    /// The photos the Stars… filter lets through (indices into the list); the
    /// one on screen always stays in.
    fn visible(&self) -> Vec<usize> {
        (0..self.list.len()).filter(|&i| i == self.cur || in_filter(&self.filter, self.list[i].rating.unwrap_or(0))).collect()
    }

    /// The next or previous photo the filter lets through.
    fn step(&mut self, sh: &mut Shared, ctx: &egui::Context, dir: isize) {
        let vis = self.visible();
        let Some(pos) = vis.iter().position(|&i| i == self.cur) else { return };
        let to = pos as isize + dir;
        if to >= 0 && (to as usize) < vis.len() {
            self.go(sh, ctx, vis[to as usize] as isize);
        }
    }

    /// Back to Culling, on this photo (G).
    fn to_cull(&mut self, sh: &mut Shared) {
        let Some(p) = self.list.get(self.cur) else { return };
        let file = library::photo_file(&p.id);
        let folder = Path::new(&file).parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        sh.pending = Some(crate::library_view::Action::Cull { folder, id: p.id.clone() });
    }

    /// 3.x's Develop header (.cull-bar): the photo and where it is, then Stars…,
    /// Develop | Retouch, Culling, undo, redo, before/after and Export.
    fn bar(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        let vis = self.visible();
        let pos = vis.iter().position(|&i| i == self.cur).map_or(0, |p| p + 1);
        let p = self.list.get(self.cur).cloned();
        let title = p.as_ref().map(|p| {
            let base = p.name.rsplit_once('.').map_or(p.name.as_str(), |(a, _)| a).to_string();
            match p.copy {
                Some(n) => format!("{base} · Copy {n}"),
                None => base,
            }
        });
        let ratings: Vec<i32> = self.list.iter().map(|p| p.rating.unwrap_or(0)).collect();
        let count = |f: &str| ratings.iter().filter(|&&r| in_filter(f, r)).count().to_string();
        let opts: Vec<(String, String, String)> = STAR_FILTERS.iter().map(|(k, l)| (k.to_string(), l.to_string(), if *k == "all" { ratings.len().to_string() } else { count(k) })).collect();
        ui.horizontal_centered(|ui| {
            ui.vertical(|ui| {
                ui.add_space(13.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                let name = ui.label(egui::RichText::new(title.unwrap_or_default()).font(theme::semibold(15.0)).color(TEXT));
                // 3.x ExportedTag beside the name.
                if self.open.as_ref().is_some_and(|o| crate::exported::is_exported(&o.id)) {
                    crate::exported::paint_pill(ui.painter(), name.rect.right() + 8.0, name.rect.center().y);
                }
                ui.label(egui::RichText::new(format!("{pos} of {}", vis.len())).size(12.0).color(MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let has = self.open.is_some();
                if ui.add_enabled_ui(has, |ui| widgets::btn(ui, Some("export"), "Export", widgets::Kind::Primary, true)).inner.on_hover_text(crate::native::t("Export JPEG (Ctrl+Shift+E)")).clicked() {
                    self.open_export();
                }
                if !self.rt.on {
                    let kind = if self.crop_mode { widgets::Kind::Primary } else { widgets::Kind::Normal };
                    if ui.add_enabled_ui(has, |ui| widgets::btn(ui, Some("crop"), if self.crop_mode { "Done" } else { "Crop" }, kind, true)).inner.on_hover_text("Crop and straighten (R)").clicked() {
                        self.toggle_crop(sh);
                    }
                }
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                let tip = if self.before { "Showing before (\\)" } else { "Before / after (\\)" };
                if ui.add_enabled_ui(has, |ui| widgets::icon_btn(ui, "compare", tip, self.before, 32.0, 16.0)).inner.clicked() {
                    self.before = !self.before;
                    self.dirty = true;
                }
                if ui.add_enabled_ui(has, |ui| widgets::icon_btn(ui, "redo", "Redo (Ctrl+Y)", false, 32.0, 16.0)).inner.clicked() {
                    self.step_undo(false);
                }
                if ui.add_enabled_ui(has, |ui| widgets::icon_btn(ui, "undo", "Undo (Ctrl+Z)", false, 32.0, 16.0)).inner.clicked() {
                    self.step_undo(true);
                }
                ui.add_space(12.0);
                if widgets::icon_btn(ui, "photo", "Back to Culling (G)", false, 32.0, 16.0).clicked() {
                    self.to_cull(sh);
                }
                ui.add_space(10.0);
                ui.spacing_mut().item_spacing.x = 8.0;
                let mut rt = self.rt.on;
                if widgets::seg_small(ui, &mut rt, &[(false, "Develop"), (true, "Retouch")]) {
                    self.rt.on = rt;
                    if rt {
                        self.mk.sel = None;
                    }
                }
                let label = if self.filter == "all" { "Stars…".to_string() } else { STAR_FILTERS.iter().find(|f| f.0 == self.filter).map_or("Stars…", |f| f.1).to_string() };
                let mut pick = None;
                crate::widgets::Dd::from_id_salt("dev-stars").width(128.0).size(30.0, 13.0).on(self.filter != "all").tip("Show photos by star rating").selected_text(label).show_ui(ui, |ui| {
                    for (k, l, n) in &opts {
                        if crate::widgets::Item::new(l).hint(n).checked(*k == self.filter).show(ui) {
                            pick = Some(k.clone());
                        }
                    }
                });
                if let Some(f) = pick {
                    self.filter = f;
                    // The photo on screen leaves when it doesn't fit: the first one that does is shown.
                    let cur_ok = self.list.get(self.cur).is_some_and(|p| in_filter(&self.filter, p.rating.unwrap_or(0)));
                    if !cur_ok {
                        if let Some(i) = (0..self.list.len()).find(|&i| in_filter(&self.filter, self.list[i].rating.unwrap_or(0))) {
                            self.go(sh, &ctx, i as isize);
                        }
                    }
                    self.scroll_strip = true;
                }
            });
        });
    }

    fn stage(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        let ppp = ctx.pixels_per_point();
        let painter = ui.painter_at(rect);
        let resp = ui.interact(
            rect,
            ui.scope_id().with("dev-stage"),
            Sense::click_and_drag(),
        );
        if let Some(e) = &self.error {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                e,
                FontId::proportional(14.0),
                MUTED,
            );
            if self.open.is_none() && self.loading.is_none() && resp.clicked() {
                self.load(&ctx);
            }
            return;
        }
        let Some(o) = &self.open else {
            if self.loading.is_some() {
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    if self.downloading { "Downloading this photo from the cloud…\nYou can work on other photos meanwhile." } else { "Opening the RAW file…" },
                    FontId::proportional(14.0),
                    MUTED,
                );
            }
            return;
        };
        let area = rect;
        let (vw, vh) = (
            (area.width() * ppp).round().max(1.0) as u32,
            (area.height() * ppp).round().max(1.0) as u32,
        );
        let geo = flightroom_engine::render::Geometry::new(o.sensor[0], o.sensor[1], o.orientation, o.lens.clone());
        // Cropping: the whole photo, turned by the straighten angle, a little in from the edges.
        let crop_view = (self.crop_mode && !self.rt.on).then(|| crop::whole_view(&geo, o.s.crop.as_ref()));
        let fr = crop_view.unwrap_or_else(|| geo.frame(o.s.crop.as_ref()));
        let full = [(2.0 * fr.hw).round().max(1.0), (2.0 * fr.hh).round().max(1.0)];
        let margin = if crop_view.is_some() { (28.0 * ppp).round() as u32 } else { 0 };
        let (fw, fh) = (vw.saturating_sub(2 * margin).max(1), vh.saturating_sub(2 * margin).max(1));
        // Fitted: device pixels per developed pixel (never above 100%).
        let fit_k = (fw as f64 / full[0]).min(fh as f64 / full[1]).min(1.0);
        if crop_view.is_some() {
            self.zoom = None;
        }
        // Where the developed frame sits on the stage, and the upright photo (0-1) in it.
        let mut frame_rect = match self.zoom {
            None => egui::Rect::from_center_size(
                area.center(),
                egui::vec2((full[0] * fit_k) as f32 / ppp, (full[1] * fit_k) as f32 / ppp),
            ),
            Some((cx, cy)) => {
                let whole = egui::vec2((full[0] * self.zk) as f32 / ppp, (full[1] * self.zk) as f32 / ppp);
                egui::Rect::from_min_size(
                    egui::pos2(rect.center().x - cx as f32 * whole.x, rect.center().y - cy as f32 * whole.y),
                    whole,
                )
            }
        };
        // Cropping: the frame's own drags first, so the photo and the frame are drawn from the same moment.
        let mut on_crop = false;
        if let Some(v) = &crop_view {
            let k = frame_rect.width() as f64 / full[0];
            if o.problem.is_none() && self.shown.is_some() {
                on_crop = self.crop_input(ui, area, &geo, v, k);
            }
            frame_rect = frame_rect.translate(egui::vec2((self.crop_off[0] * k) as f32, (self.crop_off[1] * k) as f32));
        }
        let frame_rect = frame_rect;
        let f2o = geo.frame_to_oriented(&fr);
        let o2f = flightroom_engine::color::inv3(&f2o);
        let (ow, oh) = (geo.ow, geo.oh);
        let to_screen = |u: f64, v: f64| {
            let [fx, fy] = flightroom_engine::render::ap(&o2f, u * ow, v * oh);
            egui::pos2(
                frame_rect.left() + ((fx + 1.0) / 2.0) as f32 * frame_rect.width(),
                frame_rect.top() + ((fy + 1.0) / 2.0) as f32 * frame_rect.height(),
            )
        };
        let from_screen = |q: egui::Pos2| {
            let fx = ((q.x - frame_rect.left()) / frame_rect.width()) as f64 * 2.0 - 1.0;
            let fy = ((q.y - frame_rect.top()) / frame_rect.height()) as f64 * 2.0 - 1.0;
            let [x, y] = flightroom_engine::render::ap(&f2o, fx, fy);
            (x / ow, y / oh)
        };
        // The spot under the pointer, for the Vectorscope (frame fractions, +y down).
        self.scope.hover = resp.hover_pos().filter(|q| crop_view.is_none() && frame_rect.contains(*q)).map(|q| {
            [((q.x - frame_rect.left()) / frame_rect.width()), ((q.y - frame_rect.top()) / frame_rect.height())]
        });
        let pct = (frame_rect.width() * ppp / full[0] as f32 * 100.0).round();
        let ready = self.open.as_ref().is_some_and(|o| o.problem.is_none()) && self.shown.is_some();
        let picking = (self.picking || self.mk.sampling) && ready;
        let on_handle = if picking {
            false
        } else if crop_view.is_some() {
            on_crop
        } else if self.rt.on {
            ready && self.rt_stage(ui, &resp, ow, oh, &to_screen, &from_screen)
        } else {
            ready && self.handles(ui, &resp, ow / oh, &to_screen, &from_screen)
        };
        // Point Color: the colour where clicked (3.x pickPoint, 3x3 of the shown picture).
        if self.mk.sampling && ready && resp.clicked() {
            if let (Some(q), Some((w, h, px, place))) = (resp.interact_pointer_pos(), self.shown_px.as_ref()) {
                let fx = ((q.x - frame_rect.left()) / frame_rect.width()) as f64;
                let fy = ((q.y - frame_rect.top()) / frame_rect.height()) as f64;
                let (x, y) = match *place {
                    Place::Fit => (fx * *w as f64, fy * *h as f64),
                    Place::Part { k, tx, ty } => (fx * full[0] * k - tx as f64, fy * full[1] * k - ty as f64),
                };
                if (0.0..*w as f64).contains(&x) && (0.0..*h as f64).contains(&y) && *w >= 3 && *h >= 3 {
                    let x0 = (x as i64 - 1).clamp(0, *w as i64 - 3) as usize;
                    let y0 = (y as i64 - 1).clamp(0, *h as i64 - 3) as usize;
                    let mut c = [0.0f64; 3];
                    for j in 0..3 {
                        for i in 0..3 {
                            let at = ((y0 + j) * *w as usize + x0 + i) * 4;
                            for (k, ck) in c.iter_mut().enumerate() {
                                *ck += px[at + k] as f64 / 255.0 / 9.0;
                            }
                        }
                    }
                    self.pick_point(c);
                }
            }
            self.mk.sampling = false;
            self.shown_px = None;
        }
        // The white balance selector: the camera colour where clicked.
        if picking && self.picking && resp.clicked() {
            if let Some(q) = resp.interact_pointer_pos() {
                let fx = ((q.x - frame_rect.left()) / frame_rect.width()) as f64 * 2.0 - 1.0;
                let fy = ((q.y - frame_rect.top()) / frame_rect.height()) as f64 * 2.0 - 1.0;
                self.picking = false;
                self.auto(engine::Auto::Pick([fx, fy]));
            }
        }
        if !self.rt.on && !picking {
            let keys = self.keys_cfg.clone();
            widgets::context_menu(&resp, |ui| self.photo_menu(ui, &keys, true));
        }
        let Some(o) = &self.open else { return };
        let cur_k = if self.zoom.is_some() { self.zk } else { fit_k };
        // Zoom: the spot under the pointer stays where it is (3.x zoomTo).
        let zoom_to = |pos: egui::Pos2, k: f64| -> (f64, f64) {
            let fx = ((pos.x - frame_rect.left()) / frame_rect.width()) as f64;
            let fy = ((pos.y - frame_rect.top()) / frame_rect.height()) as f64;
            (
                fx - ((pos.x - rect.center().x) * ppp) as f64 / (full[0] * k),
                fy - ((pos.y - rect.center().y) * ppp) as f64 / (full[1] * k),
            )
        };
        if crop_view.is_none() {
            // A click zooms to 100% where clicked, or back to fit; drag to move around.
            if resp.clicked() && !on_handle && !picking {
                match self.zoom {
                    Some(_) => self.zoom = None,
                    None => {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            self.zoom = Some(zoom_to(pos, 1.0));
                            self.zk = 1.0;
                        }
                    }
                }
            }
            // The wheel zooms about the pointer, from fitting the screen up to 3200%.
            // In a browser's pixels: a mouse notch is about 100.
            // On a Mac's trackpad a pinch zooms and two fingers move the zoomed photo.
            let (pan, pinch) = if resp.hovered() { crate::native::trackpad(ui) } else { (egui::Vec2::ZERO, 1.0) };
            if let Some((cx, cy)) = &mut self.zoom {
                *cx -= (pan.x * ppp) as f64 / (full[0] * self.zk);
                *cy -= (pan.y * ppp) as f64 / (full[1] * self.zk);
            }
            let wheel: f32 = if resp.hovered() {
                ui.input(|i| {
                    i.events.iter().map(|e| match e {
                        egui::Event::MouseWheel { unit, delta, modifiers, .. } if !modifiers.command => match unit {
                            egui::MouseWheelUnit::Point if crate::native::MAC => 0.0,
                            egui::MouseWheelUnit::Point => delta.y,
                            egui::MouseWheelUnit::Line => delta.y * 100.0,
                            egui::MouseWheelUnit::Page => delta.y * 800.0,
                        },
                        _ => 0.0,
                    }).sum()
                })
            } else {
                0.0
            };
            if (wheel != 0.0 || pinch != 1.0) && !on_handle {
                if let Some(pos) = resp.hover_pos() {
                    let next = (cur_k * (wheel as f64 * 0.0015).exp() * pinch as f64).clamp(fit_k, 32.0);
                    if next <= fit_k * 1.001 {
                        self.zoom = None;
                    } else {
                        self.zoom = Some(zoom_to(pos, next));
                        self.zk = next;
                    }
                }
            }
        }
        let zk = self.zk;
        if let Some((cx, cy)) = &mut self.zoom {
            if resp.dragged() && !on_handle {
                let d = resp.drag_delta();
                *cx -= (d.x * ppp) as f64 / (full[0] * zk);
                *cy -= (d.y * ppp) as f64 / (full[1] * zk);
            }
            let (hx, hy) = (
                rect.width() as f64 * ppp as f64 / 2.0 / (full[0] * zk),
                rect.height() as f64 * ppp as f64 / 2.0 / (full[1] * zk),
            );
            *cx = if hx >= 0.5 { 0.5 } else { cx.clamp(hx, 1.0 - hx) };
            *cy = if hy >= 0.5 { 0.5 } else { cy.clamp(hy, 1.0 - hy) };
            ctx.set_cursor_icon(if resp.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        } else if resp.hovered() && !on_handle && crop_view.is_none() {
            ctx.set_cursor_icon(egui::CursorIcon::ZoomIn);
        }
        if picking && resp.hovered() && !resp.dragged() {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        // What to draw: the photo fitted, or the part of it at 100% under the stage.
        let (want, rw, rh) = match self.zoom {
            None => (Place::Fit, fw, fh),
            Some((cx, cy)) => {
                let (sw, sh) = ((rect.width() * ppp) as u32, (rect.height() * ppp) as u32);
                let tx = (cx * full[0] * zk - sw as f64 / 2.0).max(0.0) as u32;
                let ty = (cy * full[1] * zk - sh as f64 / 2.0).max(0.0) as u32;
                (Place::Part { k: zk, tx, ty }, sw, sh)
            }
        };
        let view = self.mask_view();
        let key = (rw, rh, want, self.before, view.clone(), self.clip, crop_view);
        if self.dirty || self.sent.as_ref() != Some(&key) {
            self.dirty = false;
            self.sent = Some(key);
            self.gen += 1;
            let s = if self.before {
                let mut b = Settings::defaults(o.as_shot, &Settings::start_profile());
                b.crop = o.s.crop;
                b
            } else if let Some(h) = &self.cp.hover {
                copy::apply_to(&o.s, h, Some(o.as_shot))
            } else {
                o.s.clone()
            };
            // Wheels hidden with their eye: for the view only.
            let mut s = s;
            if !self.before {
                for k in &self.grade_hidden {
                    s.set(&format!("{k}Sat"), 0.0);
                    s.set(&format!("{k}Lum"), 0.0);
                }
            }
            let (gen, id) = (self.gen, o.id.clone());
            if let Some(e) = &self.engine {
                e.send(Job::Draw {
                    gen,
                    id,
                    s: Box::new(s),
                    w: rw,
                    h: rh,
                    place: want,
                    view: view.filter(|_| !self.before),
                    clip: self.clip,
                    frame: crop_view,
                });
            }
        }
        let Some(s) = &self.shown else {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Developing…",
                FontId::proportional(14.0),
                MUTED,
            );
            return;
        };
        let size = egui::vec2(s.size[0] as f32 / ppp, s.size[1] as f32 / ppp);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        match (s.place, self.zoom) {
            (Place::Fit, None) => {
                // Cropping: placed where the crop frame is worked out from.
                let at = if crop_view.is_some() { frame_rect } else { egui::Rect::from_center_size(area.center(), size) };
                painter.image(s.tex.id(), at, uv, egui::Color32::WHITE);
            }
            (Place::Fit, Some((cx, cy))) => {
                // The fitted picture stretched until the zoomed part arrives.
                let whole = egui::vec2((full[0] * zk) as f32 / ppp, (full[1] * zk) as f32 / ppp);
                let at = egui::pos2(
                    rect.center().x - cx as f32 * whole.x,
                    rect.center().y - cy as f32 * whole.y,
                );
                painter.image(
                    s.tex.id(),
                    egui::Rect::from_min_size(at, whole),
                    uv,
                    egui::Color32::WHITE,
                );
            }
            (Place::Part { k, tx, ty }, Some((cx, cy))) => {
                // Drawn at another zoom: scaled until the new part arrives.
                let r = (zk / k) as f32;
                let at = egui::pos2(
                    rect.center().x + (tx as f32 * r - (cx * full[0] * zk) as f32) / ppp,
                    rect.center().y + (ty as f32 * r - (cy * full[1] * zk) as f32) / ppp,
                );
                painter.image(
                    s.tex.id(),
                    egui::Rect::from_min_size(at, size * r),
                    uv,
                    egui::Color32::WHITE,
                );
            }
            (Place::Part { .. }, None) => {
                // Zoomed out: shown again once the fitted one comes.
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "Developing…",
                    FontId::proportional(14.0),
                    MUTED,
                );
            }
        }
        // 3.x .stage-top: a soft dark fade, and what's shown at what size (.pill-mini).
        {
            let mut mesh = egui::Mesh::default();
            let (top, bot) = (rect.top(), rect.top() + 48.0);
            let dark = egui::Color32::from_black_alpha(90);
            mesh.colored_vertex(egui::pos2(rect.left(), top), dark);
            mesh.colored_vertex(egui::pos2(rect.right(), top), dark);
            mesh.colored_vertex(egui::pos2(rect.left(), bot), egui::Color32::TRANSPARENT);
            mesh.colored_vertex(egui::pos2(rect.right(), bot), egui::Color32::TRANSPARENT);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(1, 3, 2);
            painter.add(mesh);
            let kind = if s.before {
                "Before".to_string()
            } else if o.raw_file {
                "RAW".to_string()
            } else {
                Path::new(&o.id).extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default()
            };
            let g = painter.layout_no_wrap(format!("{kind} · {pct}%"), FontId::monospace(11.0), TEXT2);
            let r = egui::Rect::from_min_size(rect.min + egui::vec2(16.0, 12.0), g.size() + egui::vec2(12.0, 4.0));
            painter.rect_filled(r, CornerRadius::same(4), egui::Color32::from_black_alpha(115));
            painter.galley(r.min + egui::vec2(6.0, 2.0), g, TEXT2);
            if self.clip {
                let ink = egui::Color32::from_rgb(0xf0, 0xa3, 0xab);
                let g = painter.layout_no_wrap("Clipping shown (J)".into(), FontId::monospace(11.0), ink);
                let r = egui::Rect::from_min_size(egui::pos2(r.right() + 12.0, r.top()), g.size() + egui::vec2(12.0, 4.0));
                painter.rect_filled(r, CornerRadius::same(4), egui::Color32::from_black_alpha(115));
                painter.galley(r.min + egui::vec2(6.0, 2.0), g, ink);
            }
        }
        if let Some(pr) = &o.problem {
            let g = painter.layout(pr.clone(), FontId::proportional(13.0), TEXT2, 520.0);
            let r = egui::Rect::from_center_size(
                egui::pos2(rect.center().x, rect.bottom() - 40.0),
                g.size() + egui::vec2(24.0, 16.0),
            );
            painter.rect(
                r,
                CornerRadius::same(R),
                egui::Color32::from_rgba_unmultiplied(40, 40, 40, 235),
                Stroke::new(1.0, LINE2),
                egui::StrokeKind::Inside,
            );
            painter.galley(r.min + egui::vec2(12.0, 8.0), g, TEXT2);
        }
        if self.picking || self.mk.sampling {
            // 3.x .dev-pick-tip.
            let tip = if self.picking { "Click something white or grey to set the white balance (Esc to cancel)" } else { "Click a colour in the photo to change it with Point Color (Esc to cancel)" };
            let g = painter.layout_no_wrap(tip.into(), FontId::proportional(12.0), TEXT);
            let r = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 12.0 + g.size().y / 2.0 + 6.0), g.size() + egui::vec2(20.0, 12.0));
            painter.rect(r, CornerRadius::same(R), egui::Color32::from_rgba_unmultiplied(28, 28, 28, 230), Stroke::new(1.0, LINE2), egui::StrokeKind::Inside);
            painter.galley(r.min + egui::vec2(10.0, 6.0), g, TEXT);
        }
        if let Some(v) = &crop_view {
            self.crop_paint(ui, area, frame_rect.center(), &geo, v, frame_rect.width() as f64 / full[0], &self.crop_overlay_cfg);
        }
        if self.rt.on && !s.before {
            self.rt_overlay(ui, rect, &to_screen, &from_screen);
        }
    }

    /// Auto white balance, Auto tone or the selector's pick, worked out on the engine's thread.
    pub(super) fn auto(&mut self, what: engine::Auto) {
        let Some(o) = &self.open else { return };
        if o.problem.is_some() || self.shown.is_none() {
            return;
        }
        if let Some(e) = &self.engine {
            e.send(Job::Auto { id: o.id.clone(), s: Box::new(o.s.clone()), what });
        }
    }

    fn slider_row(
        &mut self,
        ui: &mut Ui,
        key: &str,
        label: &str,
        step: f64,
        decimals: usize,
        enabled: bool,
    ) {
        let Some(def) = panels::slider_def(key) else {
            return;
        };
        let Some(o) = &self.open else { return };
        let v = o.s.g(key);
        let d = match key {
            "temp" => o.as_shot.temp,
            "tint" => o.as_shot.tint,
            _ => def.def.unwrap_or(0.0),
        };
        if let Some(Change { value, done }) = panels::slider(
            ui,
            key,
            label,
            v,
            def.min,
            def.max,
            d,
            step,
            decimals,
            key == "temp",
            enabled,
        ) {
            let k = key.to_string();
            let wb = key == "temp" || key == "tint";
            let geo = self.geometry();
            self.change(
                move |s| {
                    s.set(&k, value);
                    if wb {
                        s.wb = "Custom".into();
                    }
                    if let Some(g) = &geo {
                        Develop::keep_constrained(s, g, &k);
                    }
                },
                done,
            );
        }
    }

    fn lens_top(&mut self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let (mut ca, mut lp) = (o.s.remove_ca, o.s.lens_profile);
        crate::widgets::check(ui, &mut ca, "Remove chromatic aberration");
        crate::widgets::check(ui, &mut lp, "Enable profile corrections");
        if ca != o.s.remove_ca || lp != o.s.lens_profile {
            let geo = self.geometry();
            self.change(
                move |s| {
                    s.remove_ca = ca;
                    s.lens_profile = lp;
                    if let Some(g) = &geo {
                        Develop::keep_constrained(s, g, "lensProfile");
                    }
                },
                true,
            );
        }
    }

    /// The photo open now.
    pub fn current_id(&self) -> Option<String> {
        self.list.get(self.cur).map(|p| p.id.clone())
    }

    fn filmstrip(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        let cur = self.cur;
        let mut clicked = None;
        let mut menu_on = None;
        let mut cells = Vec::new();
        let picked = self.cp.picked.clone();
        let vis = self.visible();
        let n = vis.len();
        let cur_slot = vis.iter().position(|&i| i == cur).unwrap_or(0);
        ui.painter().hline(ui.max_rect().x_range(), ui.max_rect().top(), Stroke::new(1.0, LINE));
        widgets::wheel_sideways(ui, ui.max_rect());
        let mut area = egui::ScrollArea::horizontal().auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        if std::mem::take(&mut self.scroll_strip) {
            // 3.x FilmstripRow: keeps the photo in view, moving the strip only
            // when it's at an edge or off it (a click inside never moves it).
            let w = ui.available_width();
            let x = cur_slot as f32 * CELL;
            let off = self.strip_off;
            if x < off + CELL || x > off + w - 2.0 * CELL {
                area = area.horizontal_scroll_offset((x - w / 2.0 + CELL / 2.0).max(0.0));
            }
        }
        let strip_off = &mut self.strip_off;
        area.show_viewport(ui, |ui, vp| {
            *strip_off = vp.left();
            ui.set_min_size(egui::vec2(n as f32 * CELL, STRIP));
            let first = ((vp.left() / CELL).floor() as isize - 4).max(0) as usize;
            let last = (((vp.right() / CELL).ceil() as usize) + 4).min(n);
            let origin = ui.min_rect().min;
            for (slot, &k) in vis.iter().enumerate().take(last).skip(first) {
                let p = &self.list[k];
                let r = egui::Rect::from_min_size(
                    origin + egui::vec2(slot as f32 * CELL + 4.0, 8.0),
                    egui::vec2(88.0, 88.0),
                );
                // In Retouch a photo can be dragged onto the picture or the Layers panel (Place).
                let sense = if self.rt.on { Sense::click_and_drag() } else { Sense::click() };
                let resp = ui.interact(r, ui.scope_id().with(("dev-cell", k)), sense);
                if self.rt.on {
                    resp.dnd_set_drag_payload(place::StripDrag(k));
                }
                let is_picked = picked.contains(&p.id) && k != cur;
                let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                painter.rect_filled(r, CornerRadius::same(R2), if is_picked { STAGE } else { WELL });
                if let Some(t) = sh.images.thumb(&ctx, p) {
                    let a = t.size[0] as f32 / t.size[1] as f32;
                    let inner = egui::Rect::from_center_size(r.center(), egui::vec2(84.0, 84.0));
                    let sc = (inner.width() / a).min(inner.height());
                    t.paint(&painter, egui::Rect::from_center_size(inner.center(), egui::vec2(sc * a, sc)));
                }
                // .thumb-stars: the stars over a dark fade at the bottom.
                let n = p.rating.unwrap_or(0);
                if n > 0 {
                    let mut mesh = egui::Mesh::default();
                    let top = r.bottom() - 22.0;
                    let dark = egui::Color32::from_black_alpha(191);
                    mesh.colored_vertex(egui::pos2(r.left(), top), egui::Color32::TRANSPARENT);
                    mesh.colored_vertex(egui::pos2(r.right(), top), egui::Color32::TRANSPARENT);
                    mesh.colored_vertex(egui::pos2(r.left(), r.bottom()), dark);
                    mesh.colored_vertex(egui::pos2(r.right(), r.bottom()), dark);
                    mesh.add_triangle(0, 1, 2);
                    mesh.add_triangle(1, 3, 2);
                    painter.add(mesh);
                    painter.text(egui::pos2(r.center().x, r.bottom() - 3.0), Align2::CENTER_BOTTOM, "★".repeat(n as usize), FontId::proportional(10.0), STAR);
                }
                if crate::exported::is_exported(&p.id) {
                    crate::exported::paint_check(ui, r);
                }
                let border = if k == cur {
                    ACCENT
                } else if is_picked {
                    egui::Color32::from_white_alpha(115)
                } else if resp.hovered() {
                    LINE2
                } else {
                    widgets::NONE
                };
                ui.painter().rect_stroke(
                    r,
                    CornerRadius::same(R2),
                    Stroke::new(2.0, border),
                    egui::StrokeKind::Inside,
                );
                let resp = resp.on_hover_text(format!(
                    "{}{}",
                    match p.copy {
                        Some(c) => format!("{}, virtual copy {c}", p.name),
                        None => p.name.clone(),
                    },
                    if crate::exported::is_exported(&p.id) { " (exported)" } else { "" }
                ));
                if resp.clicked() {
                    clicked = Some((k, ui.input(|i| i.modifiers)));
                }
                if resp.secondary_clicked() {
                    menu_on = Some(k);
                }
                cells.push(resp);
            }
        });
        // A right-click outside the picked photos makes that photo the current one first.
        if let Some(k) = menu_on.filter(|&k| k != cur && !picked.contains(&self.list[k].id)) {
            self.cp.picked.clear();
            self.go(sh, &ctx, k as isize);
        }
        let keys = sh.cfg.keys.clone();
        for r in &cells {
            widgets::context_menu(r, |ui| self.photo_menu(ui, &keys, false));
        }
        if let Some((k, m)) = clicked {
            if self.strip_click(k, m) {
                self.go(sh, &ctx, k as isize);
            }
        }
        // The photo being dragged follows the pointer.
        if let (Some(d), Some(at)) = (egui::DragAndDrop::payload::<place::StripDrag>(&ctx), ctx.pointer_latest_pos()) {
            if let Some(p) = self.list.get(d.0) {
                let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("strip-ghost")));
                let r = egui::Rect::from_center_size(at + egui::vec2(0.0, -8.0), egui::vec2(72.0, 72.0));
                if let Some(t) = sh.images.thumb(&ctx, p) {
                    let a = t.size[0] as f32 / t.size[1] as f32;
                    let sc = (r.width() / a).min(r.height());
                    let tr = egui::Rect::from_center_size(r.center(), egui::vec2(sc * a, sc));
                    painter.rect_filled(tr.expand(2.0), CornerRadius::same(R2), BG2);
                    t.paint(&painter, tr);
                    painter.rect_stroke(tr.expand(2.0), CornerRadius::same(R2), Stroke::new(1.5, ACCENT), egui::StrokeKind::Outside);
                }
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        }
    }
}

impl Develop {
    fn start_denoise(&mut self, ctx: &egui::Context) {
        let Some(o) = &self.open else { return };
        if !self.mk.ai.ready("denoise") {
            let size = self
                .mk
                .status()
                .and_then(|s| s.sizes.get("denoise").copied())
                .unwrap_or(0);
            self.mk.download = Some(masking::Download::new("denoise", size));
            self.mk.refresh_status();
            return;
        }
        let id = o.id.clone();
        self.dn_run = Some((0, 0, Instant::now()));
        self.engine(ctx).send(Job::Denoise { id });
    }

    /// AI Denoise (Detail; 3.x ai.jsx AiDenoise): run it once, then an On box and
    /// the Amount blend it in.
    fn denoise_ui(&mut self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let (raw, denoised, amount) = (o.raw_file, o.denoised, o.s.g("aiDenoise"));
        let busy = self.dn_run;
        if denoised && busy.is_none() {
            // Title line with the On box at its right (.dev-group-title.dev-line).
            let t = rpanel::group_title(ui, "AI Denoise");
            let mut on = amount > 0.0;
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(t).layout(egui::Layout::right_to_left(egui::Align::Center)));
            if widgets::check(&mut child, &mut on, "On").changed() {
                self.change(|s| s.set("aiDenoise", if on { 50.0 } else { 0.0 }), true);
            }
            if on {
                self.slider_row(ui, "aiDenoise", "Amount", 1.0, 0, true);
            }
            return;
        }
        rpanel::group_title(ui, "AI Denoise");
        if !raw {
            ui.label(widgets::faint("AI Denoise works on camera RAW files."));
            return;
        }
        if let Some((done, total, _)) = busy {
            // .ai-progress (18 px, the share filled, the percent in it) and a ghost Cancel.
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let bw = (ui.available_width() - 70.0).max(40.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(bw, 18.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(4), widgets::PANEL2);
                let f = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                ui.painter().rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(r.width() * f, r.height())), CornerRadius::same(4), egui::Color32::from_white_alpha(56));
                let text = if total > 1 { format!("{:.0}%", f * 100.0) } else { "Starting…".to_string() };
                ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::monospace(11.0), TEXT);
                masking::ai_ring(ui, r, true);
                if widgets::btn(ui, None, "Cancel", widgets::Kind::Ghost, true).clicked() {
                    if let Some(e) = &self.engine {
                        e.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
            ui.add_space(6.0);
            return;
        }
        let r = widgets::btn_full(ui, Some("ai"), "Denoise…", widgets::Kind::Normal, true)
            .on_hover_text("Removes noise with AI on this computer, keeping detail. Quick with a graphics card, slow without one; the result is kept for this photo.");
        masking::ai_ring(ui, r.rect, false);
        if r.clicked() {
            let ctx = ui.ctx().clone();
            self.start_denoise(&ctx);
        }
        if amount > 0.0 {
            ui.label(widgets::faint(format!("This photo was denoised before, but the result was cleared to free up space. Run Denoise again to bring it back (your Amount stays at {amount:.0}).")));
        }
    }
}


/// A developed thumbnail (3.x THUMB_EDGE 320 px, JPEG 0.85) from a drawn picture (RGBA, top row first).
fn thumb_jpeg(rgba: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let k = (320.0 / w.max(h) as f64).min(1.0);
    let (nw, nh) = (((w as f64 * k).round() as usize).max(8), ((h as f64 * k).round() as usize).max(8));
    let mut rgb = Vec::with_capacity(nw * nh * 3);
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let mut c = [0u32; 3];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = (yy * w + xx) * 4;
                    for k in 0..3 {
                        c[k] += rgba[i + k] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            rgb.extend(c.iter().map(|v| (v / n) as u8));
        }
    }
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 85).encode(&rgb, nw as u16, nh as u16, jpeg_encoder::ColorType::Rgb).ok()?;
    Some(out)
}

/// 3.x cull/filter.js inFilter.
fn in_filter(f: &str, r: i32) -> bool {
    match f {
        "rated" => r > 0,
        "unrated" => r <= 0,
        _ => match f.strip_prefix("stars:") {
            Some(n) => {
                let up = n.ends_with('+');
                let k: i32 = n.trim_end_matches('+').parse().unwrap_or(0);
                if up { r >= k } else { r == k }
            }
            None => true,
        },
    }
}

const STAR_FILTERS: [(&str, &str); 11] = [
    ("all", "All photos"),
    ("rated", "Rated"),
    ("unrated", "Unrated"),
    ("stars:2+", "★★ and up"),
    ("stars:3+", "★★★ and up"),
    ("stars:4+", "★★★★ and up"),
    ("stars:1", "Only ★"),
    ("stars:2", "Only ★★"),
    ("stars:3", "Only ★★★"),
    ("stars:4", "Only ★★★★"),
    ("stars:5", "Only ★★★★★"),
];

/// The settings each section owns (3.x SECTION_KEYS), for its reset and its "changed" mark.
fn section_keys(id: &str) -> Vec<String> {
    let mut v: Vec<String> = SECTIONS
        .iter()
        .filter(|s| s.id == id)
        .flat_map(|s| {
            s.groups
                .iter()
                .flat_map(|g| g.sliders.iter().map(|x| x.key.to_string()))
        })
        .collect();
    match id {
        "basic" => v.extend(["temp", "tint", "lookAmount"].map(String::from)),
        "color" => {
            for k in ["hue", "sat", "lum", "gray"] {
                v.extend((0..8).map(|i| format!("{k}{i}")));
            }
        }
        "effects" => v.extend(["vignetteStyle", "glowStyle"].map(String::from)),
        "detail" => v.push("aiDenoise".into()),
        _ => {}
    }
    v
}

enum LookPick {
    Set(String),
    Add,
    Folder,
}

/// Basic > Look: None, the built-in looks by group, your .cube looks, and adding one.
fn look_picker(ui: &mut Ui, look: &str) -> Option<LookPick> {
    use flightroom_engine::looks;
    let mut pick = None;
    let missing = !look.is_empty() && looks::look_table(look).is_none();
    let shown = if missing { format!("{} (missing)", looks::look_name(look)) } else { looks::look_name(look) };
    rpanel::dd("dev-look", shown).show_ui(ui, |ui| {
        if ui.selectable_label(look.is_empty(), "None").clicked() {
            pick = Some(LookPick::Set(String::new()));
        }
        for group in ["Color", "B&W"] {
            ui.separator();
            ui.label(egui::RichText::new(group).size(11.0).color(MUTED));
            for (id, name, _, _) in looks::BUILTIN_LOOKS.iter().filter(|b| b.2 == group) {
                if ui.selectable_label(look == *id, *name).clicked() {
                    pick = Some(LookPick::Set(id.to_string()));
                }
            }
        }
        let mine = looks::user_looks();
        if !mine.is_empty() {
            ui.separator();
            ui.label(egui::RichText::new("Your looks").size(11.0).color(MUTED));
            for (id, name) in mine {
                if ui.selectable_label(look == id, name).clicked() {
                    pick = Some(LookPick::Set(id));
                }
            }
        }
        ui.separator();
        if ui.selectable_label(false, "Add a .cube file…").clicked() {
            pick = Some(LookPick::Add);
        }
        if ui.selectable_label(false, "Open looks folder").clicked() {
            pick = Some(LookPick::Folder);
        }
    });
    pick
}

fn section_edited(s: &Settings, id: &str, as_shot: TempTint) -> bool {
    let d = Settings::defaults(as_shot, &s.profile);
    let numbers = section_keys(id)
        .iter()
        .filter(|k| *k != "temp" && *k != "tint")
        .any(|k| (s.g(k) - d.g(k)).abs() > 1e-9);
    numbers
        || match id {
            "basic" => s.profile != Settings::start_profile() || s.bw || s.tone_map != "none" || s.wb != "As Shot" || !s.look.is_empty(),
            "curve" => s.curves.iter().any(|c| *c != LINEAR_CURVE.to_vec()),
            "lens" => s.remove_ca || s.lens_profile,
            _ => false,
        }
}

fn reset_section(s: &mut Settings, id: &str, as_shot: TempTint) {
    let d = Settings::defaults(as_shot, &Settings::start_profile());
    for k in section_keys(id) {
        s.set(&k, d.g(&k));
    }
    match id {
        "basic" => {
            s.profile = Settings::start_profile();
            s.bw = false;
            s.tone_map = "none".into();
            s.wb = "As Shot".into();
            s.look.clear();
        }
        "curve" => s.curves = d.curves.clone(),
        "lens" => {
            s.remove_ca = false;
            s.lens_profile = false;
        }
        _ => {}
    }
}

/// "JWL_7345.NEF" from a photo id, for notifications.
fn photo_name(id: &str) -> String {
    std::path::Path::new(flightroom_core::library::photo_file(id)).file_name().map_or(String::new(), |n| n.to_string_lossy().to_string())
}
