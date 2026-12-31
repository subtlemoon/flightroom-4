//! The Astro tab, under Retouch: astrophotography. Siril (siril.org), its own
//! program, stacks and processes (engine.rs, setup.rs); Flightroom's nebula
//! colors and nebula brush go on top, live. Edits are kept in Flightroom's data
//! folder; the photo's file is never changed.

mod engine;
mod guide;
mod panel;
pub mod setup;
mod stacking;

use crate::app::Shared;
use crate::theme::*;
use crate::widgets::{self, Kind as B};
use egui::{Align2, FontId, Sense, Stroke as Line, Ui};
use engine::{Engine, Event, Export, Kind, View};
use flightroom_astro::nebula::{Look, Stroke, Tool, TINTS};
use flightroom_astro::steps::{Steps, Target};
use flightroom_core::photolib;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Everything done to a photo here.
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
struct Edit {
    steps: Steps,
    look: Arc<Look>,
}

impl Edit {
    /// How a photo opens: a dark one stretched so it can be seen.
    fn new(linear: bool) -> Edit {
        Edit { steps: Steps { stretch: if linear { "auto" } else { "none" }.into(), ..Steps::default() }, ..Edit::default() }
    }

    fn auto(&self, linear: bool) -> Edit {
        let stretch = if linear { "auto" } else { "none" };
        Edit { steps: Steps { stretch: stretch.into(), ..self.steps.auto() }, look: Arc::new(self.look.auto()) }
    }
}

struct Open {
    path: PathBuf,
    linear: bool,
    size: [usize; 2],
    edit: Edit,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// Before the drag going on.
    from: Option<Edit>,
}

impl Open {
    /// Its size once the edges are trimmed.
    fn shown(&self) -> [usize; 2] {
        let t = (self.edit.steps.trim / 100.0).clamp(0.0, 0.4);
        self.size.map(|v| v - 2 * (v as f64 * t).round() as usize)
    }
}

struct Brush {
    tool: Option<Tool>,
    /// Of the picture's long side.
    size: f32,
    strength: f32,
    painting: bool,
}

pub struct Astro {
    eng: Option<Engine>,
    open: Option<Open>,
    opening: Option<PathBuf>,
    error: Option<String>,
    /// Siril isn't here yet: what waits for it.
    waiting: Option<PathBuf>,
    installing: bool,
    /// Open with Auto on (a stack that was just made).
    auto_next: bool,
    before: bool,
    /// Zoomed: the middle (0..1) and device pixels per picture pixel; None = fits.
    zoom: Option<([f64; 2], f64)>,
    brush: Brush,
    whole: Option<(egui::TextureHandle, [f32; 4])>,
    part: Option<(egui::TextureHandle, [f32; 4])>,
    sent: Option<View>,
    stack: Option<stacking::Stack>,
    targets: Option<Vec<Target>>,
    find: String,
    export: ExportBox,
    credits: bool,
    /// The guide beside the photo, and the step it's at.
    guide: Option<usize>,
    curve: usize,
    curve_held: Option<usize>,
}

#[derive(Default)]
struct ExportBox {
    open: bool,
    /// Where the last one went, for "Edit in Develop".
    then_develop: bool,
}

const PANEL: f32 = 316.0;

/// Files the Astro tab opens and stacks.
pub fn is_photo(p: &Path) -> bool {
    let e = photolib::ext_of(&p.to_string_lossy());
    flightroom_astro::fits::is_fits(&e) || photolib::RAW_EXTS.contains(&e.as_str()) || photolib::JPEG_EXTS.contains(&e.as_str()) || (flightroom_core::formats::IMAGE_EXTS.contains(&e.as_str()) && !flightroom_core::psd::is_psd(&e))
}

/// Where a photo's edits here are kept.
fn edit_file(p: &Path) -> PathBuf {
    use sha2::Digest;
    let h = hex::encode(sha2::Sha256::digest(p.to_string_lossy().as_bytes()));
    crate::config::data_dir().join("astro").join(format!("{}.json", &h[..24]))
}

impl Astro {
    pub fn new() -> Astro {
        Astro {
            eng: None,
            open: None,
            opening: None,
            error: None,
            waiting: None,
            installing: false,
            auto_next: false,
            before: false,
            zoom: None,
            brush: Brush { tool: None, size: 0.04, strength: 0.5, painting: false },
            whole: None,
            part: None,
            sent: None,
            stack: None,
            targets: None,
            find: String::new(),
            export: ExportBox::default(),
            credits: false,
            guide: None,
            curve: 0,
            curve_held: None,
        }
    }

    fn eng(&mut self, ctx: &egui::Context) -> &Engine {
        self.eng.get_or_insert_with(|| Engine::new(ctx))
    }

