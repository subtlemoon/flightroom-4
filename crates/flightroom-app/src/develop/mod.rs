//! Develop (3.x src/components/develop.jsx): the photo drawn by 4.0's engine
//! (the same pipeline as 3.x, pixel for pixel), Lightroom's panels on the
//! right, and the edits saved to the sidecar as 3.x writes them.

pub mod copy;
mod copyui;
mod engine;
mod grade;
mod masking;
mod psdlayers;
pub mod psdsave;
mod retouch;
mod rtmenu;
pub use masking::ai_ring;
pub use engine::{export_batch, ExportItem, ExportMsg, ExportOpts};
pub mod panels;

use crate::app::Shared;
use crate::images::Kind;
use crate::theme::{self, *};
use crate::widgets;
use egui::{Align2, CornerRadius, FontId, Key, Sense, Stroke, TextureHandle, Ui};
use engine::{Done, Engine, Job, Place};
use flightroom_core::library::{self, Photo};
use flightroom_engine::color::TempTint;
use flightroom_engine::params::{Settings, COLORS, LINEAR_CURVE};
use panels::{Change, SECTIONS};
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

const PANEL: f32 = 340.0;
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
    ("none", "None"),
    ("sigmoid", "Sigmoid"),
    ("agx", "AgX"),
    ("filmic", "Filmic"),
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
    frame: [f64; 2],
    camera: String,
    denoised: bool,
    raw_file: bool,
    sensor: [f64; 2],
    orientation: u32,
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
    error: Option<String>,
    shown: Option<Shown>,
    gen: u64,
    sent: Option<(
        u32,
        u32,
        Place,
        bool,
        Option<flightroom_engine::render::MaskView>,
    )>,
    dirty: bool,
    /// The point of the frame at the stage's centre while zoomed (fractions of the frame).
    zoom: Option<(f64, f64)>,
    before: bool,
    sections: HashSet<&'static str>,
    mixer: usize,
    curve_ch: usize,
    curve_drag: Option<usize>,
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
    scroll_strip: bool,
    mk: masking::Masking,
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
            error: None,
            shown: None,
            gen: 0,
            sent: None,
            dirty: false,
            zoom: None,
            before: false,
            sections: ["basic", "mood"].into(),
            mixer: 0,
            curve_ch: 0,
            curve_drag: None,
            undo: Vec::new(),
            redo: Vec::new(),
            drag_start: None,
            save_at: None,
            doc_at: None,
            doc_saving: false,
            docs: Default::default(),
            export: None,
            hist: Box::new([[0; 256]; 3]),
            scroll_strip: true,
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
        let sidecar = library::read_sidecar(Path::new(&p.sidecar)).ok().flatten();
        self.loading = Some(p.id.clone());
        self.engine(ctx).send(Job::Open {
            id: p.id.clone(),
            path: file.into(),
            sidecar,
        });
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
                        frame: o.frame,
                        camera: o.camera,
                        denoised: o.denoised,
                        raw_file: o.raw_file,
                        sensor: o.sensor,
                        orientation: o.orientation,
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
                        self.histogram(&rgba);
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
                Done::Failed { id, err } => {
                    if self.loading.as_deref() == Some(id.as_str()) {
                        self.loading = None;
                    }
                    self.error = Some(err);
                    sh.say("Develop couldn't draw this photo".into());
                }
            }
        }
    }

    fn histogram(&mut self, rgba: &[u8]) {
        let mut h = [[0u32; 256]; 3];
        for p in rgba.chunks_exact(4).step_by(2) {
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
        egui::Panel::top("dev-bar")
            .exact_size(64.0)
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 16,
                        top: 0,
                        bottom: 0,
                    })
                    .stroke(Stroke::new(1.0, LINE)),
            )
            .show(ui, |ui| self.bar(ui));
        if let Some(t) = self.rt.toast.take() {
            sh.say(t);
        }
        if self.rt.on {
            egui::Panel::top("rt-menus")
                .exact_size(28.0)
                .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(12, 2)).stroke(Stroke::new(1.0, LINE)))
                .show(ui, |ui| self.rt_menus(ui));
            egui::Panel::top("rt-opts")
                .exact_size(44.0)
                .frame(egui::Frame::new().fill(BG2).inner_margin(egui::Margin::symmetric(16, 0)).stroke(Stroke::new(1.0, LINE)))
                .show(ui, |ui| self.rt_options(ui));
            egui::Panel::left("rt-tools")
                .exact_size(52.0)
                .frame(egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)))
                .show(ui, |ui| egui::ScrollArea::vertical().show(ui, |ui| self.rt_tools(ui)));
        } else if self.mk.on {
            egui::Panel::left("dev-masks")
                .exact_size(260.0)
                .frame(egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)))
                .show(ui, |ui| self.mask_panel(ui));
        }
        egui::Panel::right("dev-panel")
            .exact_size(PANEL)
            .frame(egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)))
            .show(ui, |ui| {
                if self.rt.on {
                    self.rt_panel(ui);
                } else if self.mk.on {
                    self.histogram_ui(ui);
                    self.mask_adjust(ui);
                } else {
                    self.panel(ui);
                }
            });
        egui::Panel::bottom("dev-strip")
            .exact_size(STRIP)
            .frame(egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)))
            .show(ui, |ui| self.filmstrip(ui, sh));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(STAGE))
            .show(ui, |ui| self.stage(ui));
        if self.rt.on {
            self.rt_dialogs(&ctx);
        }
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
                // Space: held, the hand; tapped, zoom.
                if let egui::Event::Key { key: Key::Space, pressed, repeat: false, .. } = e {
                    if pressed {
                        self.rt.space = Some(false);
                    } else if self.rt.space.take() == Some(false) {
                        self.zoom = if self.zoom.is_some() { None } else { Some((0.5, 0.5)) };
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
                    self.mk.on = false;
                }
                continue;
            }
            if self.rt.on && !(modifiers.command && matches!(key, Key::Z | Key::Y)) {
                self.rt_key(key, modifiers);
                continue;
            }
            match key {
                Key::Z if modifiers.command && !modifiers.shift => self.step_undo(true),
                Key::Z if modifiers.command && modifiers.shift => self.step_undo(false),
                Key::Y if modifiers.command => self.step_undo(false),
                Key::A if modifiers.command => self.pick_all(),
                Key::M if !modifiers.command && !modifiers.shift => {
                    self.mk.on = !self.mk.on;
                    self.rt.on = false;
                }
                Key::O if !modifiers.command => self.mk.overlay = !self.mk.overlay,
                Key::Escape if self.mk.on => self.mk.on = false,
                Key::Backslash => {
                    self.before = !self.before;
                    self.dirty = true;
                }
                Key::ArrowRight if !modifiers.command => self.go(sh, &ctx, self.cur as isize + 1),
                Key::ArrowLeft if !modifiers.command => self.go(sh, &ctx, self.cur as isize - 1),
                Key::Space => {
                    self.zoom = if self.zoom.is_some() {
                        None
                    } else {
                        Some((0.5, 0.5))
                    }
                }
                Key::Num0 | Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5
                    if !modifiers.command =>
                {
                    let n = match key {
                        Key::Num1 => 1,
                        Key::Num2 => 2,
                        Key::Num3 => 3,
                        Key::Num4 => 4,
                        Key::Num5 => 5,
                        _ => 0,
                    };
                    if let Some(p) = self.list.get_mut(self.cur) {
                        p.rating = Some(n);
                        let p = p.clone();
                        sh.rate(p, n);
                        sh.say(if n > 0 {
                            format!("{} saved", "★".repeat(n as usize))
                        } else {
                            "Stars cleared".into()
                        });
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

    fn bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let p = self.list.get(self.cur).cloned();
            ui.vertical(|ui| {
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(p.as_ref().map(|p| p.label()).unwrap_or_default())
                        .font(theme::semibold(15.0))
                        .color(TEXT),
                );
                let sub = match &self.open {
                    Some(o) => format!(
                        "{} of {} · {}",
                        self.cur + 1,
                        self.list.len(),
                        o.camera.trim()
                    ),
                    None => format!("{} of {}", self.cur + 1, self.list.len()),
                };
                ui.label(widgets::faint(sub));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(self.open.is_some(), egui::Button::new("Export…")).on_hover_text("Export JPEG (Ctrl+Shift+E)").clicked() {
                    self.open_export();
                }
                ui.add_space(8.0);
                let can_redo = !self.redo.is_empty();
                let can_undo = !self.undo.is_empty();
                if ui
                    .add_enabled(can_redo, egui::Button::new("Redo"))
                    .on_hover_text("Ctrl+Shift+Z")
                    .clicked()
                {
                    self.step_undo(false);
                }
                if ui
                    .add_enabled(can_undo, egui::Button::new("Undo"))
                    .on_hover_text("Ctrl+Z")
                    .clicked()
                {
                    self.step_undo(true);
                }
                ui.add_space(8.0);
                let mut z = if self.zoom.is_some() { 1 } else { 0 };
                if widgets::segmented(ui, &mut z, &[(0, "Fit"), (1, "100%")]) {
                    self.zoom = if z == 1 { Some((0.5, 0.5)) } else { None };
                }
                if ui
                    .selectable_label(self.rt.on, "Retouch")
                    .on_hover_text("Retouch: Photoshop's tools and layers (Ctrl+E)")
                    .clicked()
                {
                    self.rt.on = !self.rt.on;
                    self.mk.on = false;
                }
                if ui
                    .selectable_label(self.mk.on, "Masks")
                    .on_hover_text("Masks (M)")
                    .clicked()
                {
                    self.mk.on = !self.mk.on;
                    self.rt.on = false;
                }
                ui.add_space(4.0);
                if widgets::icon_toggle(ui, "compare", "Before and after (\\)", self.before)
                    .clicked()
                {
                    self.before = !self.before;
                    self.dirty = true;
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
            return;
        }
        let Some(o) = &self.open else {
            if self.loading.is_some() {
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "Opening the RAW file…",
                    FontId::proportional(14.0),
                    MUTED,
                );
            }
            return;
        };
        let area = rect.shrink(16.0);
        let (vw, vh) = (
            (area.width() * ppp).round().max(1.0) as u32,
            (area.height() * ppp).round().max(1.0) as u32,
        );
        let full = [o.frame[0].round().max(1.0), o.frame[1].round().max(1.0)];
        // Where the developed frame sits on the stage, and the upright photo (0-1) in it.
        let frame_rect = match self.zoom {
            None => {
                let k = (vw as f64 / full[0]).min(vh as f64 / full[1]).min(1.0);
                egui::Rect::from_center_size(
                    area.center(),
                    egui::vec2((full[0] * k) as f32 / ppp, (full[1] * k) as f32 / ppp),
                )
            }
            Some((cx, cy)) => {
                let whole = egui::vec2(full[0] as f32 / ppp, full[1] as f32 / ppp);
                egui::Rect::from_min_size(
                    egui::pos2(
                        rect.center().x - cx as f32 * whole.x,
                        rect.center().y - cy as f32 * whole.y,
                    ),
                    whole,
                )
            }
        };
        let geo =
            flightroom_engine::render::Geometry::new(o.sensor[0], o.sensor[1], o.orientation, None);
        let f2o = geo.frame_to_oriented(&geo.frame(o.s.crop.as_ref()));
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
        let ready = self.open.as_ref().is_some_and(|o| o.problem.is_none()) && self.shown.is_some();
        let on_handle = if self.rt.on {
            ready && self.rt_stage(ui, &resp, ow, oh, &to_screen, &from_screen)
        } else {
            ready && self.handles(ui, &resp, ow / oh, &to_screen, &from_screen)
        };
        let Some(o) = &self.open else { return };
        // Zoom in where clicked; drag to move around.
        if resp.clicked() && !on_handle {
            match self.zoom {
                Some(_) => self.zoom = None,
                None => {
                    if let (Some(pos), Some(s)) = (resp.interact_pointer_pos(), &self.shown) {
                        let fr = fit_rect(area, s.full_aspect(full));
                        let fx = ((pos.x - fr.left()) / fr.width()).clamp(0.0, 1.0) as f64;
                        let fy = ((pos.y - fr.top()) / fr.height()).clamp(0.0, 1.0) as f64;
                        let (dx, dy) = (
                            ((pos.x - rect.center().x) * ppp) as f64,
                            ((pos.y - rect.center().y) * ppp) as f64,
                        );
                        self.zoom = Some((fx - dx / full[0], fy - dy / full[1]));
                    }
                }
            }
        }
        if let Some((cx, cy)) = &mut self.zoom {
            if resp.dragged() && !on_handle {
                let d = resp.drag_delta();
                *cx -= (d.x * ppp) as f64 / full[0];
                *cy -= (d.y * ppp) as f64 / full[1];
            }
            let (hx, hy) = (
                rect.width() as f64 * ppp as f64 / 2.0 / full[0],
                rect.height() as f64 * ppp as f64 / 2.0 / full[1],
            );
            *cx = if hx >= 0.5 {
                0.5
            } else {
                cx.clamp(hx, 1.0 - hx)
            };
            *cy = if hy >= 0.5 {
                0.5
            } else {
                cy.clamp(hy, 1.0 - hy)
            };
            ctx.set_cursor_icon(if resp.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        } else if resp.hovered() && !on_handle {
            ctx.set_cursor_icon(egui::CursorIcon::ZoomIn);
        }
        // What to draw: the photo fitted, or the part of it at 100% under the stage.
        let (want, rw, rh) = match self.zoom {
            None => (Place::Fit, vw, vh),
            Some((cx, cy)) => {
                let (sw, sh) = ((rect.width() * ppp) as u32, (rect.height() * ppp) as u32);
                let tx = (cx * full[0] - sw as f64 / 2.0).max(0.0) as u32;
                let ty = (cy * full[1] - sh as f64 / 2.0).max(0.0) as u32;
                (Place::Part { k: 1.0, tx, ty }, sw, sh)
            }
        };
        let view = self.mask_view();
        let key = (rw, rh, want, self.before, view.clone());
        if self.dirty || self.sent.as_ref() != Some(&key) {
            self.dirty = false;
            self.sent = Some(key);
            self.gen += 1;
            let s = if self.before {
                let mut b = Settings::defaults(o.as_shot, "adobe");
                b.crop = o.s.crop;
                b
            } else if let Some(h) = &self.cp.hover {
                copy::apply_to(&o.s, h, Some(o.as_shot))
            } else {
                o.s.clone()
            };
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
                painter.image(
                    s.tex.id(),
                    egui::Rect::from_center_size(area.center(), size),
                    uv,
                    egui::Color32::WHITE,
                );
            }
            (Place::Fit, Some((cx, cy))) => {
                // The fitted picture stretched until the full-size part arrives.
                let whole = egui::vec2(full[0] as f32 / ppp, full[1] as f32 / ppp);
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
                let scale = 1.0 / k as f32 / ppp;
                let at = egui::pos2(
                    rect.center().x + (tx as f32 - cx as f32 * full[0] as f32) * scale,
                    rect.center().y + (ty as f32 - cy as f32 * full[1] as f32) * scale,
                );
                painter.image(
                    s.tex.id(),
                    egui::Rect::from_min_size(at, size),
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
        if s.before {
            let r = egui::Rect::from_min_size(
                rect.min + egui::vec2(16.0, 16.0),
                egui::vec2(64.0, 26.0),
            );
            painter.rect_filled(
                r,
                CornerRadius::same(R),
                egui::Color32::from_black_alpha(150),
            );
            painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                "Before",
                FontId::proportional(13.0),
                TEXT,
            );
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
        if self.rt.on && !s.before {
            self.rt_overlay(ui, rect, &to_screen, &from_screen);
        }
    }

    fn panel(&mut self, ui: &mut Ui) {
        self.histogram_ui(ui);
        let Some(o) = self.open.as_ref() else {
            return;
        };
        let enabled = o.problem.is_none();
        let as_shot = o.as_shot;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let open = self.sections.contains("mood");
                if panels::header(ui, "AI grade", open, false).0 {
                    if open {
                        self.sections.remove("mood");
                    } else {
                        self.sections.insert("mood");
                    }
                }
                if open {
                    egui::Frame::new()
                        .inner_margin(egui::Margin { left: 16, right: 16, top: 10, bottom: 12 })
                        .show(ui, |ui| ui.add_enabled_ui(enabled, |ui| self.grade_ui(ui)));
                }
                let open = self.sections.contains("presets");
                if panels::header(ui, "Presets", open, false).0 {
                    if open {
                        self.sections.remove("presets");
                    } else {
                        self.sections.insert("presets");
                    }
                }
                if open {
                    egui::Frame::new()
                        .inner_margin(egui::Margin { left: 16, right: 16, top: 8, bottom: 12 })
                        .show(ui, |ui| ui.add_enabled_ui(enabled, |ui| self.presets_ui(ui)));
                } else {
                    self.presets_closed();
                }
                for sec in SECTIONS {
                    let edited = self
                        .open
                        .as_ref()
                        .is_some_and(|o| section_edited(&o.s, sec.id, o.as_shot));
                    let open = self.sections.contains(sec.id);
                    let (toggle, reset) = panels::header(ui, sec.title, open, edited && enabled);
                    if toggle {
                        if open {
                            self.sections.remove(sec.id);
                        } else {
                            self.sections.insert(sec.id);
                        }
                    }
                    if reset {
                        self.change(|s| reset_section(s, sec.id, as_shot), true);
                    }
                    if !open {
                        continue;
                    }
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 16,
                            right: 16,
                            top: 8,
                            bottom: 12,
                        })
                        .show(ui, |ui| {
                            ui.add_enabled_ui(enabled, |ui| {
                                match sec.id {
                                    "basic" => self.basic_top(ui),
                                    "curve" => self.curve_editor(ui),
                                    "color" => self.mixer(ui),
                                    "lens" => self.lens_top(ui),
                                    "effects" => self.effects_top(ui),
                                    "detail" => self.denoise_ui(ui),
                                    _ => {}
                                }
                                for g in sec.groups {
                                    let tm = self
                                        .open
                                        .as_ref()
                                        .map(|o| o.s.tone_map.clone())
                                        .unwrap_or_default();
                                    if g.tm.is_some_and(|t| t != tm) {
                                        continue;
                                    }
                                    ui.add_space(6.0);
                                    ui.label(egui::RichText::new(g.title).size(12.0).color(MUTED));
                                    for sl in g.sliders {
                                        self.slider_row(
                                            ui,
                                            sl.key,
                                            sl.label,
                                            sl.step,
                                            sl.decimals,
                                            enabled,
                                        );
                                    }
                                }
                            });
                        });
                }
                ui.add_space(16.0);
                if !self.graphics.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        ui.label(widgets::faint(format!("Drawn on {}", self.graphics)));
                    });
                }
            });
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
            self.change(
                move |s| {
                    s.set(&k, value);
                    if wb {
                        s.wb = "Custom".into();
                    }
                },
                done,
            );
        }
    }

    fn basic_top(&mut self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let (mut profile, mut bw, mut wb, mut tm) = (
            o.s.profile.clone(),
            o.s.bw,
            o.s.wb.clone(),
            o.s.tone_map.clone(),
        );
        let as_shot = o.as_shot;
        let look = o.s.look.clone();
        let mut look_pick = None;
        egui::Grid::new("dev-basic")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label(widgets::dim("Treatment"));
                ui.horizontal(|ui| {
                    widgets::segmented(ui, &mut bw, &[(false, "Color"), (true, "Black & White")]);
                });
                ui.end_row();
                ui.label(widgets::dim("Profile"));
                egui::ComboBox::from_id_salt("dev-profile")
                    .width(180.0)
                    .selected_text(
                        PROFILES
                            .iter()
                            .find(|(k, _)| *k == profile)
                            .map_or("Adobe Color", |p| p.1),
                    )
                    .show_ui(ui, |ui| {
                        for (k, l) in PROFILES {
                            ui.selectable_value(&mut profile, k.to_string(), l);
                        }
                    });
                ui.end_row();
                ui.label(widgets::dim("Look"));
                look_pick = look_picker(ui, &look);
                ui.end_row();
                ui.label(widgets::dim("WB"));
                egui::ComboBox::from_id_salt("dev-wb")
                    .width(180.0)
                    .selected_text(wb.clone())
                    .show_ui(ui, |ui| {
                        for (k, _, _) in WB_PRESETS.iter().filter(|(k, _, _)| *k != "Auto") {
                            ui.selectable_value(&mut wb, k.to_string(), *k);
                        }
                    });
                ui.end_row();
                ui.label(widgets::dim("Tone mapper"));
                egui::ComboBox::from_id_salt("dev-tm")
                    .width(180.0)
                    .selected_text(
                        TONE_MAPPERS
                            .iter()
                            .find(|(k, _)| *k == tm)
                            .map_or("None", |p| p.1),
                    )
                    .show_ui(ui, |ui| {
                        for (k, l) in TONE_MAPPERS {
                            ui.selectable_value(&mut tm, k.to_string(), l);
                        }
                    });
                ui.end_row();
            });
        let o = self.open.as_ref().unwrap();
        if profile != o.s.profile || bw != o.s.bw || tm != o.s.tone_map {
            self.change(
                |s| {
                    if s.profile != profile && profile == "agx" && s.tone_map == "none" {
                        s.tone_map = "agx".into();
                    } else {
                        s.tone_map = tm;
                    }
                    s.profile = profile;
                    s.bw = bw;
                },
                true,
            );
        }
        match look_pick {
            Some(LookPick::Set(id)) => self.change(|s| s.look = id, true),
            Some(LookPick::Add) => {
                #[cfg(windows)]
                let picked = rfd::FileDialog::new().set_title("Add a look (.cube file)").add_filter("Look (.cube)", &["cube", "CUBE"]).pick_file();
                #[cfg(not(windows))]
                let picked = std::env::var_os("FR4_PICK_FILE").map(std::path::PathBuf::from);
                if let Some(p) = picked {
                    match flightroom_engine::looks::import(&p) {
                        Ok(id) => self.change(|s| s.look = id, true),
                        Err(e) => self.error = Some(format!("Couldn't add that look: {e}")),
                    }
                }
            }
            Some(LookPick::Folder) => {
                if let Some(d) = flightroom_engine::looks::dir() {
                    let opener = if cfg!(windows) { "explorer" } else { "xdg-open" };
                    let _ = std::process::Command::new(opener).arg(d).spawn();
                }
            }
            None => {}
        }
        if !self.open.as_ref().unwrap().s.look.is_empty() {
            self.slider_row(ui, "lookAmount", "Look amount", 1.0, 0, true);
        }
        if wb != self.open.as_ref().unwrap().s.wb {
            self.change(
                |s| {
                    match WB_PRESETS.iter().find(|(k, _, _)| *k == wb) {
                        Some(("As Shot", _, _)) => {
                            s.set("temp", as_shot.temp);
                            s.set("tint", as_shot.tint);
                        }
                        Some((_, t, n)) if *t > 0.0 => {
                            s.set("temp", *t);
                            s.set("tint", *n);
                        }
                        _ => {}
                    }
                    s.wb = wb;
                },
                true,
            );
        }
        ui.add_space(6.0);
        ui.label(egui::RichText::new("White balance").size(12.0).color(MUTED));
        self.slider_row(ui, "temp", "Temp", 50.0, 0, true);
        self.slider_row(ui, "tint", "Tint", 1.0, 0, true);
    }

    fn lens_top(&mut self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let (mut ca, mut lp) = (o.s.remove_ca, o.s.lens_profile);
        ui.checkbox(&mut ca, "Remove chromatic aberration");
        ui.checkbox(&mut lp, "Use the lens's own corrections");
        if ca != o.s.remove_ca || lp != o.s.lens_profile {
            self.change(
                |s| {
                    s.remove_ca = ca;
                    s.lens_profile = lp;
                },
                true,
            );
        }
    }

    fn effects_top(&mut self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let (mut vs, mut gs) = (o.s.or("vignetteStyle", 1.0), o.s.or("glowStyle", 2.0));
        egui::Grid::new("dev-fx")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label(widgets::dim("Vignette style"));
                egui::ComboBox::from_id_salt("dev-vs")
                    .width(170.0)
                    .selected_text(
                        VIGNETTE_STYLES
                            .iter()
                            .find(|(k, _)| *k == vs)
                            .map_or("", |p| p.1),
                    )
                    .show_ui(ui, |ui| {
                        for (k, l) in VIGNETTE_STYLES {
                            ui.selectable_value(&mut vs, k, l);
                        }
                    });
                ui.end_row();
                ui.label(widgets::dim("Glow style"));
                egui::ComboBox::from_id_salt("dev-gs")
                    .width(170.0)
                    .selected_text(
                        GLOW_STYLES
                            .iter()
                            .find(|(k, _)| *k == gs)
                            .map_or("", |p| p.1),
                    )
                    .show_ui(ui, |ui| {
                        for (k, l) in GLOW_STYLES {
                            ui.selectable_value(&mut gs, k, l);
                        }
                    });
                ui.end_row();
            });
        if vs != o.s.or("vignetteStyle", 1.0) || gs != o.s.or("glowStyle", 2.0) {
            self.change(
                |s| {
                    s.set("vignetteStyle", vs);
                    s.set("glowStyle", gs);
                },
                true,
            );
        }
    }

    fn mixer(&mut self, ui: &mut Ui) {
        let bw = self.open.as_ref().is_some_and(|o| o.s.bw);
        if bw {
            self.mixer = 3;
            ui.label(
                egui::RichText::new("Black & white mix")
                    .size(12.0)
                    .color(MUTED),
            );
        } else {
            if self.mixer == 3 {
                self.mixer = 0;
            }
            widgets::segmented(
                ui,
                &mut self.mixer,
                &[(0, "Hue"), (1, "Saturation"), (2, "Luminance")],
            );
        }
        ui.add_space(4.0);
        let kind = ["hue", "sat", "lum", "gray"][self.mixer];
        for (i, c) in COLORS.iter().enumerate() {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 36.0), Sense::hover());
                ui.painter().circle_filled(
                    egui::pos2(r.center().x, r.top() + 9.0),
                    4.0,
                    MIX_COLORS[i],
                );
                ui.vertical(|ui| self.slider_row(ui, &format!("{kind}{i}"), c, 1.0, 0, true));
            });
        }
    }

    /// The point curve: click to add a point, drag it, drag it off the graph (or double-click) to take it away.
    fn curve_editor(&mut self, ui: &mut Ui) {
        widgets::segmented(
            ui,
            &mut self.curve_ch,
            &[(0, "RGB"), (1, "Red"), (2, "Green"), (3, "Blue")],
        );
        ui.add_space(8.0);
        let Some(o) = &self.open else { return };
        let pts = o.s.curves[self.curve_ch].clone();
        let side = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(side, side), Sense::click_and_drag());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(R), WELL);
        for i in 1..4 {
            let t = i as f32 / 4.0;
            p.vline(
                rect.left() + t * rect.width(),
                rect.y_range(),
                Stroke::new(1.0, LINE),
            );
            p.hline(
                rect.x_range(),
                rect.top() + t * rect.height(),
                Stroke::new(1.0, LINE),
            );
        }
        let to = |x: f64, y: f64| {
            egui::pos2(
                rect.left() + (x / 255.0) as f32 * rect.width(),
                rect.bottom() - (y / 255.0) as f32 * rect.height(),
            )
        };
        let from = |q: egui::Pos2| {
            (
                ((q.x - rect.left()) / rect.width() * 255.0).clamp(0.0, 255.0) as f64,
                ((rect.bottom() - q.y) / rect.height() * 255.0).clamp(0.0, 255.0) as f64,
            )
        };
        let color = [TEXT, egui::Color32::from_rgb(0xe5, 0x60, 0x6e), OK, INFO][self.curve_ch];
        let spline = flightroom_engine::luts::point_curve(
            &pts.iter()
                .map(|[x, y]| [x / 255.0, y / 255.0])
                .collect::<Vec<_>>(),
        );
        let line: Vec<egui::Pos2> = (0..=64)
            .map(|i| {
                let x = i as f64 / 64.0;
                to(x * 255.0, spline.eval(x).clamp(0.0, 1.0) * 255.0)
            })
            .collect();
        p.add(egui::Shape::line(line, Stroke::new(1.5, color)));
        for [x, y] in &pts {
            p.circle(to(*x, *y), 4.5, BG2, Stroke::new(1.5, color));
        }
        let near = |q: egui::Pos2| pts.iter().position(|[x, y]| to(*x, *y).distance(q) < 10.0);
        let mut new_pts: Option<(Vec<[f64; 2]>, bool)> = None;
        if resp.double_clicked() {
            if let Some(i) = resp.interact_pointer_pos().and_then(near) {
                if i != 0 && i != pts.len() - 1 {
                    let mut v = pts.clone();
                    v.remove(i);
                    new_pts = Some((v, true));
                }
            }
        } else if resp.drag_started() {
            if let Some(q) = resp.interact_pointer_pos() {
                self.curve_drag = near(q).or_else(|| {
                    let (x, _) = from(q);
                    let y = spline.eval(x / 255.0).clamp(0.0, 1.0) * 255.0;
                    let mut v = pts.clone();
                    v.push([x.round(), y.round()]);
                    v.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
                    let at = v.iter().position(|p| p[0] == x.round());
                    new_pts = Some((v, false));
                    at
                });
            }
        } else if resp.dragged() {
            if let (Some(i), Some(q)) = (self.curve_drag, resp.interact_pointer_pos()) {
                let (mut x, y) = from(q);
                let mut v = pts.clone();
                if i < v.len() {
                    // Kept between its neighbours; the end points keep their x.
                    let lo = if i == 0 { 0.0 } else { v[i - 1][0] + 1.0 };
                    let hi = if i + 1 == v.len() {
                        255.0
                    } else {
                        v[i + 1][0] - 1.0
                    };
                    if i == 0 || i + 1 == v.len() {
                        x = v[i][0];
                    }
                    v[i] = [x.clamp(lo, hi).round(), y.round()];
                    new_pts = Some((v, false));
                }
            }
        }
        if resp.drag_stopped() {
            self.curve_drag = None;
            new_pts = Some((new_pts.map(|n| n.0).unwrap_or(pts.clone()), true));
        }
        if let Some((v, done)) = new_pts {
            let ch = self.curve_ch;
            self.change(
                move |s| s.curves[ch] = flightroom_engine::params::clean_curve(&v),
                done,
            );
        }
        ui.add_space(4.0);
        if pts != LINEAR_CURVE.to_vec() && ui.small_button("Straighten this curve").clicked() {
            let ch = self.curve_ch;
            self.change(move |s| s.curves[ch] = LINEAR_CURVE.to_vec(), true);
        }
    }

    fn histogram_ui(&self, ui: &mut Ui) {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 120.0), Sense::hover());
        let r = rect.shrink2(egui::vec2(16.0, 12.0));
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(R), WELL);
        let max = self
            .hist
            .iter()
            .flat_map(|c| c[2..254].iter())
            .copied()
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let cols = [
            egui::Color32::from_rgba_unmultiplied(230, 80, 80, 110),
            egui::Color32::from_rgba_unmultiplied(80, 200, 110, 110),
            egui::Color32::from_rgba_unmultiplied(90, 130, 235, 110),
        ];
        for (c, col) in self.hist.iter().zip(cols) {
            let mut mesh = egui::Mesh::default();
            for i in 0..256 {
                let x = r.left() + i as f32 / 255.0 * r.width();
                let h = ((c[i] as f32 / max).min(1.0)).sqrt() * (r.height() - 4.0);
                mesh.colored_vertex(egui::pos2(x, r.bottom()), col);
                mesh.colored_vertex(egui::pos2(x, r.bottom() - h), col);
                if i > 0 {
                    let k = (i as u32) * 2;
                    mesh.add_triangle(k - 2, k - 1, k);
                    mesh.add_triangle(k - 1, k + 1, k);
                }
            }
            p.add(mesh);
        }
        ui.painter()
            .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, LINE));
    }

    fn filmstrip(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        let n = self.list.len();
        let cur = self.cur;
        let mut clicked = None;
        let mut menu_on = None;
        let mut cells = Vec::new();
        let picked = self.cp.picked.clone();
        let mut area = egui::ScrollArea::horizontal().auto_shrink([false, false]);
        if std::mem::take(&mut self.scroll_strip) {
            let w = ui.available_width();
            area =
                area.horizontal_scroll_offset((cur as f32 * CELL - w / 2.0 + CELL / 2.0).max(0.0));
        }
        area.show_viewport(ui, |ui, vp| {
            ui.set_min_size(egui::vec2(n as f32 * CELL, STRIP));
            let first = ((vp.left() / CELL).floor() as isize - 4).max(0) as usize;
            let last = (((vp.right() / CELL).ceil() as usize) + 4).min(n);
            let origin = ui.min_rect().min;
            for k in first..last {
                let p = &self.list[k];
                let r = egui::Rect::from_min_size(
                    origin + egui::vec2(k as f32 * CELL + 4.0, 8.0),
                    egui::vec2(88.0, 88.0),
                );
                let resp = ui.interact(r, ui.scope_id().with(("dev-cell", k)), Sense::click());
                let painter = ui.painter();
                painter.rect_filled(r, CornerRadius::same(R), WELL);
                if let Some(t) = sh.images.get(&ctx, &p.id, Kind::Thumb) {
                    let a = t.size[0] as f32 / t.size[1] as f32;
                    let inner = r.shrink(2.0);
                    let sc = (inner.width() / a).min(inner.height());
                    t.paint(
                        &painter.with_clip_rect(inner.intersect(painter.clip_rect())),
                        egui::Rect::from_center_size(inner.center(), egui::vec2(sc * a, sc)),
                    );
                }
                if p.developed {
                    theme::icon("develop", 12.0, TEXT2).paint_at(
                        ui,
                        egui::Rect::from_min_size(
                            r.right_top() + egui::vec2(-18.0, 4.0),
                            egui::vec2(12.0, 12.0),
                        ),
                    );
                }
                let border = if k == cur {
                    ACCENT
                } else if picked.contains(&p.id) {
                    TEXT2
                } else if resp.hovered() {
                    LINE2
                } else {
                    widgets::NONE
                };
                ui.painter().rect_stroke(
                    r,
                    CornerRadius::same(R),
                    Stroke::new(2.0, border),
                    egui::StrokeKind::Inside,
                );
                if resp.clicked() {
                    clicked = Some((k, ui.input(|i| i.modifiers)));
                }
                if resp.secondary_clicked() {
                    menu_on = Some(k);
                }
                cells.push(resp);
            }
        });
        for r in &cells {
            r.context_menu(|ui| self.strip_menu(ui));
        }
        // A right-click outside the picked photos makes that photo the current one first.
        if let Some(k) = menu_on.filter(|&k| k != cur && !picked.contains(&self.list[k].id)) {
            self.cp.picked.clear();
            self.go(sh, &ctx, k as isize);
        }
        if let Some((k, m)) = clicked {
            if self.strip_click(k, m) {
                self.go(sh, &ctx, k as isize);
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

    /// AI Denoise (Detail): run it once, then choose how much of it shows.
    fn denoise_ui(&mut self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let (raw, denoised, amount) = (o.raw_file, o.denoised, o.s.g("aiDenoise"));
        ui.label(egui::RichText::new("AI Denoise").size(12.0).color(MUTED));
        if !raw {
            ui.label(widgets::faint("AI Denoise works on camera RAW files."));
            return;
        }
        if let Some((done, total, at)) = self.dn_run {
            let r = ui.allocate_space(egui::vec2(ui.available_width(), 8.0)).1;
            ui.painter().rect_filled(r, CornerRadius::same(4), WELL);
            let f = if total > 0 {
                done as f32 / total as f32
            } else {
                0.0
            };
            ui.painter().rect_filled(
                egui::Rect::from_min_size(r.min, egui::vec2(r.width() * f, r.height())),
                CornerRadius::same(4),
                ACCENT,
            );
            masking::ai_ring(ui, r.expand(3.0), true);
            ui.horizontal(|ui| {
                let left = if done > 0 {
                    let per = at.elapsed().as_secs_f64() / done as f64;
                    format!(", about {:.0} s left", per * (total - done) as f64)
                } else {
                    String::new()
                };
                ui.label(widgets::faint(format!("{:.0}%{left}", f * 100.0)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Cancel").clicked() {
                        if let Some(e) = &self.engine {
                            e.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                });
            });
            return;
        }
        if denoised {
            self.slider_row(ui, "aiDenoise", "Amount", 1.0, 0, true);
            return;
        }
        if amount > 0.0 {
            ui.label(widgets::faint(format!("This photo was denoised before, but the result was cleared to free up space. Run Denoise again to bring it back (your Amount stays at {amount:.0}).")));
        } else {
            ui.label(widgets::faint("Removes noise with AI on this computer. It takes a while (minutes without a graphics card), then a slider sets how much shows."));
        }
        ui.add_space(4.0);
        let r = ui.button("Denoise");
        masking::ai_ring(ui, r.rect.expand(2.0), false);
        if r.clicked() {
            let ctx = ui.ctx().clone();
            self.start_denoise(&ctx);
        }
    }
}

impl Shown {
    fn full_aspect(&self, full: [f64; 2]) -> f32 {
        (full[0] / full[1]) as f32
    }
}

fn fit_rect(area: egui::Rect, aspect: f32) -> egui::Rect {
    let s = (area.width() / aspect).min(area.height());
    egui::Rect::from_center_size(area.center(), egui::vec2(s * aspect, s))
}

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
    egui::ComboBox::from_id_salt("dev-look").width(180.0).selected_text(shown).show_ui(ui, |ui| {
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
            "basic" => s.profile != "adobe" || s.bw || s.tone_map != "none" || s.wb != "As Shot" || !s.look.is_empty(),
            "curve" => s.curves.iter().any(|c| *c != LINEAR_CURVE.to_vec()),
            "lens" => s.remove_ca || s.lens_profile,
            _ => false,
        }
}

fn reset_section(s: &mut Settings, id: &str, as_shot: TempTint) {
    let d = Settings::defaults(as_shot, "adobe");
    for k in section_keys(id) {
        s.set(&k, d.g(&k));
    }
    match id {
        "basic" => {
            s.profile = "adobe".into();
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