    /// Opens a photo, or the stacking window with several.
    pub fn take(&mut self, ctx: &egui::Context, sh: &mut Shared, files: Vec<PathBuf>) {
        let files: Vec<PathBuf> = files.into_iter().filter(|p| is_photo(p)).collect();
        match files.len() {
            0 => sh.say("Astro can't open that kind of file".into()),
            1 => self.open(ctx, files.into_iter().next().unwrap()),
            _ => {
                let mut s = self.stack.take().unwrap_or_default();
                s.add_lights(files);
                self.stack = Some(s);
            }
        }
    }

    fn open(&mut self, ctx: &egui::Context, p: PathBuf) {
        self.save();
        self.open = None;
        self.error = None;
        self.zoom = None;
        self.before = false;
        self.brush.tool = None;
        self.brush.painting = false;
        (self.whole, self.part, self.sent) = (None, None, None);
        if setup::installed().is_none() {
            self.waiting = Some(p);
            return;
        }
        self.opening = Some(p.clone());
        self.eng(ctx).open(p);
    }

    /// A stack going on, or an export: not to be stopped by leaving the tab.
    fn working(&self) -> bool {
        self.eng.as_ref().is_some_and(|e| e.out().busy.as_ref().is_some_and(|b| matches!(b.kind, Kind::Stack | Kind::Export | Kind::Install)))
    }

    /// Lets go of full size and Siril's memory. False: still working, ask again later.
    pub fn release(&mut self) -> bool {
        if self.working() {
            return false;
        }
        if let Some(e) = &self.eng {
            e.rest();
        }
        true
    }

    /// The window is closing.
    pub fn close(&mut self) {
        self.save();
        self.eng = None;
    }

    fn save(&mut self) {
        let Some(o) = &self.open else { return };
        let f = edit_file(&o.path);
        if o.edit == Edit::new(o.linear) {
            if f.exists() {
                let _ = std::fs::remove_file(f);
            }
            return;
        }
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        if let Ok(b) = serde_json::to_vec(&o.edit) {
            let _ = flightroom_core::library::atomic_write(&f, &b);
        }
    }

    /// Changes the edit; `done`: one step to undo ends here.
    fn change(&mut self, done: bool, f: impl FnOnce(&mut Edit)) {
        let Some(o) = &mut self.open else { return };
        let was = o.edit.clone();
        f(&mut o.edit);
        o.from.get_or_insert(was);
        if done {
            let from = o.from.take().unwrap();
            if from != o.edit {
                o.undo.push(from);
                if o.undo.len() > 100 {
                    o.undo.remove(0);
                }
                o.redo.clear();
            }
        }
        self.before = false;
        self.apply();
        if done {
            self.save();
        }
    }

    fn look(&mut self, done: bool, f: impl FnOnce(&mut Look)) {
        self.change(done, |e| f(Arc::make_mut(&mut e.look)));
    }

    /// Tells Siril about the steps (it does only what's different).
    fn apply(&mut self) {
        if let (Some(o), Some(e)) = (&self.open, &self.eng) {
            e.steps(&o.edit.steps);
        }
    }

    fn step(&mut self, back: bool) {
        let Some(o) = &mut self.open else { return };
        let (a, b) = if back { (&mut o.undo, &mut o.redo) } else { (&mut o.redo, &mut o.undo) };
        if let Some(e) = a.pop() {
            b.push(std::mem::replace(&mut o.edit, e));
            o.from = None;
            self.apply();
            self.save();
        }
    }

    /// Takes in what the workers finished.
    pub fn poll(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        let Some(e) = &self.eng else { return };
        let (events, whole, part) = {
            let mut o = e.out();
            (std::mem::take(&mut o.events), o.whole.take(), o.part.take())
        };
        for (f, to, name) in [(whole, &mut self.whole, "astro"), (part, &mut self.part, "astro-part")] {
            if let Some(f) = f {
                let opts = egui::TextureOptions { magnification: egui::TextureFilter::Linear, minification: egui::TextureFilter::Linear, ..Default::default() };
                match to {
                    Some(t) => {
                        t.0.set(f.image, opts);
                        t.1 = f.uv;
                    }
                    None => *to = Some((ctx.load_texture(name, f.image, opts), f.uv)),
                }
            }
        }
        for ev in events {
            match ev {
                Event::Installed => {
                    self.installing = false;
                    self.error = None;
                    sh.ai_done("Siril is ready", "The Astro tab can stack and process your photos now.");
                    if let Some(p) = self.waiting.take() {
                        self.open(ctx, p);
                    }
                }
                Event::InstallFailed(m) => {
                    self.installing = false;
                    if m != flightroom_astro::STOPPED {
                        self.error = Some(m);
                    }
                }
                Event::Opened { path, linear, size } => {
                    self.opening = None;
                    let saved = std::fs::read(edit_file(&path)).ok().and_then(|b| serde_json::from_slice(&b).ok());
                    let auto = std::mem::take(&mut self.auto_next);
                    let edit = match saved {
                        Some(e) => e,
                        None if auto => Edit::new(linear).auto(linear),
                        None => Edit::new(linear),
                    };
                    self.open = Some(Open { path, linear, size, edit, undo: Vec::new(), redo: Vec::new(), from: None });
                    self.apply();
                }
                Event::OpenFailed(m) => {
                    self.opening = None;
                    if m != flightroom_astro::STOPPED {
                        self.error = Some(m);
                    }
                }
                Event::Stacked { path, used, of } => {
                    let left = if used < of { format!(" ({} of {of}: the rest weren't sharp enough or couldn't be lined up)", used) } else { String::new() };
                    sh.say(format!("Stacked {used} photos{left}"));
                    sh.ai_done("Your stack is ready", format!("{used} photos, saved as {}", path.file_name().unwrap_or_default().to_string_lossy()));
                    self.stack = None;
                    self.auto_next = true;
                    self.open(ctx, path);
                }
                Event::StackFailed(m) => {
                    if let Some(s) = &mut self.stack {
                        s.running = false;
                        s.error = (m != flightroom_astro::STOPPED).then_some(m);
                    }
                }
                Event::Exported(p) => {
                    sh.ai_done("Export finished", p.file_name().unwrap_or_default().to_string_lossy());
                    if std::mem::take(&mut self.export.then_develop) {
                        develop(sh, &p);
                    } else {
                        sh.say(format!("Saved {}", p.file_name().unwrap_or_default().to_string_lossy()));
                    }
                }
                Event::ExportFailed(m) => {
                    self.export.then_develop = false;
                    if m != flightroom_astro::STOPPED {
                        sh.say(format!("Couldn't export: {m}"));
                    }
                }
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        // Files dropped from Explorer.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() {
            self.take(&ctx, sh, dropped);
        }
        self.keys(&ctx);
        egui::Panel::top("astro-bar").exact_size(64.0).frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 20, right: 16, top: 0, bottom: 0 })).show(ui, |ui| self.bar(ui, sh));
        let show = sh.cfg.panel;
        if self.open.is_some() && show {
            egui::Panel::right("astro-panel").exact_size(PANEL).frame(egui::Frame::new().fill(BG2)).show(ui, |ui| self.panel(ui, sh));
        }
        if self.guide.is_some() {
            egui::Panel::left("astro-guide").exact_size(guide::WIDTH).resizable(false).frame(egui::Frame::new().fill(BG2)).show(ui, |ui| self.guide_panel(ui, sh));
        }
        let stage = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(if self.open.is_some() { STAGE } else { BG }))
            .show(ui, |ui| {
                if self.open.is_some() {
                    self.stage(ui);
                } else {
                    self.empty(ui, sh);
                }
                ui.max_rect()
            })
            .inner;
        if self.open.is_some() && widgets::panel_handle(ui, widgets::Side::Right, show, stage.right(), stage.y_range(), if show { "Hide adjustments (F8)" } else { "Show adjustments (F8)" }) {
            sh.cfg.panel = !show;
            sh.cfg.save();
        }
        self.stack_window(&ctx, sh);
        self.export_window(&ctx, sh);
        self.credits_window(&ctx);
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.focused().is_some()) || self.stack.is_some() || self.export.open {
            return;
        }
        use egui::Key as K;
        let (undo, redo, before, less, more, esc, export) = ctx.input_mut(|i| {
            let cmd = egui::Modifiers::COMMAND;
            let redo = i.consume_key(cmd | egui::Modifiers::SHIFT, K::Z) || i.consume_key(cmd, K::Y);
            let export = i.consume_key(cmd | egui::Modifiers::SHIFT, K::E);
            (i.consume_key(cmd, K::Z), redo, i.key_pressed(K::Backslash), i.key_pressed(K::OpenBracket), i.key_pressed(K::CloseBracket), i.key_pressed(K::Escape), export)
        });
        if undo {
            self.step(true);
        }
        if redo {
            self.step(false);
        }
        if before && self.open.is_some() {
            self.before = !self.before;
        }
        if less || more {
            self.brush.size = (self.brush.size * if more { 1.15 } else { 1.0 / 1.15 }).clamp(0.004, 0.3);
        }
        if esc {
            self.brush.tool = None;
        }
        if export && self.open.is_some() {
            self.export.open = true;
        }
    }

    fn bar(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        ui.horizontal_centered(|ui| {
            ui.vertical(|ui| {
                ui.add_space(13.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                let p = self.open.as_ref().map(|o| &o.path).or(self.opening.as_ref());
                let title = p.map_or("Astro".into(), |p| p.file_stem().unwrap_or_default().to_string_lossy().to_string());
                let line = match &self.open {
                    Some(o) => format!("{} × {}", o.shown()[0], o.shown()[1]),
                    None => "Stack and process photos of the night sky".into(),
                };
                let font = theme_title();
                let g = widgets::ellipsize(ui, &title, font, TEXT, (ui.available_width() - 480.0).max(120.0));
                ui.label(g);
                ui.label(egui::RichText::new(line).size(12.0).color(MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let has = self.open.is_some();
                let working = self.working();
                if has && ui.add_enabled_ui(!working, |ui| widgets::btn(ui, Some("export"), "Export", B::Primary, true)).inner.on_hover_text(crate::native::t("Export a TIFF or JPEG (Ctrl+Shift+E)")).clicked() {
                    self.export.open = true;
                }
                if widgets::btn(ui, Some("layers"), "Stack photos", if has { B::Normal } else { B::Ghost }, true).on_hover_text("Combine many photos of the same sky into one clean one").clicked() {
                    self.stack.get_or_insert_with(Default::default);
                }
                if widgets::btn(ui, Some("folder"), "Open", if has { B::Normal } else { B::Ghost }, true).on_hover_text("Open one photo or a stack").clicked() {
                    self.pick(&ctx, sh);
                }
                if has {
                    ui.add_space(4.0);
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let more = widgets::icon_btn(ui, "more", "More", false, 32.0, 16.0);
                    let path = self.open.as_ref().map(|o| o.path.clone()).unwrap_or_default();
                    widgets::button_menu(&more, |ui| {
                        use widgets::Item;
                        if Item::new("Edit in Develop").icon("develop").enabled(!working).show(ui) {
                            self.export_to(sh, true, None, true);
                        }
                        if Item::new("Reset all edits").icon("reset").show(ui) {
                            self.change(true, |_| {});
                            let linear = self.open.as_ref().is_some_and(|o| o.linear);
                            self.change(true, |e| *e = Edit::new(linear));
                        }
                        if Item::new(crate::native::SHOW_IN).icon("folder").show(ui) {
                            crate::cull::reveal(&path.to_string_lossy());
                        }
                        widgets::menu_sep(ui);
                        if Item::new("About Siril").show(ui) {
                            self.credits = true;
                        }
                    });
                    if widgets::icon_btn(ui, "compare", if self.before { "Showing before (\\)" } else { "Before / after (\\)" }, self.before, 32.0, 16.0).clicked() {
                        self.before = !self.before;
                    }
                    let (u, r) = self.open.as_ref().map_or((false, false), |o| (!o.undo.is_empty(), !o.redo.is_empty()));
                    if ui.add_enabled_ui(r, |ui| widgets::icon_btn(ui, "redo", "Redo (Ctrl+Y)", false, 32.0, 16.0)).inner.clicked() {
                        self.step(false);
                    }
                    if ui.add_enabled_ui(u, |ui| widgets::icon_btn(ui, "undo", "Undo (Ctrl+Z)", false, 32.0, 16.0)).inner.clicked() {
                        self.step(true);
                    }
                }
                if widgets::icon_btn(ui, "guide", "Guide: editing a night-sky photo step by step", self.guide.is_some(), 32.0, 16.0).clicked() {
                    self.guide = if self.guide.is_some() { None } else { Some(if has { 2 } else { 0 }) };
                }
                self.status(ui);
            });
        });
    }

    /// What Siril is doing, left of the buttons.
    fn status(&mut self, ui: &mut Ui) {
        let Some(e) = &self.eng else { return };
        let Some(b) = e.out().busy.clone() else { return };
        if b.text.is_empty() || matches!(b.kind, Kind::Install | Kind::Open) || (b.kind == Kind::Stack && self.stack.is_some()) {
            return;
        }
        ui.add_space(10.0);
        if matches!(b.kind, Kind::Stack | Kind::Export) && widgets::icon_btn(ui, "x", "Stop", false, 26.0, 14.0).clicked() {
            e.cancel();
        }
        ui.vertical(|ui| {
            ui.set_width(200.0);
            ui.add_space(20.0);
            ui.add(egui::Label::new(widgets::small(&b.text)).truncate());
            ui.add_space(3.0);
            widgets::bar(ui, b.part, 200.0);
        });
    }

    fn pick(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        let f = pick_files("Open a photo or a stack");
        if !f.is_empty() {
            self.take(ctx, sh, f);
        }
    }

    /// Nothing open: get Siril, then open or stack.
    fn empty(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        let r = ui.max_rect();
        let w = 460.0f32.min(r.width() - 48.0);
        let need = setup::installed().is_none();
        let at = egui::Rect::from_center_size(r.center() - egui::vec2(0.0, 24.0), egui::vec2(w, 300.0));
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(egui::Layout::top_down(egui::Align::Center)));
        let ui = &mut inner;
        let busy = self.eng.as_ref().and_then(|e| e.out().busy.clone());
        let para = |ui: &mut Ui, t: &str| {
            ui.add(egui::Label::new(egui::RichText::new(t).size(14.0).color(MUTED)).wrap().halign(egui::Align::Center));
        };
        ui.add_space(24.0);
        ui.add(crate::theme::icon("astro", 40.0, TEXT2));
        ui.add_space(16.0);
        if let Some(p) = &self.opening {
            ui.label(egui::RichText::new(format!("Opening {}…", p.file_name().unwrap_or_default().to_string_lossy())).size(14.0).color(TEXT2));
            ui.add_space(12.0);
            widgets::bar(ui, busy.map_or(0.0, |b| b.part), 220.0);
            return;
        }
        if need {
            ui.label(egui::RichText::new("Astro works with Siril").font(semibold(18.0)).color(TEXT));
            ui.add_space(8.0);
            para(ui, "Siril is a free astrophotography program. It does the stacking and processing here, hidden in the background.");
            ui.add_space(20.0);
            if let Some(b) = busy.filter(|b| b.kind == Kind::Install) {
                ui.label(widgets::small(format!("{}… {}%", b.text, (b.part * 100.0) as u32)));
                ui.add_space(8.0);
                widgets::bar(ui, b.part, 260.0);
                ui.add_space(12.0);
                if widgets::btn(ui, None, "Cancel", B::Ghost, true).clicked() {
                    self.eng(&ctx).cancel();
                }
            } else if widgets::primary(ui, &format!("Download Siril ({} MB)", setup::megabytes())).clicked() {
                self.error = None;
                self.installing = true;
                self.eng(&ctx).install();
            }
        } else {
            ui.label(egui::RichText::new("Bring out the night sky").font(semibold(18.0)).color(TEXT));
            ui.add_space(8.0);
            para(ui, "Stack photos of the same part of the sky to clear away the noise, or open one photo or a finished stack and bring out its nebulae.");
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.add_space((w - 262.0) / 2.0);
                if widgets::btn(ui, Some("layers"), "Stack photos", B::Primary, false).clicked() {
                    self.stack.get_or_insert_with(Default::default);
                }
                if widgets::btn(ui, Some("folder"), "Open a photo", B::Normal, false).clicked() {
                    self.pick(&ctx, sh);
                }
            });
            if self.guide.is_none() {
                ui.add_space(12.0);
                if widgets::btn(ui, Some("guide"), "New to this? Read the guide", B::Ghost, true).clicked() {
                    self.guide = Some(0);
                }
            }
        }
        if let Some(e) = &self.error {
            ui.add_space(16.0);
            ui.add(egui::Label::new(egui::RichText::new(e).size(13.0).color(WARN)).wrap().halign(egui::Align::Center));
        }
        let foot = r.bottom() - 28.0;
        let g = ui.painter().layout_no_wrap("Stacking and processing by Siril".into(), FontId::proportional(12.0), MUTED);
        let fr = egui::Rect::from_center_size(egui::pos2(r.center().x, foot), g.size() + egui::vec2(12.0, 8.0));
        let resp = ui.interact(fr, ui.scope_id().with("astro-credit"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().galley_with_override_text_color(fr.min + egui::vec2(6.0, 4.0), g, if resp.hovered() { TEXT } else { MUTED });
        if resp.clicked() {
            self.credits = true;
        }
    }

    fn stage(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        let ppp = ctx.pixels_per_point();
        let Some(o) = &self.open else { return };
        let full = o.shown().map(|v| v as f64);
        let resp = ui.interact(rect, ui.scope_id().with("astro-stage"), Sense::click_and_drag());
        let p = ui.painter_at(rect);
        let fit = (rect.width() as f64 * ppp as f64 / full[0]).min(rect.height() as f64 * ppp as f64 / full[1]).min(1.0);
        let place = |zoom: &Option<([f64; 2], f64)>| {
            let (c, k) = zoom.unwrap_or(([0.5, 0.5], fit));
            let size = egui::vec2((full[0] * k) as f32 / ppp, (full[1] * k) as f32 / ppp);
            egui::Rect::from_min_size(rect.center() - egui::vec2(c[0] as f32 * size.x, c[1] as f32 * size.y), size)
        };
        let mut frame = place(&self.zoom);
        let painting = self.brush.tool.is_some() && !self.before;
        let hand = !painting || ui.input(|i| i.key_down(egui::Key::Space));
        // The spot under the pointer stays where it is.
        let about = |pos: egui::Pos2, k: f64, frame: egui::Rect| {
            let u = ((pos.x - frame.left()) / frame.width()) as f64;
            let v = ((pos.y - frame.top()) / frame.height()) as f64;
            [u - ((pos.x - rect.center().x) * ppp) as f64 / (full[0] * k), v - ((pos.y - rect.center().y) * ppp) as f64 / (full[1] * k)]
        };
        if hand && resp.clicked() {
            self.zoom = match (self.zoom, resp.interact_pointer_pos()) {
                (None, Some(q)) => Some((about(q, 1.0, frame), 1.0)),
                _ => None,
            };
        }
        let (pan, pinch) = if resp.hovered() { crate::native::trackpad(ui) } else { (egui::Vec2::ZERO, 1.0) };
        let wheel: f32 = if resp.hovered() {
            ui.input(|i| {
                i.events
                    .iter()
                    .map(|e| match e {
                        egui::Event::MouseWheel { unit, delta, modifiers, .. } if !modifiers.command => match unit {
                            egui::MouseWheelUnit::Point if crate::native::MAC => 0.0,
                            egui::MouseWheelUnit::Point => delta.y,
                            egui::MouseWheelUnit::Line => delta.y * 100.0,
                            egui::MouseWheelUnit::Page => delta.y * 800.0,
                        },
                        _ => 0.0,
                    })
                    .sum()
            })
        } else {
            0.0
        };
        if let (true, Some(q)) = (wheel != 0.0 || pinch != 1.0, resp.hover_pos()) {
            let k = (self.zoom.map_or(fit, |z| z.1) * (wheel as f64 * 0.0015).exp() * pinch as f64).clamp(fit, 16.0);
            self.zoom = (k > fit * 1.001).then(|| (about(q, k, frame), k));
        }
        if let Some((c, k)) = &mut self.zoom {
            let mut d = pan;
            if hand && resp.dragged() {
                d += resp.drag_delta();
            }
            for (i, d) in [d.x, d.y].into_iter().enumerate() {
                c[i] -= (d * ppp) as f64 / (full[i] * *k);
                let half = [rect.width(), rect.height()][i] as f64 * ppp as f64 / 2.0 / (full[i] * *k);
                c[i] = if half >= 0.5 { 0.5 } else { c[i].clamp(half, 1.0 - half) };
            }
        }
        frame = place(&self.zoom);
        let to_uv = |q: egui::Pos2| [(q.x - frame.left()) / frame.width(), (q.y - frame.top()) / frame.height()];

        // The brush.
        if painting && !hand {
            let tool = self.brush.tool.unwrap();
            let (r, strength) = (self.brush.size, self.brush.strength);
            let pos = resp.interact_pointer_pos().or(resp.hover_pos());
            if resp.is_pointer_button_down_on() || resp.dragged() {
                if let Some(q) = pos {
                    let u = to_uv(q);
                    let first = !self.brush.painting;
                    self.brush.painting = true;
                    self.look(false, |l| {
                        if first {
                            l.strokes.push(Stroke { tool, pts: vec![u], r, strength });
                        } else if let Some(s) = l.strokes.last_mut() {
                            let last = s.pts.last().copied().unwrap_or(u);
                            if (last[0] - u[0]).hypot(last[1] - u[1]) > r * 0.05 {
                                s.pts.push(u);
                            }
                        }
                    });
                }
            } else if self.brush.painting {
                self.brush.painting = false;
                self.look(true, |_| {});
            }
        } else if self.brush.painting {
            self.brush.painting = false;
            self.look(true, |_| {});
        }
        ctx.set_cursor_icon(match (resp.hovered() || resp.dragged(), painting && !hand, self.zoom.is_some()) {
            (false, ..) => egui::CursorIcon::Default,
            (_, true, _) => egui::CursorIcon::Crosshair,
            (.., true) if resp.dragged() => egui::CursorIcon::Grabbing,
            (.., true) => egui::CursorIcon::Grab,
            _ => egui::CursorIcon::ZoomIn,
        });

        // What to draw, and the picture.
        let edge = (full[0].max(full[1]) * fit).round() as usize;
        let part = self.zoom.map(|_| {
            let a = to_uv(rect.min);
            let b = to_uv(rect.max);
            // A little more than what's seen, so a small move shows no edge.
            let m = [(b[0] - a[0]) * 0.08, (b[1] - a[1]) * 0.08];
            let uv = [(a[0] - m[0]).max(0.0), (a[1] - m[1]).max(0.0), (b[0] + m[0]).min(1.0), (b[1] + m[1]).min(1.0)];
            (uv, ((uv[2] - uv[0]) * frame.width() * ppp).round() as usize)
        });
        // More detail than the small picture has: full size, once the edits settle.
        let k = self.zoom.map_or(fit, |z| z.1);
        let deep = full[0].max(full[1]) * k > flightroom_astro::open::SMALL as f64 * 1.15;
        let view = View { look: self.open.as_ref().unwrap().edit.look.clone(), before: self.before, edge: edge.max(64), part };
        if let Some(e) = &self.eng {
            e.full(deep && self.zoom.is_some() && !self.before);
            if self.sent.as_ref() != Some(&view) {
                e.view(view.clone());
                self.sent = Some(view);
            }
        }
        match &self.whole {
            Some((t, uv)) => {
                let put = |t: &egui::TextureHandle, uv: &[f32; 4]| {
                    let at = egui::Rect::from_min_max(
                        egui::pos2(frame.left() + uv[0] * frame.width(), frame.top() + uv[1] * frame.height()),
                        egui::pos2(frame.left() + uv[2] * frame.width(), frame.top() + uv[3] * frame.height()),
                    );
                    p.image(t.id(), at, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                };
                put(t, uv);
                if let (Some((t, uv)), true) = (&self.part, self.zoom.is_some()) {
                    put(t, uv);
                }
            }
            None => {
                p.text(rect.center(), Align2::CENTER_CENTER, "Processing…", FontId::proportional(14.0), MUTED);
            }
        }
        if self.zoom.is_none() {
            self.part = None;
        }
        // The brush's size, and its soft middle.
        if let (true, Some(q)) = (painting && !hand, resp.hover_pos()) {
            let r = self.brush.size * frame.width().max(frame.height());
            let c = self.brush.tool.and_then(tint).unwrap_or(egui::Color32::WHITE);
            p.circle_stroke(q, r, Line::new(2.5, egui::Color32::from_black_alpha(110)));
            p.circle_stroke(q, r, Line::new(1.2, c));
            p.circle_stroke(q, r * 0.5, Line::new(1.0, c.gamma_multiply(0.4)));
        }
        let mut tags: Vec<String> = Vec::new();
        if self.before {
            tags.push("Before".into());
        }
        if self.zoom.is_some() {
            tags.push(format!("{}%", (k * 100.0).round()));
        }
        if !tags.is_empty() {
            let g = p.layout_no_wrap(tags.join(" · "), FontId::proportional(12.0), TEXT);
            let r = egui::Rect::from_min_size(rect.left_bottom() + egui::vec2(16.0, -40.0), g.size() + egui::vec2(16.0, 8.0));
            p.rect_filled(r, R, egui::Color32::from_black_alpha(150));
            p.galley(r.min + egui::vec2(8.0, 4.0), g, TEXT);
        }
    }

    fn export_window(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        if !self.export.open {
            return;
        }
        let mut go = None;
        let (stay, ()) = widgets::modal(ctx, "astro-export", "Export", 420.0, |ui| {
            widgets::modal_body(ui, |ui| {
                ui.add(egui::Label::new(widgets::dim("Full size, with all of Siril's steps and your nebula colors. Saved beside the photo.")).wrap());
                for (name, what, q) in [("TIFF, 16-bit", "To keep editing: all the color and tone there is", None), ("JPEG", "To share: a small file", Some(95u8))] {
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 56.0), Sense::click());
                    ui.painter().rect(r, R2, if resp.hovered() { widgets::PANEL2 } else { widgets::PANEL }, Line::new(1.0, LINE), egui::StrokeKind::Inside);
                    ui.painter().text(r.left_top() + egui::vec2(14.0, 11.0), Align2::LEFT_TOP, name, FontId::proportional(14.0), TEXT);
                    ui.painter().text(r.left_top() + egui::vec2(14.0, 31.0), Align2::LEFT_TOP, what, FontId::proportional(12.0), MUTED);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        go = Some(q);
                    }
                }
            });
        });
        if let Some(q) = go {
            self.export.open = false;
            self.export_to(sh, q.is_none(), q, false);
        } else if !stay {
            self.export.open = false;
        }
    }

    fn export_to(&mut self, sh: &mut Shared, tiff: bool, jpeg: Option<u8>, then_develop: bool) {
        let Some(o) = &self.open else { return };
        let stem = o.path.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let to = engine::free_name(&o.path.with_file_name(format!("{stem} Astro.{}", if tiff { "tif" } else { "jpg" })));
        self.export.then_develop = then_develop;
        if let Some(e) = &self.eng {
            e.export(Export { to, jpeg, look: o.edit.look.clone() });
        }
        if then_develop {
            sh.say("Making a full-size TIFF for Develop…".into());
        }
    }

    fn credits_window(&mut self, ctx: &egui::Context) {
        if !self.credits {
            return;
        }
        let (stay, ()) = widgets::modal(ctx, "astro-credits", "About Siril", 460.0, |ui| {
            widgets::modal_body(ui, |ui| {
                let p = |ui: &mut Ui, t: String| {
                    ui.add(egui::Label::new(egui::RichText::new(t).size(14.0).color(TEXT2)).wrap());
                };
                p(ui, format!("Stacking and processing in the Astro tab are done by Siril {}, a free, open-source astrophotography program by the Free Astro team. Flightroom runs it as it is, as a separate program, and doesn't change it.", setup::VERSION));
                p(ui, "Siril has its own license, the GNU General Public License, version 3 or later. Its source code is on its website.".into());
                ui.label(widgets::small("If you publish a picture made with it, its makers ask you to cite:"));
                p(ui, setup::CITE.into());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if widgets::button_sm(ui, "siril.org").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(setup::SITE));
                    }
                    if widgets::button_sm(ui, "The paper").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(setup::CITE_LINK));
                    }
                    if widgets::button_sm(ui, "Copy citation").clicked() {
                        ui.ctx().copy_text(format!("{} {}", setup::CITE, setup::CITE_LINK));
                    }
                });
                ui.label(widgets::small("The nebula colors, the nebula brush and the star sliders are Flightroom's own."));
            });
        });
        self.credits = stay;
    }
}

#[cfg(test)]
impl Astro {
    pub fn test_busy(&self) -> bool {
        self.opening.is_some() || self.eng.as_ref().is_some_and(|e| e.busy())
    }
    pub fn test_frames(&mut self, darks: Vec<PathBuf>, flats: Vec<PathBuf>, biases: Vec<PathBuf>) {
        let j = &mut self.stack.as_mut().unwrap().job;
        (j.darks, j.flats, j.biases) = (darks, flats, biases);
    }
    pub fn test_stack(&mut self, ctx: &egui::Context) {
        let mut s = self.stack.take().unwrap();
        s.start(self.eng(ctx));
        self.stack = Some(s);
    }
    pub fn test_open(&self) -> Option<&Path> {
        self.open.as_ref().map(|o| &*o.path)
    }
    pub fn test_tool(&mut self, t: Tool) {
        self.brush.tool = Some(t);
    }
    pub fn test_strokes(&self) -> usize {
        self.open.as_ref().map_or(0, |o| o.edit.look.strokes.len())
    }
    pub fn test_stars(&mut self) {
        self.change(true, |e| e.steps.stars = true);
        self.find = "orion".into();
    }
    pub fn test_window(&mut self, w: &str, on: bool) {
        match w {
            "export" => self.export.open = on,
            "credits" => self.credits = on,
            "guide" => self.guide = on.then_some(6),
            _ => self.stack.as_mut().unwrap().test_more(on),
        }
    }
    /// Trimmed, stretched by hand, and a curve.
    pub fn test_tools(&mut self) {
        self.change(true, |e| {
            (e.steps.trim, e.steps.stretch, e.steps.lift) = (6.0, "levels".into(), 35.0);
            let l = Arc::make_mut(&mut e.look);
            l.retrim(0.0, 6.0);
            l.curves[0] = vec![[0.0, 0.0], [60.0, 45.0], [150.0, 170.0], [255.0, 255.0]];
        });
    }
    pub fn test_export(&mut self, sh: &mut Shared, jpeg: Option<u8>) {
        self.export_to(sh, jpeg.is_none(), jpeg, false);
    }
}

fn theme_title() -> FontId {
    semibold(15.0)
}

/// A brush's color on screen.
fn tint(t: Tool) -> Option<egui::Color32> {
    TINTS.iter().find(|x| x.0 == t).map(|x| egui::Color32::from_rgb((x.1[0] * 255.0) as u8, (x.1[1] * 255.0) as u8, (x.1[2] * 255.0) as u8))
}

/// Opens a file in Develop, among nothing else.
fn develop(sh: &mut Shared, p: &Path) {
    let id = p.to_string_lossy().to_string();
    let list = p.parent().and_then(|d| flightroom_core::library::scan_photos(d, false).ok()).unwrap_or_default();
    match list.into_iter().find(|x| x.id == id) {
        Some(x) => sh.pending = Some(crate::library_view::Action::Develop { list: vec![x], at: 0 }),
        None => sh.say(format!("Saved {}", p.file_name().unwrap_or_default().to_string_lossy())),
    }
}

/// Asks for photos (one or many).
fn pick_files(title: &str) -> Vec<PathBuf> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let exts: Vec<&str> = photolib::RAW_EXTS.iter().chain(photolib::JPEG_EXTS).chain(flightroom_core::formats::IMAGE_EXTS).chain(flightroom_astro::fits::EXTS).map(|e| e.trim_start_matches('.')).filter(|e| !e.starts_with("ps")).collect();
        rfd::FileDialog::new().set_title(title).add_filter("Photos", &exts).pick_files().unwrap_or_default()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = title;
        std::env::var("FR4_PICK_FILE").map(|v| v.split('|').map(PathBuf::from).collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
