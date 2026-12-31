//! The window: the sidebar (3.x src/App.jsx) and the tab it shows.

use crate::config::{self, Config};
use crate::cull::Cull;
use crate::develop::Develop;
use crate::images::Images;
use crate::library_view::{Action, Library};
use crate::native::MAC;
use crate::theme::*;
use crate::widgets;
use egui::{Stroke, Ui};
use flightroom_core::library::{Photo, Photos};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What every tab shares: the photo reader, the pictures, the settings, the toast.
pub struct Shared {
    pub photos: Arc<Photos>,
    pub images: Images,
    pub cfg: Config,
    toast: Option<(String, Instant)>,
    writes: Sender<Write>,
    failed: Receiver<String>,
    /// Ratings made this frame, for the other tab.
    pub rated: Vec<(String, i32)>,
    pub pending: Option<Action>,
    /// On-device AI (masks, Denoise, the AI grade, auto-rate's subjects).
    pub ai: Arc<flightroom_ai::Ai>,
    /// AI jobs that finished this frame: (title, what), for a notification when the window is in the background.
    pub done: Vec<(String, String)>,
}

impl Shared {
    pub fn say(&mut self, s: String) {
        self.toast = Some((s, Instant::now()));
    }

    /// An AI job finished (3.x notify.js aiDone): Windows says so when Flightroom isn't the window in front.
    pub fn ai_done(&mut self, title: impl Into<String>, body: impl Into<String>) {
        self.done.push((title.into(), body.into()));
    }

    /// Saves stars in the background, one at a time in the order given (so quick
    /// key presses on one photo end with the last one).
    pub fn rate(&mut self, p: Photo, n: i32) {
        self.rated.push((p.id.clone(), n));
        let _ = self.writes.send(Write::Rate(p, n));
    }

    /// Saves Develop settings to a photo's sidecar in the background (after any
    /// stars already waiting, so neither overwrites the other).
    /// Keeps a developed thumbnail for the filmstrips (after any save already waiting).
    pub fn keep_thumb(&mut self, id: String, sidecar: String, jpeg: Vec<u8>) {
        let _ = self.writes.send(Write::Thumb(id, PathBuf::from(sidecar), jpeg));
    }

    pub fn save_develop(&mut self, sidecar: String, x: flightroom_engine::save::Xmp) {
        let _ = self.writes.send(Write::Develop(PathBuf::from(sidecar), x));
    }
    /// Pasted settings or a preset for a photo that isn't open: put on its
    /// sidecar as it is when the write comes up, after any edit already waiting.
    pub fn paste_develop(&mut self, sidecar: String, part: serde_json::Map<String, serde_json::Value>) {
        let _ = self.writes.send(Write::Paste(PathBuf::from(sidecar), part));
    }
}

enum Write {
    Rate(Photo, i32),
    Develop(PathBuf, flightroom_engine::save::Xmp),
    Paste(PathBuf, serde_json::Map<String, serde_json::Value>),
    /// A developed thumbnail (JPEG) for a photo, kept for its sidecar as it is once written.
    Thumb(String, PathBuf, Vec<u8>),
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Home,
    Library,
    Cull,
    Develop,
    Astro,
    Settings,
    Gear,
}

pub struct App {
    sh: Shared,
    tab: Tab,
    library: Library,
    cull: Cull,
    develop: Develop,
    astro: crate::astro::Astro,
    /// Left Astro at, as `away` for Develop.
    astro_away: Option<std::time::Instant>,
    gear: crate::gearui::GearUi,
    /// Settings' AI card, filled on a worker thread (checking the models can reach the network).
    ai_status: Arc<std::sync::Mutex<Option<flightroom_ai::Status>>>,
    updates: crate::updater::Updater,
    /// Left Develop at (its photo is let go of after RELEASE_AFTER away).
    away: Option<std::time::Instant>,
    /// Library and Culling open the same folder: the folder each had last frame,
    /// and one picked in the Library that Culling opens when it's next shown.
    link: FolderLink,
    /// Started on "last open screen" in Develop: opens it once Culling has the folder.
    resume_develop: bool,
    /// The window as it is (its size and place kept from before it was maximized).
    window: Option<crate::config::Window>,
    control_click: crate::native::ControlClick,
}

#[derive(Default)]
struct FolderLink {
    library: Option<String>,
    cull: Option<String>,
    for_cull: Option<String>,
}

/// How long Develop keeps its photo while you're on another page.
const RELEASE_AFTER: std::time::Duration = std::time::Duration::from_secs(120);

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::theme::fonts(&cc.egui_ctx);
        crate::theme::style(&cc.egui_ctx);
        flightroom_engine::raster::set_asset_dir(config::data_dir().join("placed"));
        let photos = Arc::new(Photos::new(config::data_dir().join("thumbs")));
        let (writes, jobs) = channel::<Write>();
        let (fail_tx, failed) = channel();
        let (p2, ctx) = (photos.clone(), cc.egui_ctx.clone());
        let remade = Arc::new(std::sync::Mutex::new(Vec::new()));
        let remade2 = remade.clone();
        std::thread::Builder::new()
            .name("writes".into())
            .spawn(move || {
                for w in jobs {
                    let err = match &w {
                        Write::Rate(p, n) => p2
                            .rate(p, *n)
                            .err()
                            .map(|e| format!("Couldn't save the stars of {}: {e}", p.label())),
                        Write::Develop(path, x) => p2
                            .edit_sidecar(path, |old| flightroom_engine::save::apply(old, x))
                            .err()
                            .map(|e| format!("Couldn't save the edit: {e}")),
                        Write::Paste(path, part) => p2
                            .edit_sidecar(path, |old| crate::develop::copy::paste_into_sidecar(old, part))
                            .err()
                            .map(|e| format!("Couldn't save the edit: {e}")),
                        Write::Thumb(id, sidecar, jpeg) => {
                            if p2.save_developed(id, sidecar, jpeg).is_ok() {
                                remade2.lock().unwrap().push(id.clone());
                                ctx.request_repaint();
                            }
                            None
                        }
                    };
                    if let Some(e) = err {
                        let _ = fail_tx.send(e);
                        ctx.request_repaint();
                    }
                }
            })
            .expect("writes thread");
        let mut cfg = Config::load();
        // The profile new photos start with: 3.x's last pick the first time (Adobe Standard for Jaewon).
        if cfg.start_profile_dev.is_empty() {
            cfg.start_profile_dev = flightroom_core::webstore::flightroom3_dir()
                .and_then(|d| flightroom_core::webstore::read(&d, |k| k == "flightroom-last-profile").ok())
                .and_then(|m| m.get("flightroom-last-profile").cloned())
                .map(|v| v.trim_matches('"').to_string())
                .filter(|v| ["adobe", "standard", "camera", "agx"].contains(&v.as_str()))
                .unwrap_or_else(|| "standard".into());
            cfg.save();
        }
        flightroom_engine::params::Settings::set_start_profile(&cfg.start_profile_dev);
        // The page it opens on (3.x Settings > Start page).
        let mut start_gear = None;
        // "Last open screen": the tab it was left on (Settings isn't one).
        let last = cfg.start_page == "last";
        let page = if last {
            match cfg.tab.as_str() {
                "gear" => match crate::gearui::Page::from_key(&cfg.last_gear) {
                    Some(p) => {
                        start_gear = Some(p);
                        "gear-page"
                    }
                    None => "mygear",
                },
                t => t,
            }
            .to_string()
        } else {
            cfg.start_page.clone()
        };
        let resume = (last && matches!(page.as_str(), "cull" | "develop")).then(|| (cfg.recent.first().cloned(), cfg.last_photo.clone(), page == "develop"));
        let tab = match page.as_str() {
            "gear-page" => Tab::Gear,
            "cull" | "develop" => Tab::Cull,
            "library" => Tab::Library,
            "astro" => Tab::Astro,
            "mygear" => {
                start_gear = Some(crate::gearui::Page::Mine);
                Tab::Gear
            }
            "catalog" => {
                start_gear = Some(crate::gearui::Page::Catalog);
                Tab::Gear
            }
            "news" => {
                start_gear = Some(crate::gearui::Page::News);
                Tab::Gear
            }
            g if g.starts_with("group:") => {
                start_gear = Some(crate::gearui::Page::Group(g[6..].to_string()));
                Tab::Gear
            }
            _ => Tab::Home,
        };
        let mut sh = Shared {
            images: Images::new(photos.clone(), remade),
            photos,
            cfg,
            toast: None,
            writes,
            failed,
            rated: Vec::new(),
            pending: None,
            ai: {
                flightroom_engine::looks::set_dir(config::looks_dir());
                Arc::new(flightroom_ai::Ai::new(config::models_dir()))
            },
            done: Vec::new(),
        };
        let library = Library::new(&mut sh);
        let ai = sh.ai.clone();
        let mut cull = Cull::new();
        // FR4_OPEN=<folder> opens it in Culling at the start (for testing).
        let mut resume_develop = false;
        if let Ok(f) = std::env::var("FR4_OPEN") {
            cull.open(&mut sh, &f, None);
        } else if let Some((Some(folder), photo, dev)) = resume {
            // The folder and photo it was left on; Develop opens once Culling has them.
            cull.open(&mut sh, &folder, (!photo.is_empty()).then_some(photo.as_str()));
            resume_develop = dev;
        }
        App {
            sh,
            tab: if std::env::var("FR4_OPEN").is_ok() {
                Tab::Cull
            } else {
                tab
            },
            library,
            cull,
            develop: Develop::new(ai),
            astro: crate::astro::Astro::new(),
            astro_away: None,
            gear: {
                let mut g = crate::gearui::GearUi::new(&cc.egui_ctx);
                if let Some(p) = start_gear {
                    g.go(p);
                }
                g
            },
            ai_status: Default::default(),
            updates: {
                let u = crate::updater::Updater::default();
                u.start(&cc.egui_ctx);
                u
            },
            away: None,
            link: FolderLink::default(),
            resume_develop,
            window: None,
            control_click: Default::default(),
        }
        .linked()
    }

    /// Starts the folder link from how things are now (nothing opens at start).
    fn linked(mut self) -> Self {
        self.link.library = self.library_folder();
        self.link.cull = self.cull.folder.clone();
        self
    }

    fn library_folder(&self) -> Option<String> {
        match &self.sh.cfg.library.source {
            flightroom_core::catalog::Source::Folder(p) => Some(p.clone()),
            _ => None,
        }
    }

    /// A folder opened in Culling shows in the Library, and one picked in the
    /// Library opens in Culling (when Culling is next shown, so the Library
    /// doesn't wait on it).
    fn sync_folders(&mut self) {
        use crate::library_view::same_folder;
        let lib = self.library_folder();
        if lib != self.link.library {
            self.link.library = lib.clone();
            self.link.for_cull = lib.filter(|p| !self.cull.folder.as_deref().is_some_and(|c| same_folder(c, p)));
        }
        let cull = self.cull.folder.clone();
        if cull != self.link.cull {
            self.link.cull = cull.clone();
            if let Some(f) = cull {
                self.link.for_cull = None;
                if !self.link.library.as_deref().is_some_and(|l| same_folder(l, &f)) {
                    self.library.show_folder(&mut self.sh, &f);
                }
            }
        }
        if self.tab == Tab::Cull {
            if let Some(f) = self.link.for_cull.take() {
                self.cull.open(&mut self.sh, &f, None);
                self.link.cull = self.cull.folder.clone();
            }
        }
    }

    /// Develop, Astro and the Library show the sidebar as a slim strip of icons (3.x .app.rail).
    fn rail(&self) -> bool {
        matches!(self.tab, Tab::Develop | Tab::Library | Tab::Astro)
    }

    /// The sidebar (3.x App.jsx): Home; Gear; Photos; Groups; then the gear list's
    /// refresh and Settings at the foot. 248 px, or a 56 px strip of icons in Develop and the Library.
    fn sidebar(&mut self, ui: &mut Ui) {
        let rail = self.rail();
        egui::Panel::left("nav")
            .exact_size(if rail { 56.0 } else { 248.0 })
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(BG2)
                    .inner_margin(if rail { egui::Margin::symmetric(8, 12) } else { egui::Margin::symmetric(12, 16) }),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let r = ui.max_rect();
                ui.painter().vline(r.right() + if rail { 7.5 } else { 11.5 }, egui::Rangef::new(r.top() - 20.0, r.bottom() + 20.0), Stroke::new(1.0, LINE));
                let label = |ui: &mut Ui, text: &str, plus: Option<&mut bool>| {
                    if rail {
                        ui.add_space(8.0);
                        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
                        ui.painter().hline(egui::Rangef::new(r.center().x - 12.0, r.center().x + 12.0), r.center().y, Stroke::new(1.0, LINE));
                        ui.add_space(8.0);
                        return;
                    }
                    ui.add_space(16.0);
                    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::hover());
                    ui.painter().text(egui::pos2(r.left() + 10.0, r.center().y), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(12.0), MUTED);
                    if let Some(p) = plus {
                        let br = egui::Rect::from_center_size(egui::pos2(r.right() - 20.0, r.center().y), egui::vec2(20.0, 20.0));
                        let resp = ui.interact(br, ui.scope_id().with(("nav-plus", text)), egui::Sense::click());
                        widgets::paint_icon_btn(ui, br, &resp, "plus", false, 14.0, true);
                        if resp.on_hover_text("New group").clicked() {
                            *p = true;
                        }
                    }
                    ui.add_space(4.0);
                };
                let go = |ui: &mut Ui, icon: &str, name: &str, t: Tab, this: &mut Self| {
                    // Retouch is Develop in another mode (with its own documents when no photo is open).
                    let retouch = name == "Retouch";
                    let here = this.tab == t && (t != Tab::Develop || this.develop.retouch_on() == retouch);
                    if widgets::nav_item_ex(ui, widgets::NavIcon::Icon(icon), name, here, true, None, rail).clicked() {
                        if t == Tab::Develop {
                            this.develop.set_retouch(retouch);
                        }
                        this.switch(t);
                    }
                };
                go(ui, "home", "Home", Tab::Home, self);
                label(ui, "Gear", None);
                let here = self.tab == Tab::Gear;
                if self.gear.nav_gear(ui, here, rail) {
                    self.switch(Tab::Gear);
                }
                label(ui, "Photos", None);
                go(ui, "library", "Library", Tab::Library, self);
                go(ui, "photo", "Culling", Tab::Cull, self);
                go(ui, "develop", "Develop", Tab::Develop, self);
                go(ui, "heal", "Retouch", Tab::Develop, self);
                go(ui, "astro", "Astro", Tab::Astro, self);
                let mut add = false;
                label(ui, "Groups", Some(&mut add));
                if add {
                    self.gear.new_group();
                    self.switch(Tab::Gear);
                }
                egui::ScrollArea::vertical().id_salt("nav-groups").max_height((ui.available_height() - if rail { 60.0 } else { 120.0 }).max(40.0)).show(ui, |ui| {
                    if self.gear.nav_groups(ui, here, rail) {
                        self.switch(Tab::Gear);
                    }
                });
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    if widgets::nav_item_ex(ui, widgets::NavIcon::Icon("settings"), "Settings", self.tab == Tab::Settings, true, None, rail).clicked() {
                        self.switch(Tab::Settings);
                    }
                    if !rail {
                        self.gear.refresh_item(ui);
                        self.update_box(ui);
                    }
                    ui.add_space(12.0);
                    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
                    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, LINE));
                });
            });
    }

    /// 3.x UpdateReady: a box over the sidebar's foot once an update has downloaded.
    fn update_box(&mut self, ui: &mut Ui) {
        let st = self.updates.status();
        if st.state != "ready" {
            return;
        }
        egui::Frame::new().fill(widgets::PANEL2).stroke(Stroke::new(1.0, LINE)).corner_radius(R2).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new("Update ready").size(13.0).color(TEXT));
                    ui.label(widgets::small(st.message.replace(" will install when you close Flightroom", "")));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::btn(ui, None, "Restart", widgets::Kind::Primary, true).clicked() && self.updates.install(true) {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
        });
        ui.add_space(4.0);
    }

    /// Flightroom's own title bar (3.x titlebar.jsx): the name, a strip to drag the
    /// window by (double-click maximizes), and minimize / maximize / close.
    fn titlebar(&mut self, ui: &mut Ui) {
        egui::Panel::top("titlebar")
            .exact_size(32.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(BG2))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, LINE));
                let (max, full) = ui.ctx().input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
                let buttons = if MAC { 0.0 } else { 138.0 };
                let drag = ui.interact(egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - buttons, rect.bottom())), ui.scope_id().with("drag"), egui::Sense::click_and_drag());
                #[cfg(target_os = "macos")]
                if drag.double_clicked() {
                    crate::native::zoom_window();
                }
                if drag.double_clicked() && !MAC {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
                } else if drag.drag_started() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                // A Mac's window keeps its own buttons at the left (none in full screen).
                let left = if MAC && !full { 78.0 } else { 14.0 };
                ui.painter().text(egui::pos2(rect.left() + left, rect.center().y), egui::Align2::LEFT_CENTER, "Flightroom", egui::FontId::proportional(12.0), MUTED);
                if MAC {
                    return;
                }
                let mut x = rect.right() - 46.0 * 3.0;
                for (i, tip) in [(0, "Minimize"), (1, if max { "Restore" } else { "Maximize" }), (2, "Close")] {
                    let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(46.0, rect.height()));
                    let resp = ui.interact(r, ui.scope_id().with(("tb", i)), egui::Sense::click()).on_hover_text(tip);
                    let down = resp.is_pointer_button_down_on();
                    if resp.hovered() {
                        let fill = if i == 2 {
                            if down { egui::Color32::from_rgb(0xa3, 0x26, 0x1a) } else { egui::Color32::from_rgb(0xc4, 0x2b, 0x1c) }
                        } else if down {
                            widgets::PANEL2
                        } else {
                            SEL
                        };
                        ui.painter().rect_filled(r, 0.0, fill);
                    }
                    let c = if resp.hovered() { if i == 2 { egui::Color32::WHITE } else { TEXT } } else { TEXT2 };
                    let st = Stroke::new(1.0, c);
                    let o = r.center() - egui::vec2(5.0, 5.0);
                    let p = ui.painter();
                    match i {
                        0 => {
                            p.hline(egui::Rangef::new(o.x, o.x + 10.0), o.y + 5.5, st);
                        }
                        1 if max => {
                            p.rect_stroke(egui::Rect::from_min_size(o + egui::vec2(0.5, 2.5), egui::vec2(7.0, 7.0)), 0.0, st, egui::StrokeKind::Middle);
                            p.line(vec![o + egui::vec2(2.5, 2.5), o + egui::vec2(2.5, 0.5), o + egui::vec2(9.5, 0.5), o + egui::vec2(9.5, 7.5), o + egui::vec2(7.5, 7.5)], st);
                        }
                        1 => {
                            p.rect_stroke(egui::Rect::from_min_size(o + egui::vec2(0.5, 0.5), egui::vec2(9.0, 9.0)), 0.0, st, egui::StrokeKind::Middle);
                        }
                        _ => {
                            p.line_segment([o + egui::vec2(0.5, 0.5), o + egui::vec2(9.5, 9.5)], st);
                            p.line_segment([o + egui::vec2(9.5, 0.5), o + egui::vec2(0.5, 9.5)], st);
                        }
                    }
                    if resp.clicked() {
                        ui.ctx().send_viewport_cmd(match i {
                            0 => egui::ViewportCommand::Minimized(true),
                            1 => egui::ViewportCommand::Maximized(!max),
                            _ => egui::ViewportCommand::Close,
                        });
                    }
                    x += 46.0;
                }
            });
    }

    /// The window has no Windows frame, so its edges resize it (5 px in from each edge).
    fn resize_edges(&self, ctx: &egui::Context) {
        // A Mac's window resizes by itself.
        if MAC {
            return;
        }
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
            return;
        }
        let r = ctx.content_rect();
        let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        const E: f32 = 5.0;
        let (l, rt, t, b) = (p.x - r.left() < E, r.right() - p.x < E, p.y - r.top() < E, r.bottom() - p.y < E);
        use egui::viewport::ResizeDirection as D;
        let dir = match (l, rt, t, b) {
            (true, _, true, _) => Some(D::NorthWest),
            (_, true, true, _) => Some(D::NorthEast),
            (true, _, _, true) => Some(D::SouthWest),
            (_, true, _, true) => Some(D::SouthEast),
            (true, ..) => Some(D::West),
            (_, true, ..) => Some(D::East),
            (_, _, true, _) => Some(D::North),
            (.., true) => Some(D::South),
            _ => None,
        };
        let Some(d) = dir else { return };
        ctx.set_cursor_icon(match d {
            D::North | D::South => egui::CursorIcon::ResizeVertical,
            D::East | D::West => egui::CursorIcon::ResizeHorizontal,
            D::NorthWest | D::SouthEast => egui::CursorIcon::ResizeNwSe,
            _ => egui::CursorIcon::ResizeNeSw,
        });
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
        }
    }

    fn switch(&mut self, t: Tab) {
        if self.tab == Tab::Develop && t != Tab::Develop {
            self.develop.flush(&mut self.sh);
            self.away = Some(std::time::Instant::now());
        }
        if t == Tab::Develop {
            self.away = None;
        }
        self.astro_away = (self.tab == Tab::Astro && t != Tab::Astro).then(std::time::Instant::now).or(self.astro_away).filter(|_| t != Tab::Astro);
        if t == Tab::Develop && !self.develop.has_photo() {
            if let Some(Action::Develop { list, at }) = self.cull.develop_list() {
                self.sh.pending = Some(Action::Develop { list, at });
                return;
            }
        }
        self.tab = t;
        // A folder picked in the Library opens before Culling draws its home page.
        if t == Tab::Cull {
            self.sync_folders();
        }
        let name = match t {
            Tab::Cull => "cull",
            Tab::Develop => "develop",
            Tab::Astro => "astro",
            Tab::Gear => "gear",
            Tab::Home => "home",
            _ => "library",
        };
        if t == Tab::Settings {
            self.refresh_ai();
        }
        if t != Tab::Settings {
            self.sh.cfg.tab = name.into();
            self.sh.cfg.save();
        }
    }

    /// Keeps the window's size and place (while it isn't maximized or full
    /// screen, so a restore goes back to them), and whether it is.
    fn track_window(&mut self, ctx: &egui::Context) {
        let w = ctx.input(|i| {
            let v = i.viewport();
            let (max, full) = (v.maximized.unwrap_or(false), v.fullscreen.unwrap_or(false));
            let mut w = self.window.or(self.sh.cfg.window).unwrap_or(crate::config::Window { w: 1440.0, h: 900.0, x: f32::MIN, y: f32::MIN, maximized: false, fullscreen: false });
            if !max && !full {
                if let Some(r) = v.inner_rect {
                    w.w = r.width();
                    w.h = r.height();
                }
                if let Some(r) = v.outer_rect {
                    w.x = r.left();
                    w.y = r.top();
                }
            }
            w.maximized = max;
            w.fullscreen = full;
            w
        });
        self.window = Some(w);
    }

    /// Where Flightroom was left (for Settings > Start page "Last open screen") and its window.
    fn remember(&mut self) {
        let photo = match self.tab {
            Tab::Develop => self.develop.current_id(),
            Tab::Cull => self.cull.current_id(),
            _ => None,
        };
        if let Some(p) = photo {
            self.sh.cfg.last_photo = p;
        }
        self.sh.cfg.last_gear = self.gear.page.key();
        if self.window.is_some() {
            self.sh.cfg.window = self.window;
        }
        self.sh.cfg.save();
    }

    /// Lightroom's panel keys (3.x App.jsx): F7 the left panel, F8 the right, F6 the filmstrip,
    /// Tab both side panels (shows both if either is hidden, else hides both) in the photo pages.
    fn layout_keys(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.focused().is_some()) || ctx.input(|i| i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command) {
            return;
        }
        let photo_page = matches!(self.tab, Tab::Cull | Tab::Develop | Tab::Library | Tab::Astro);
        let c = &mut self.sh.cfg;
        let (f6, f7, f8, tab) = ctx.input(|i| (i.key_pressed(egui::Key::F6), i.key_pressed(egui::Key::F7), i.key_pressed(egui::Key::F8), i.key_pressed(egui::Key::Tab) && !i.modifiers.shift));
        if !(f6 || f7 || f8 || (tab && photo_page)) {
            return;
        }
        if f6 {
            c.filmstrip = !c.filmstrip;
        }
        if f7 {
            c.sidebar = !c.sidebar;
        }
        if f8 {
            c.panel = !c.panel;
        }
        if tab && photo_page {
            let show = !c.sidebar || !c.panel;
            c.sidebar = show;
            c.panel = show;
        }
        c.save();
    }

    /// Home (3.x home.jsx): today's date, then cards for Culling, your kit, the news and your groups.
    fn home(&mut self, ui: &mut Ui) {
        let mut go: Option<Tab> = None;
        let mut open_folder: Option<String> = None;
        let mut gear_page: Option<crate::gearui::Page> = None;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let full = ui.available_width();
                let w = (full - 64.0).min(1440.0);
                ui.add_space(32.0);
                ui.horizontal(|ui| {
                    ui.add_space((full - w) / 2.0);
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        let today = chrono::Local::now().format("%A, %B %-d").to_string();
                        widgets::view_head(ui, "Home", &today);
                        ui.add_space(24.0);
                        let cols = (((w + 16.0) / (340.0 + 16.0)).floor() as usize).max(1);
                        let cw = (w - 16.0 * (cols - 1) as f32) / cols as f32;
                        let g = &self.gear.g;
                        let mine: Vec<&serde_json::Value> = g.all.iter().filter(|x| g.is_owned(x["id"].as_str().unwrap_or(""))).collect();
                        let name = |x: &serde_json::Value| format!("{} {}", x["brand"].as_str().unwrap_or(""), x["model"].as_str().unwrap_or(""));
                        let bodies: Vec<String> = mine.iter().filter(|x| x["type"] == "body").map(|x| name(x)).collect();
                        let lenses: Vec<String> = mine.iter().filter(|x| x["type"] == "lens").map(|x| name(x)).collect();
                        let acc = mine.len() - bodies.len() - lenses.len();
                        let month = g.news["months"].as_array().and_then(|m| m.iter().max_by_key(|x| x["id"].as_str().unwrap_or("").to_string())).cloned();
                        let groups: Vec<(String, String, usize, egui::Color32)> = g.groups().iter().map(|x| (x["id"].as_str().unwrap_or("").into(), x["name"].as_str().unwrap_or("").into(), x["presets"].as_array().map_or(0, Vec::len), crate::gearui::hex(x["color"].as_str().unwrap_or("")))).collect();
                        let recent = self.sh.cfg.recent.clone();
                        let stats = self.sh.cfg.stats.clone();
                        let folder_name = |f: &str| f.rsplit(['\\', '/']).next().unwrap_or(f).to_string();
                        let mut cards: Vec<Box<dyn FnOnce(&mut Ui) + '_>> = Vec::new();
                        let (go, open_folder, gear_page) = (std::cell::RefCell::new(&mut go), std::cell::RefCell::new(&mut open_folder), std::cell::RefCell::new(&mut gear_page));
                        let (go, open_folder, gear_page) = (&go, &open_folder, &gear_page);
                        let head = |ui: &mut Ui, icon: &str, t: &str| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.add(crate::theme::icon(icon, 16.0, MUTED));
                                ui.label(egui::RichText::new(t).size(13.0).color(MUTED));
                            });
                            ui.add_space(8.0);
                        };
                        let big = |ui: &mut Ui, t: &str| {
                            ui.label(egui::RichText::new(t).size(20.0).color(TEXT));
                        };
                        let list_item = |ui: &mut Ui, dot: Option<egui::Color32>, text: &str, right: &str, click: bool| -> bool {
                            let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), if click { 32.0 } else { 28.0 }), if click { egui::Sense::click() } else { egui::Sense::hover() });
                            let r = r.expand2(egui::vec2(10.0, 0.0));
                            if click && resp.hovered() {
                                ui.painter().rect_filled(r, R2, widgets::PANEL2);
                            }
                            let c = if click && resp.hovered() { TEXT } else { TEXT2 };
                            let mut x = r.left() + 10.0;
                            if let Some(d) = dot {
                                ui.painter().circle_filled(egui::pos2(x + 4.0, r.center().y), 4.0, d);
                                x += 18.0;
                            }
                            ui.painter().text(egui::pos2(x, r.center().y), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(14.0), c);
                            ui.painter().text(egui::pos2(r.right() - 10.0, r.center().y), egui::Align2::RIGHT_CENTER, right, egui::FontId::monospace(12.0), MUTED);
                            resp.clicked()
                        };
                        cards.push(Box::new(move |ui: &mut Ui| {
                            head(ui, "photo", "Culling");
                            if let Some(last) = recent.first() {
                                big(ui, &folder_name(last));
                                let st = stats.get(last);
                                ui.label(widgets::small(st.map_or("Opened last".into(), |s| format!("{} photos · {} rated", s.photos, s.rated))));
                                if let Some(s) = st.filter(|s| s.photos > 0) {
                                    ui.add_space(8.0);
                                    widgets::bar(ui, s.rated as f32 / s.photos as f32, ui.available_width());
                                    ui.add_space(4.0);
                                }
                                if recent.len() > 1 {
                                    ui.add_space(8.0);
                                    for f in recent.iter().skip(1).take(3) {
                                        let right = stats.get(f).map_or(String::new(), |s| format!("{}/{}", s.rated, s.photos));
                                        if list_item(ui, None, &folder_name(f), &right, true) {
                                            **open_folder.borrow_mut() = Some(f.clone());
                                        }
                                    }
                                }
                                ui.add_space(16.0);
                                ui.horizontal(|ui| {
                                    if widgets::primary(ui, "Continue culling").clicked() {
                                        **open_folder.borrow_mut() = Some(last.clone());
                                    }
                                    if widgets::button(ui, "All folders").clicked() {
                                        **go.borrow_mut() = Some(Tab::Cull);
                                    }
                                });
                            } else {
                                ui.label(widgets::dim("Open a folder from a shoot to rate photos with the number keys."));
                                ui.add_space(16.0);
                                if widgets::primary(ui, "Start culling").clicked() {
                                    **go.borrow_mut() = Some(Tab::Cull);
                                }
                            }
                        }));
                        cards.push(Box::new(move |ui: &mut Ui| {
                            head(ui, "bag", "My kit");
                            big(ui, &if bodies.is_empty() { "No camera yet".to_string() } else { bodies.join(", ") });
                            ui.label(widgets::small(format!("{} lenses · {acc} accessories", lenses.len())));
                            ui.add_space(8.0);
                            for l in lenses.iter().take(4) {
                                list_item(ui, None, l, "", false);
                            }
                            ui.add_space(16.0);
                            if widgets::button(ui, "Open My Gear").clicked() {
                                **gear_page.borrow_mut() = Some(crate::gearui::Page::Mine);
                            }
                        }));
                        if let Some(m) = month {
                            cards.push(Box::new(move |ui: &mut Ui| {
                                head(ui, "news", &format!("News · {}", m["title"].as_str().unwrap_or("")));
                                if let Some(t) = m["forYou"].as_str() {
                                    ui.label(egui::RichText::new(t).color(TEXT2));
                                }
                                ui.label(widgets::small(format!("{} announcements", m["items"].as_array().map_or(0, Vec::len))));
                                ui.add_space(16.0);
                                if widgets::button(ui, "Read the news").clicked() {
                                    **gear_page.borrow_mut() = Some(crate::gearui::Page::News);
                                }
                            }));
                        }
                        cards.push(Box::new(move |ui: &mut Ui| {
                            head(ui, "grid", "Groups");
                            for (id, n, k, c) in &groups {
                                if list_item(ui, Some(*c), n, &format!("{k} preset{}", if *k == 1 { "" } else { "s" }), true) {
                                    **gear_page.borrow_mut() = Some(crate::gearui::Page::Group(id.clone()));
                                }
                            }
                        }));
                        let rows = cards.len().div_ceil(cols);
                        let mut it = cards.into_iter();
                        for row in 0..rows {
                            let hid = ui.scope_id().with(("home-row", row));
                            let min_h: f32 = ui.ctx().data(|d| d.get_temp(hid)).unwrap_or(0.0);
                            let mut tallest = 0.0f32;
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 16.0;
                                for _ in 0..cols {
                                    let Some(card) = it.next() else { break };
                                    // A row's cards are as tall as its tallest card's content (3.x grid rows).
                                    egui::Frame::new().fill(widgets::PANEL).stroke(Stroke::new(1.0, LINE)).corner_radius(R3).inner_margin(20).show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.set_width(cw - 42.0);
                                            ui.set_min_height(min_h);
                                            let inner = ui.vertical(|ui| {
                                                ui.spacing_mut().item_spacing.y = 4.0;
                                                card(ui);
                                            });
                                            tallest = tallest.max(inner.response.rect.height());
                                        });
                                    });
                                }
                            });
                            if (tallest - min_h).abs() > 0.5 {
                                ui.ctx().data_mut(|d| d.insert_temp(hid, tallest));
                                ui.ctx().request_repaint();
                            }
                            ui.add_space(16.0);
                        }
                        ui.label(widgets::small("Choose the page Flightroom opens on in Settings"));
                        ui.add_space(64.0);
                    });
                });
            });
        });
        if let Some(f) = open_folder {
            self.switch(Tab::Cull);
            self.cull.open(&mut self.sh, &f, None);
        } else if let Some(t) = go {
            if t == Tab::Cull {
                self.cull.close_folder(&mut self.sh);
            }
            self.switch(t);
        } else if let Some(p) = gear_page {
            self.gear.go(p);
            self.switch(Tab::Gear);
        }
    }

    fn refresh_ai(&self) {
        let (ai, out) = (self.sh.ai.clone(), self.ai_status.clone());
        std::thread::spawn(move || *out.lock().unwrap() = Some(ai.status()));
    }

    /// AI masks (3.x AiDeviceCard), plus 4.0's models.
    fn ai_card(&mut self, ui: &mut Ui) {
        sec_title(ui, "AI masks");
        let st = self.ai_status.lock().unwrap().clone();
        let Some(st) = st else {
            muted_p(ui, "Checking the AI models…");
            return;
        };
        let mut prefer = st.prefer.clone();
        update_row(ui, |ui| {
            ui.label(egui::RichText::new("Run on").color(MUTED));
        }, |ui| {
            let card = if MAC { "Graphics chip" } else { "Graphics card" };
            let label = match prefer.as_str() { "gpu" => card, "cpu" => "Processor", _ => "Automatic" };
            crate::widgets::Dd::from_id_salt("set-ai-run").selected_text(label).show_ui(ui, |ui| {
                for (k, n) in [("auto", "Automatic"), ("gpu", card), ("cpu", "Processor")] {
                    if crate::widgets::Item::new(n).checked(prefer == k).show(ui) {
                        prefer = k.into();
                    }
                }
            });
        });
        if prefer != st.prefer {
            match self.sh.ai.clone().prefer(&prefer) {
                Ok(()) => self.refresh_ai(),
                Err(e) => self.sh.say(format!("Couldn't change it: {e}")),
            }
        }
        let dev = st.device.clone().unwrap_or_else(|| "processor".into());
        if MAC {
            small_p(ui, "Automatic uses your Mac's graphics chip. Grade by mood runs on the processor, and so does Subject on Macs with less than 16 GB of memory: the graphics chip finds finer edges but needs 3.5 GB for it.");
        } else {
            small_p(ui, &format!("Now on the {dev}. Automatic uses a separate graphics card when the computer has one, and the processor otherwise: graphics built into the processor are faster at it, but can flicker or crash while a mask is worked out."));
        }
        if !st.on_cpu.is_empty() {
            small_p(ui, if MAC { "Your graphics chip turned down some models, so those run on the processor." } else { "Your graphics card turned down some models, so those run on the processor." });
        }
        let names = [("subject", "Subject"), ("landscape", "Sky and landscape"), ("people", "People and skin"), ("denoise", "Denoise"), ("grade", "Grade by mood")];
        let mut lines = Vec::new();
        for (k, n) in names {
            if let Some(&have) = st.features.get(k) {
                let left = st.sizes.get(k).copied().unwrap_or(0) as f64 / 1e6;
                lines.push(if have { format!("{n}: downloaded") } else { format!("{n}: {left:.0} MB to download on first use") });
            }
        }
        if !lines.is_empty() {
            small_p(ui, &lines.join(" · "));
        }
        if let Some(e) = &st.error {
            small_p(ui, &format!("Couldn't check for models: {e}"));
        }
        small_p(ui, &format!("Models folder{}: {}", if MAC { "" } else { " (shared with Flightroom 3.x)" }, config::models_dir().display()));
    }

    /// App updates (3.x UpdatesCard): version, status, Check now / Restart now.
    fn updates_card(&mut self, ui: &mut Ui) {
        sec_title(ui, "App updates");
        let st = self.updates.status();
        let busy = matches!(st.state.as_str(), "checking" | "downloading");
        if busy {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        let mut check = false;
        let mut restart = false;
        update_row(ui, |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new(format!("Flightroom {}", env!("CARGO_PKG_VERSION"))).font(crate::theme::semibold(15.0)).color(TEXT));
                ui.label(widgets::small(if st.message.is_empty() { "Not checked yet".to_string() } else { st.message.clone() }));
            });
        }, |ui| {
            if st.state == "ready" {
                restart = widgets::btn(ui, Some("refresh"), "Restart now", widgets::Kind::Primary, false).clicked();
            } else {
                check = ui.add_enabled_ui(!busy, |ui| widgets::btn(ui, Some("refresh"), "Check now", widgets::Kind::Normal, false)).inner.clicked();
            }
        });
        if check {
            self.updates.check(ui.ctx());
        }
        if restart && self.updates.install(true) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        small_p(ui, if MAC { "Fixes download in the background and install when you close the app." } else { "Fixes download in the background and install when you close the app. 4.0 updates on its own, separate from Flightroom 3.x." });
    }

    /// Culling (3.x CullingCard): the rating and zoom keys, zoom amount, auto-advance, the thumbnail cache.
    fn culling_card(&mut self, ui: &mut Ui) {
        sec_title(ui, "Culling");
        muted_p(ui, "Keys that set star ratings. Click a key, then press the one you want. The number row and the number pad both work for the default keys.");
        let ctx = ui.ctx().clone();
        let lid = egui::Id::new("settings-key-listen");
        let nid = egui::Id::new("settings-key-note");
        let mut listening: Option<usize> = ctx.data(|d| d.get_temp(lid));
        let mut note: String = ctx.data(|d| d.get_temp(nid)).unwrap_or_default();
        let mut keys = self.sh.cfg.keys.clone();
        keys.resize(7, String::new());
        let defaults = config::default_keys();
        for (i, k) in keys.iter_mut().enumerate() {
            if k.is_empty() {
                *k = defaults[i].clone();
            }
        }
        // A key pressed while one is listening.
        if let Some(slot) = listening {
            let pressed = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key { key, pressed: true, .. } => Some(*key),
                    _ => None,
                })
            });
            if let Some(key) = pressed {
                let name = key.name().to_string();
                let reserved = matches!(key, egui::Key::ArrowLeft | egui::Key::ArrowRight | egui::Key::ArrowUp | egui::Key::ArrowDown | egui::Key::Home | egui::Key::End | egui::Key::Tab | egui::Key::Enter);
                if key == egui::Key::Escape {
                    listening = None;
                } else if reserved {
                    note = format!("{name} is used for moving around or zooming. Pick another key.");
                } else if slot == 6 && keys[..6].contains(&name) {
                    let r = keys.iter().position(|k| *k == name).unwrap();
                    note = format!("{name} already sets {}. Pick another key.", if r < 5 { format!("{} star{}", r + 1, if r > 0 { "s" } else { "" }) } else { "no rating".into() });
                } else if slot < 6 && keys[6] == name {
                    note = format!("{name} is the zoom key. Pick another key.");
                } else {
                    // Another rating with that key swaps with this one (3.x assignKey).
                    if let Some(other) = keys[..6].iter().position(|k| *k == name) {
                        if other != slot && slot < 6 {
                            keys[other] = keys[slot].clone();
                        }
                    }
                    keys[slot] = name;
                    note.clear();
                    listening = None;
                }
                ctx.input_mut(|i| i.events.clear());
            }
        }
        // The grid: 1-5 stars, Clear rating, Zoom in / out (3.x .key-grid, cells at least 200 px).
        let w = ui.available_width();
        let cols = ((w + 8.0) / 208.0).floor().max(1.0) as usize;
        let cw = (w - 8.0 * (cols as f32 - 1.0)) / cols as f32;
        let order = [0usize, 1, 2, 3, 4, 5, 6];
        for row in order.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for &slot in row {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(cw, 46.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, egui::CornerRadius::same(R2), crate::widgets::PANEL2);
                    let left = egui::pos2(r.left() + 12.0, r.center().y);
                    if slot < 5 {
                        let n = slot + 1;
                        let mut job = egui::text::LayoutJob::default();
                        let f = egui::TextFormat { font_id: egui::FontId::proportional(14.0), color: STAR, extra_letter_spacing: 1.0, ..Default::default() };
                        job.append(&"★".repeat(n), 0.0, f.clone());
                        job.append(&"★".repeat(5 - n), 0.0, egui::TextFormat { color: white(46), ..f });
                        let g = ui.painter().layout_job(job);
                        ui.painter().galley(left - egui::vec2(0.0, g.size().y / 2.0), g, STAR);
                    } else {
                        ui.painter().text(left, egui::Align2::LEFT_CENTER, if slot == 5 { "Clear rating" } else { "Zoom in / out" }, egui::FontId::proportional(14.0), TEXT);
                    }
                    let on = listening == Some(slot);
                    let text = if on { "Press a key…".to_string() } else { keys[slot].clone() };
                    let g = ui.painter().layout_no_wrap(text.clone(), egui::FontId::monospace(13.0), TEXT);
                    let kw = (g.size().x + 20.0).max(44.0);
                    let kr = egui::Rect::from_min_size(egui::pos2(r.right() - 12.0 - kw, r.center().y - 15.0), egui::vec2(kw, 30.0));
                    let resp = ui.interact(kr, egui::Id::new(("keycap", slot)), egui::Sense::click());
                    let p = ui.painter();
                    p.rect(kr, egui::CornerRadius::same(R), BG2, Stroke::new(1.0, if on { white(140) } else { LINE2 }), egui::StrokeKind::Inside);
                    p.rect_filled(egui::Rect::from_min_max(egui::pos2(kr.left() + 1.0, kr.bottom() - 3.0), egui::pos2(kr.right() - 1.0, kr.bottom() - 1.0)), egui::CornerRadius::same(2), LINE2);
                    p.galley(kr.center() - g.size() / 2.0 - egui::vec2(0.0, 1.0), g, TEXT);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        listening = if on { None } else { Some(slot) };
                        note.clear();
                    }
                }
            });
            ui.add_space(8.0 - ui.spacing().item_spacing.y);
        }
        if !note.is_empty() {
            ui.label(egui::RichText::new(&note).size(12.0).color(WARN));
        }
        ui.add_space(4.0);
        let is_default = keys == defaults;
        if ui.add_enabled_ui(!is_default, |ui| widgets::btn(ui, None, "Reset keys", widgets::Kind::Normal, true)).inner.clicked() {
            keys = defaults.clone();
        }
        if keys != self.sh.cfg.keys {
            self.sh.cfg.keys = keys;
            self.sh.cfg.save();
        }
        ctx.data_mut(|d| {
            d.insert_temp(lid, listening);
            d.insert_temp(nid, note);
        });
        if listening.is_some() {
            ctx.request_repaint();
        }
        ui.add_space(10.0);
        let mut z = self.sh.cfg.zoom;
        update_row(ui, |ui| {
            ui.label(egui::RichText::new("Zoom amount").color(TEXT));
        }, |ui| {
            let opts: Vec<(u32, String)> = config::ZOOM_LEVELS.iter().map(|z| (*z, format!("{z}%"))).collect();
            let opts: Vec<(u32, &str)> = opts.iter().map(|(z, s)| (*z, s.as_str())).collect();
            widgets::seg_small(ui, &mut z, &opts);
        });
        if z != self.sh.cfg.zoom {
            self.sh.cfg.zoom = z;
            self.sh.cfg.save();
        }
        small_p(ui, "100% shows every pixel of the photo, which is best for checking focus. 200% and up magnify further.");
        if toggle_big(ui, &mut self.sh.cfg.auto_advance, "Go to the next photo after rating") {
            self.sh.cfg.save();
        }
        if toggle_big(ui, &mut self.sh.cfg.subfolders, "Include subfolders when opening a folder") {
            self.sh.cfg.save();
        }
        small_p(ui, "Other keys: ← → move between photos, Home / End jump to the first or last, Esc zooms back out. Clicking the photo zooms in on the spot you clicked, and dragging moves around.");
        small_p(ui, "Stars are written to an .xmp file next to each RAW photo (for example JWL_5769.xmp), the standard Lightroom, Bridge and Capture One read. The RAW file itself is never changed. JPEGs without a RAW keep their stars inside the file.");
        // Thumbnail cache (.cull-cache): a rule above.
        let r = ui.available_rect_before_wrap();
        ui.painter().hline(r.x_range(), r.top() + 4.0, Stroke::new(1.0, LINE));
        ui.add_space(16.0);
        let bytes = self.sh.photos.cache_size();
        let mut clear = false;
        update_row(ui, |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(egui::RichText::new("Thumbnail cache").color(TEXT));
                ui.label(widgets::small(format!("{} on disk · {:.0} MB in graphics memory now", fmt_bytes(bytes), self.sh.images.gpu_bytes() as f64 / 1e6)));
            });
        }, |ui| {
            clear = ui.add_enabled_ui(bytes > 0, |ui| widgets::btn(ui, None, "Clear", widgets::Kind::Normal, true)).inner.clicked();
        });
        if clear {
            self.sh.photos.clear_cache();
            self.sh.say("Thumbnails cleared".into());
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                // 3.x .view.narrow: 760 px at most, centred, 32 px around.
                let full = ui.available_width();
                let w = (full - 64.0).min(760.0);
                ui.add_space(32.0);
                ui.horizontal(|ui| {
                    ui.add_space((full - w) / 2.0);
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        widgets::view_head(ui, "App", "Settings");
                        ui.add_space(24.0);
                        widgets::card(ui, |ui| self.updates_card(ui));
                        widgets::card(ui, |ui| {
                            sec_title(ui, "Start page");
                            let groups: Vec<(String, String)> = self.gear.g.groups().iter().map(|g| (format!("group:{}", g["id"].as_str().unwrap_or("")), g["name"].as_str().unwrap_or("").to_string())).collect();
                            let pages = [("last", "Last open screen"), ("home", "Home"), ("cull", "Culling"), ("develop", "Develop"), ("astro", "Astro"), ("library", "Library"), ("mygear", "My Gear"), ("catalog", "Catalog"), ("news", "News")];
                            let mut sp = self.sh.cfg.start_page.clone();
                            let label = pages.iter().find(|p| p.0 == sp).map(|p| p.1.to_string()).or_else(|| groups.iter().find(|g| g.0 == sp).map(|g| g.1.clone())).unwrap_or_else(|| "Home".into());
                            update_row(ui, |ui| {
                                ui.label(egui::RichText::new("The page Flightroom opens on.").color(MUTED));
                            }, |ui| {
                                crate::widgets::Dd::from_id_salt("set-start").selected_text(label).show_ui(ui, |ui| {
                                    for (k, l) in pages {
                                        if crate::widgets::Item::new(l).checked(sp == k).show(ui) {
                                            sp = k.into();
                                        }
                                    }
                                    for (k, l) in &groups {
                                        if crate::widgets::Item::new(l).checked(sp == *k).hint("Group").show(ui) {
                                            sp = k.clone();
                                        }
                                    }
                                });
                            });
                            if sp != self.sh.cfg.start_page {
                                self.sh.cfg.start_page = sp;
                                self.sh.cfg.save();
                            }
                        });
                        widgets::card(ui, |ui| self.culling_card(ui));
                        widgets::card(ui, |ui| {
                            sec_title(ui, "Notifications");
                            if toggle_big(ui, &mut self.sh.cfg.ai_notify, "Tell me when an AI job is done") {
                                self.sh.cfg.save();
                            }
                            small_p(ui, if MAC {
                                "When AI Denoise, an AI mask, an AI grade or an AI download finishes while you're in another app, your Mac shows a notification and Flightroom bounces in the Dock. Nothing shows while Flightroom is in front."
                            } else {
                                "When AI Denoise, an AI mask, an AI grade or an AI download finishes while you're in another window, Windows shows a notification and Flightroom's taskbar button flashes. Nothing shows while Flightroom is in front."
                            });
                        });
                        widgets::card(ui, |ui| self.ai_card(ui));
                        widgets::card(ui, |ui| {
                            sec_title(ui, "Editing apps you use");
                            muted_p(ui, "Presets check whether these apps can open each camera's photos and video.");
                            let mut apps = self.gear.g.apps();
                            let before = apps.clone();
                            for (id, name, kind) in flightroom_core::compat::EDITING_APPS {
                                let mut on = apps.iter().any(|a| a == id);
                                if toggle_big(ui, &mut on, &format!("{name}  ·  {}", if kind == "photo" { "RAW photos" } else { "video" })) {
                                    if on {
                                        apps.push(id.to_string());
                                    } else {
                                        apps.retain(|a| a != id);
                                    }
                                }
                            }
                            if apps != before {
                                self.gear.g.set_apps(apps);
                            }
                        });
                        widgets::card(ui, |ui| {
                            sec_title(ui, "Backup");
                            muted_p(ui, "Everything is saved on this computer automatically. Export a backup to move it to another PC.");
                            let id = egui::Id::new("settings-backup-msg");
                            let mut msg: String = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if widgets::btn(ui, None, "Export backup", widgets::Kind::Normal, false).clicked() {
                                    msg = self.export_backup();
                                }
                                if widgets::btn(ui, None, "Import backup", widgets::Kind::Normal, false).clicked() {
                                    msg = self.import_backup();
                                }
                            });
                            if !msg.is_empty() {
                                ui.add_space(8.0);
                                ui.label(egui::RichText::new(&msg).size(12.0).color(TEXT2));
                            }
                            ui.ctx().data_mut(|d| d.insert_temp(id, msg));
                        });
                        widgets::card(ui, |ui| {
                            sec_title(ui, "About Flightroom 4.0");
                            muted_p(ui, &format!("Version {}. The all-Rust rebuild: Library, Culling, Develop with masks, looks, presets and AI, Retouch with layers and Photoshop documents, Astro for the night sky, Export, and your gear.", env!("CARGO_PKG_VERSION")));
                            muted_p(ui, if MAC {
                                "Stars and edits are kept in sidecars beside your photos, the same ones Lightroom and Flightroom on Windows read and write."
                            } else {
                                "It has its own install, settings and thumbnails, and never changes Flightroom 3.x. Both read and write the same stars and edits in your sidecars."
                            });
                            small_p(ui, &format!("The Astro tab uses Siril {} (siril.org, GPL v3 or later) for stacking and processing: {}. {}", crate::astro::setup::VERSION, crate::astro::setup::CITE, crate::astro::setup::CITE_LINK));
                            small_p(ui, &format!("Its files: {}", config::data_dir().display()));
                        });
                        ui.label(widgets::small("Specs and compatibility data are a starting point. Check the maker's website before buying."));
                        ui.add_space(64.0);
                    });
                });
            });
        });
    }

    /// Settings > Backup: your gear, groups and kits as one JSON file (3.x's backup format).
    fn export_backup(&mut self) -> String {
        let name = format!("flightroom-backup-{}.json", chrono::Local::now().format("%Y-%m-%d"));
        let text = serde_json::to_string_pretty(&self.gear.g.state).unwrap_or_default();
        #[cfg(any(windows, target_os = "macos"))]
        let path = rfd::FileDialog::new().set_file_name(&name).add_filter("Backup", &["json"]).save_file();
        #[cfg(not(any(windows, target_os = "macos")))]
        let path = std::env::var_os("FR4_SAVE_FILE").map(PathBuf::from);
        let _ = &name;
        match path {
            Some(p) => match std::fs::write(&p, text) {
                Ok(()) => "Backup saved.".into(),
                Err(e) => format!("Couldn't save the backup: {e}"),
            },
            None => String::new(),
        }
    }

    fn import_backup(&mut self) -> String {
        #[cfg(any(windows, target_os = "macos"))]
        let path = rfd::FileDialog::new().add_filter("Backup", &["json"]).pick_file();
        #[cfg(not(any(windows, target_os = "macos")))]
        let path = std::env::var_os("FR4_PICK_FILE").map(PathBuf::from);
        let Some(p) = path else { return String::new() };
        let data: Option<serde_json::Value> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok());
        match data {
            Some(serde_json::Value::Object(o)) if o.get("groups").is_some_and(|g| g.is_array()) => {
                for (k, v) in o {
                    self.gear.g.state[k] = v;
                }
                self.gear.g.rebuild();
                self.gear.g.save();
                "Backup restored.".into()
            }
            _ => "That file is not a Flightroom or GearCheck backup.".into(),
        }
    }
}

/// A card's title (3.x .section-title): 13 px, --text-2, 12 px under it.
fn sec_title(ui: &mut Ui, title: &str) {
    ui.label(egui::RichText::new(title).size(13.0).color(TEXT2));
    ui.add_space(12.0);
}

/// `.card .muted`: 14 px grey, 12 px under it.
fn muted_p(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).size(14.0).color(MUTED)).wrap());
    ui.add_space(12.0);
}

/// `.muted.small`.
fn small_p(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(widgets::small(text)).wrap());
    ui.add_space(12.0);
}

/// 3.x .update-row: what it is on the left, the control on the right.
fn update_row(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(36.0);
        left(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
    ui.add_space(12.0);
}

/// 3.x .toggle-row.big: a check box on a light band.
fn toggle_big(ui: &mut Ui, on: &mut bool, label: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.0), egui::Sense::click());
    ui.painter().rect_filled(r, egui::CornerRadius::same(R2), crate::widgets::PANEL2);
    let b = egui::Rect::from_center_size(egui::pos2(r.left() + 12.0 + 7.5, r.center().y), egui::vec2(15.0, 15.0));
    crate::widgets::paint_check(ui, b, *on, resp.hovered());
    ui.painter().text(egui::pos2(b.right() + 10.0, r.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), TEXT);
    ui.add_space(8.0);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        *on = !*on;
        return true;
    }
    false
}

fn fmt_bytes(b: u64) -> String {
    if b > 1_000_000_000 {
        format!("{:.1} GB", b as f64 / 1e9)
    } else {
        format!("{} MB", (b as f64 / 1e6).round())
    }
}

impl eframe::App for App {
    /// A downloaded update installs silently once the window has closed.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if MAC {
            self.control_click.apply(&mut raw.events);
        }
    }

    fn on_exit(&mut self) {
        self.astro.close();
        self.remember();
        self.updates.install(false);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        crate::startup::frame(&ctx);
        self.sh.images.poll(&ctx);
        self.track_window(&ctx);
        if self.resume_develop && self.tab == Tab::Cull {
            if self.cull.scanned() {
                self.resume_develop = false;
                if let Some(a) = self.cull.develop_list() {
                    self.sh.pending = Some(a);
                }
            }
        } else {
            self.resume_develop = false;
        }
        while let Ok(e) = self.sh.failed.try_recv() {
            self.sh.say(e);
        }
        self.layout_keys(&ctx);
        self.titlebar(ui);
        self.resize_edges(&ctx);
        let rail = self.rail();
        if rail || self.sh.cfg.sidebar {
            self.sidebar(ui);
        }
        if !rail {
            // The sidebar's handle (3.x PanelHandle side="left"), halfway down its edge.
            let r = ui.available_rect_before_wrap();
            let open = self.sh.cfg.sidebar;
            if widgets::panel_handle(ui, widgets::Side::Left, open, r.left(), r.y_range(), if open { "Hide sidebar (F7)" } else { "Show sidebar (F7)" }) {
                self.sh.cfg.sidebar = !open;
                self.sh.cfg.save();
            }
        }
        self.astro.poll(&ctx, &mut self.sh);
        match self.tab {
            Tab::Home => self.home(ui),
            Tab::Library => {
                if let Some(a) = self.library.ui(ui, &mut self.sh) {
                    self.sh.pending = Some(a);
                }
            }
            Tab::Cull => self.cull.ui(ui, &mut self.sh),
            Tab::Develop => self.develop.ui(ui, &mut self.sh),
            Tab::Astro => self.astro.ui(ui, &mut self.sh),
            Tab::Settings => self.settings(ui),
            Tab::Gear => {
                self.gear.ui(ui);
                if let Some(t) = self.gear.toast.take() {
                    self.sh.say(t);
                }
            }
        }
        if let Some(t) = self.away.filter(|_| self.tab != Tab::Develop) {
            let left = RELEASE_AFTER.saturating_sub(t.elapsed());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
            } else if self.develop.release() {
                self.away = None;
            } else {
                self.away = Some(std::time::Instant::now() - RELEASE_AFTER + std::time::Duration::from_secs(10));
            }
        }
        if let Some(t) = self.astro_away {
            let left = RELEASE_AFTER.saturating_sub(t.elapsed());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
            } else if self.astro.release() {
                self.astro_away = None;
            } else {
                self.astro_away = Some(std::time::Instant::now() - RELEASE_AFTER + std::time::Duration::from_secs(10));
            }
        }
        match self.sh.pending.take() {
            Some(Action::Astro(files)) => {
                self.switch(Tab::Astro);
                self.astro.take(&ctx, &mut self.sh, files);
            }
            Some(Action::Cull { folder, id }) => {
                self.link.for_cull = None;
                self.switch(Tab::Cull);
                self.cull.open(&mut self.sh, &folder, Some(&id));
                // One photo opened from the Library: the Library stays as it was.
                if !id.is_empty() {
                    self.link.cull = self.cull.folder.clone();
                }
            }
            Some(Action::Develop { list, at }) => {
                self.develop.show(&mut self.sh, &ctx, list, at);
                self.switch(Tab::Develop);
            }
            None => {}
        }
        self.sync_folders();
        if self.tab != Tab::Library {
            self.library.poll(&ctx, &mut self.sh);
        }
        for (id, n) in std::mem::take(&mut self.sh.rated) {
            self.library.rated(&id, n);
        }
        // Auto-rate keeps going on the other tabs.
        if self.tab != Tab::Cull {
            self.cull.poll(&mut self.sh);
        }
        crate::notify::show(&ctx, self.sh.cfg.ai_notify, std::mem::take(&mut self.sh.done));
        if let Some((text, at)) = &self.sh.toast {
            let t = at.elapsed().as_secs_f32();
            if t > 3.5 {
                self.sh.toast = None;
            } else {
                let alpha = ((3.5 - t) / 0.3).clamp(0.0, 1.0);
                let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("toast"));
                let painter_ui = Ui::new(
                    ctx.clone(),
                    egui::Id::unique("toast-ui"),
                    egui::UiBuilder::new()
                        .layer_id(layer)
                        .max_rect(ctx.content_rect()),
                );
                widgets::toast(
                    &painter_ui,
                    ctx.content_rect().shrink2(egui::vec2(0.0, 112.0)),
                    text,
                    alpha,
                );
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
    }
}

/// Asks for a folder (Windows' own folder picker).
pub fn pick_folder() -> Option<String> {
    pick_folder_titled("Choose a folder of photos")
}

pub fn pick_folder_titled(title: &str) -> Option<String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        rfd::FileDialog::new()
            .set_title(title)
            .pick_folder()
            .map(|p| p.to_string_lossy().to_string())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = title;
        std::env::var("FR4_PICK").ok()
    }
}

/// Pictures of the window, drawn without a screen:
/// FR4_HOME=<empty dir> FR4_SHOOT=<folder of photos> FR4_SHOTS=<out dir> cargo test --release -p flightroom-app shots -- --ignored
#[cfg(test)]
mod shots {
    use super::*;

    fn rss_mb() -> u64 {
        #[cfg(target_os = "macos")]
        return crate::native::memory_mb();
        #[cfg(not(target_os = "macos"))]
        rss_mb_linux()
    }

    #[cfg(not(target_os = "macos"))]
    fn rss_mb_linux() -> u64 {
        #[cfg(target_os = "linux")]
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // Memory freed but kept by the allocator doesn't count.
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

    fn settle(h: &mut egui_kittest::Harness<'_, App>) {
        for _ in 0..80 {
            h.step();
            std::thread::sleep(Duration::from_millis(60));
        }
    }

    fn brief(h: &mut egui_kittest::Harness<'_, App>) {
        for _ in 0..25 {
            h.step();
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    /// Waits (a minute at most) until the document has this many layers and they're drawn.
    fn placed(h: &mut egui_kittest::Harness<'_, App>, n: usize) {
        let mut said = String::new();
        for _ in 0..60 {
            brief(h);
            if let Some((t, _)) = &h.state().sh.toast {
                if *t != said {
                    said.clone_from(t);
                    eprintln!("toast: {said}");
                }
            }
            if h.state().develop.layer_names().len() >= n && h.state().develop.placing_now() == 0 {
                break;
            }
        }
        eprintln!("placed: {:?} {:?}", h.state().develop.layer_names(), h.state().sh.toast.as_ref().map(|t| t.0.clone()));
        brief(h);
    }

    fn save(h: &mut egui_kittest::Harness<'_, App>, name: &str) {
        let out = std::env::var("FR4_SHOTS").unwrap();
        h.render()
            .unwrap()
            .save(format!("{out}/{name}.png"))
            .unwrap();
    }

    /// Library and Culling open the same folder: FR4_HOME FR4_SHOOT (a folder with
    /// subfolders a and b of photos, and a folder c of photos beside it) FR4_SHOTS.
    #[test]
    #[ignore]
    fn folder_link_shots() {
        use crate::library_view::same_folder;
        use flightroom_core::catalog::Source;
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let sub = |s: &str| std::path::Path::new(&shoot).join(s).to_string_lossy().to_string();
        let c = std::path::Path::new(&shoot).parent().unwrap().join("c").to_string_lossy().to_string();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        let lib_folder = |h: &egui_kittest::Harness<'_, App>| match &h.state().sh.cfg.library.source {
            Source::Folder(p) => p.clone(),
            _ => String::new(),
        };
        // Added in the Library: shown there, and Culling opens it when it's shown.
        {
            let app = h.state_mut();
            app.switch(Tab::Library);
            app.library.add_folder(&mut app.sh, shoot.clone());
        }
        settle(&mut h);
        assert!(same_folder(&lib_folder(&h), &shoot), "library shows the added folder");
        // Picked in the Library (a subfolder) -> Culling.
        {
            let app = h.state_mut();
            app.library.show_folder(&mut app.sh, &sub("a"));
        }
        settle(&mut h);
        save(&mut h, "link-library-a");
        assert!(h.state().cull.folder.is_none(), "Culling waits until it's shown");
        h.state_mut().switch(Tab::Cull);
        settle(&mut h);
        assert!(same_folder(h.state().cull.folder.as_deref().unwrap(), &sub("a")), "Culling opened a");
        save(&mut h, "link-cull-a");
        // Opened in Culling -> the Library.
        {
            let app = h.state_mut();
            app.cull.open(&mut app.sh, &sub("b"), None);
        }
        settle(&mut h);
        assert!(same_folder(&lib_folder(&h), &sub("b")), "library follows to b");
        h.state_mut().switch(Tab::Library);
        settle(&mut h);
        save(&mut h, "link-library-b");
        h.state_mut().switch(Tab::Cull);
        settle(&mut h);
        assert!(same_folder(h.state().cull.folder.as_deref().unwrap(), &sub("b")), "Culling stays on b");
        // A folder the Library doesn't have yet is added.
        {
            let app = h.state_mut();
            app.cull.open(&mut app.sh, &c, None);
        }
        for _ in 0..5 {
            settle(&mut h);
        }
        assert!(same_folder(&lib_folder(&h), &c), "library added c");
        h.state_mut().switch(Tab::Library);
        settle(&mut h);
        assert!(same_folder(h.state().cull.folder.as_deref().unwrap(), &c), "Culling stays on c");
        save(&mut h, "link-library-c");
    }

    /// Culling's auto-rate: FR4_HOME FR4_AI FR4_SHOOT (a folder of photos) FR4_SHOTS.
    #[test]
    #[ignore]
    fn autorate_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1440.0, 900.0))
            .with_accessibility_check(false)
            .wgpu()
            .build_eframe(|cc| App::new(cc));
        {
            let app = h.state_mut();
            app.tab = Tab::Cull;
            app.cull.open(&mut app.sh, &shoot, None);
            app.cull.ar.reset();
            app.cull.ar.dialog = true;
        }
        settle(&mut h);
        save(&mut h, "autorate-intro");
        {
            let ctx = h.ctx.clone();
            let app = h.state_mut();
            app.cull.test_auto(&ctx, &mut app.sh, None, true);
        }
        settle(&mut h);
        save(&mut h, "autorate-running");
        for _ in 0..200 {
            settle(&mut h);
            if !h.state().cull.ar.running() {
                break;
            }
        }
        settle(&mut h);
        save(&mut h, "autorate-done");
        h.state_mut().cull.ar.dialog = false;
        settle(&mut h);
        save(&mut h, "cull-suggestion");
        {
            let ctx = h.ctx.clone();
            let app = h.state_mut();
            app.cull.test_auto(&ctx, &mut app.sh, Some("sort"), false);
        }
        settle(&mut h);
        save(&mut h, "cull-by-subject");
    }

    /// Nothing redraws by itself once a page has settled (FR4_HOME FR4_SHOOT = a folder of photos).
    #[test]
    #[ignore]
    fn idle() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1440.0, 900.0))
            .with_accessibility_check(false)
            .wgpu()
            .build_eframe(|cc| App::new(cc));
        let mut bad = Vec::new();
        let mut check = |h: &mut egui_kittest::Harness<'_, App>, page: &str| {
            settle(h);
            h.step();
            let d = h.output().viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
            let causes = h.ctx.repaint_causes();
            println!("{page}: next redraw in {d:?} {causes:?}, RAM {} MB, GPU pictures {} MB", rss_mb(), h.state().sh.images.gpu_bytes() / 1_000_000);
            if d < Duration::from_secs(2) {
                bad.push(format!("{page}: {d:?} {causes:?}"));
            }
        };
        check(&mut h, "library");
        h.state_mut().switch(Tab::Cull);
        check(&mut h, "cull-home");
        {
            let app = h.state_mut();
            app.cull.open(&mut app.sh, &shoot, None);
        }
        check(&mut h, "cull");
        h.key_press(egui::Key::D);
        check(&mut h, "develop");
        // FR4_STACK (with FR4_SIRIL): a stack open in Astro too.
        h.state_mut().switch(Tab::Astro);
        check(&mut h, "astro-empty");
        if let Ok(p) = std::env::var("FR4_STACK") {
            let ctx = h.ctx.clone();
            let app = h.state_mut();
            app.astro.take(&ctx, &mut app.sh, vec![p.into()]);
            while h.state().astro.test_busy() {
                h.step();
                std::thread::sleep(Duration::from_millis(30));
            }
            check(&mut h, "astro");
        }
        h.state_mut().switch(Tab::Develop);
        // Going through the photos many times must not keep growing.
        for round in 0..std::env::var("FR4_ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(4) {
            for k in [egui::Key::ArrowRight, egui::Key::ArrowRight, egui::Key::ArrowLeft, egui::Key::ArrowLeft] {
                h.key_press(k);
                for _ in 0..25 {
                    h.step();
                    std::thread::sleep(Duration::from_millis(60));
                    // As the real window: what each frame changed goes to the graphics card.
                    let _ = h.render();
                }
            }
            println!("develop round {round}: RAM {} MB, egui textures {}, threads {}", rss_mb(), h.ctx.tex_manager().read().allocated().count(), std::fs::read_dir("/proc/self/task").map_or(0, |d| d.count()));
        }
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::E);
        check(&mut h, "retouch");
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::E);
        h.state_mut().switch(Tab::Gear);
        check(&mut h, "gear");
        assert!(h.state_mut().develop.release());
        check(&mut h, "gear, Develop let go");
        h.state_mut().switch(Tab::Develop);
        check(&mut h, "develop again");
        assert!(h.state().develop.has_open(), "the photo opens again");
        h.state_mut().switch(Tab::Gear);
        h.state_mut().switch(Tab::Settings);
        check(&mut h, "settings");
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// A photo that's still downloading (OneDrive) doesn't hold up the others. Its download is
    /// played by a library that makes opening a file wait while "<file>.online-only" exists:
    /// LD_PRELOAD=hold.so FR4_HOME=<empty> FR4_SHOOT=<A and E* online only> FR4_SHOTS=<out>
    #[test]
    #[ignore]
    fn cloud_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        {
            let app = h.state_mut();
            app.switch(Tab::Cull);
            app.cull.open(&mut app.sh, &shoot, None);
        }
        settle(&mut h);
        save(&mut h, "cloud-cull");
        h.key_press(egui::Key::D);
        brief(&mut h);
        assert!(!h.state().develop.has_open(), "the first photo is still online");
        save(&mut h, "cloud-waiting");
        for want in ["B_", "C_", "D_"] {
            h.key_press(egui::Key::ArrowRight);
            let t = std::time::Instant::now();
            loop {
                h.step();
                let d = &h.state().develop;
                if d.has_open() && d.current_id().is_some_and(|i| i.contains(want)) {
                    break;
                }
                assert!(t.elapsed() < Duration::from_secs(20), "{want} never opened");
                std::thread::sleep(Duration::from_millis(20));
            }
            eprintln!("{want} opened after {:?}", t.elapsed());
        }
        settle(&mut h);
        save(&mut h, "cloud-other");
        // The downloads finish: the first photo opens and the thumbnails come.
        for e in std::fs::read_dir(&shoot).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "online-only")) {
            std::fs::remove_file(e.path()).unwrap();
        }
        for _ in 0..3 {
            h.key_press(egui::Key::ArrowLeft);
            h.step();
        }
        settle(&mut h);
        settle(&mut h);
        assert!(h.state().develop.has_open());
        save(&mut h, "cloud-after");
    }

    /// The Astro tab, from stacking to export: FR4_HOME=<empty> FR4_SIRIL=<siril-cli>
    /// FR4_SKY=<folder with lights, darks, flats, biases> FR4_SHOTS=<out>, and FR4_RAW=<any RAW>.
    #[test]
    #[ignore]
    fn astro_shots() {
        let sky = PathBuf::from(std::env::var("FR4_SKY").unwrap());
        let list = |d: &str| std::fs::read_dir(sky.join(d)).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_file()).collect::<Vec<_>>();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        /// Until the workers have nothing left to do.
        fn done(h: &mut egui_kittest::Harness<'_, App>, secs: u64) {
            let t = std::time::Instant::now();
            brief(h);
            while h.state().astro.test_busy() {
                h.step();
                std::thread::sleep(Duration::from_millis(30));
                assert!(t.elapsed() < Duration::from_secs(secs), "still busy");
            }
            brief(h);
            if let Some(t) = &h.state().sh.toast {
                eprintln!("toast: {}", t.0);
            }
        }
        let ctx = h.ctx.clone();
        h.state_mut().switch(Tab::Astro);
        brief(&mut h);
        save(&mut h, "astro-0-empty");
        {
            let app = h.state_mut();
            app.astro.take(&ctx, &mut app.sh, list("lights"));
            app.astro.test_frames(list("darks"), list("flats"), list("biases"));
        }
        brief(&mut h);
        save(&mut h, "astro-1-stack");
        h.state_mut().astro.test_window("more", true);
        brief(&mut h);
        save(&mut h, "astro-1-stack-more");
        h.state_mut().astro.test_stack(&ctx);
        for _ in 0..40 {
            h.step();
            std::thread::sleep(Duration::from_millis(100));
        }
        save(&mut h, "astro-2-stacking");
        done(&mut h, 120);
        assert!(h.state().astro.test_open().is_some(), "the stack is open");
        h.state_mut().sh.toast = None;
        brief(&mut h);
        save(&mut h, "astro-3-auto");
        // The nebula sliders and a brush, by hand.
        let t = std::time::Instant::now();
        let p = |x: f32, y: f32| egui::pos2(56.0 + x * (1440.0 - 56.0 - 316.0), 96.0 + y * (900.0 - 96.0));
        let line = |a: f32, b: f32, c: f32, d: f32| (0..=12).map(|i| p(a + (c - a) * i as f32 / 12.0, b + (d - b) * i as f32 / 12.0)).map(|q| (q.x, q.y)).collect::<Vec<_>>();
        h.state_mut().astro.test_tool(flightroom_astro::nebula::Tool::Blue);
        drag_on(&mut h, &line(0.50, 0.35, 0.60, 0.55), Default::default());
        h.state_mut().astro.test_tool(flightroom_astro::nebula::Tool::Gold);
        drag_on(&mut h, &line(0.66, 0.40, 0.70, 0.60), Default::default());
        done(&mut h, 20);
        eprintln!("two strokes in {:?}", t.elapsed());
        assert_eq!(h.state().astro.test_strokes(), 2);
        save(&mut h, "astro-4-brush");
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        done(&mut h, 20);
        assert_eq!(h.state().astro.test_strokes(), 1, "undo takes back one stroke");
        h.key_press(egui::Key::Backslash);
        done(&mut h, 20);
        save(&mut h, "astro-5-before");
        h.key_press(egui::Key::Backslash);
        brief(&mut h);
        h.state_mut().sh.cfg.astro_open = ["background", "color", "detail", "stretch", "nebula", "stars", "finish"].map(String::from).to_vec();
        h.state_mut().astro.test_stars();
        done(&mut h, 60);
        save(&mut h, "astro-6-panel");
        h.state_mut().astro.test_window("guide", true);
        h.state_mut().astro.test_tools();
        h.state_mut().sh.cfg.astro_open = ["stretch", "finish"].map(String::from).to_vec();
        done(&mut h, 60);
        save(&mut h, "astro-6-guide");
        h.state_mut().astro.test_window("guide", false);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        done(&mut h, 60);
        // Zoomed in: full size comes once the edits settle.
        h.key_press(egui::Key::Escape);
        brief(&mut h);
        h.hover_at(p(0.4, 0.5));
        h.step();
        h.event(egui::Event::PointerButton { pos: p(0.4, 0.5), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.step();
        h.event(egui::Event::PointerButton { pos: p(0.4, 0.5), button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
        for _ in 0..30 {
            h.step();
            std::thread::sleep(Duration::from_millis(50));
        }
        save(&mut h, "astro-7-zoom-first");
        done(&mut h, 120);
        save(&mut h, "astro-7-zoom");
        for w in ["export", "credits"] {
            h.state_mut().astro.test_window(w, true);
            brief(&mut h);
            save(&mut h, &format!("astro-w-{w}"));
            h.state_mut().astro.test_window(w, false);
        }
        // Export, then a RAW straight from a camera.
        for q in [None, Some(95)] {
            let app = h.state_mut();
            app.astro.test_export(&mut app.sh, q);
            done(&mut h, 120);
        }
        let out: Vec<PathBuf> = std::fs::read_dir(sky.join("lights/Flightroom Astro")).unwrap().map(|e| e.unwrap().path()).collect();
        eprintln!("{out:?}");
        assert!([".fit", ".tif", ".jpg"].iter().all(|x| out.iter().any(|p| p.to_string_lossy().ends_with(x))));
        println!("RAM {} MB", rss_mb());
        if let Ok(raw) = std::env::var("FR4_RAW") {
            {
                let app = h.state_mut();
                app.astro.take(&ctx, &mut app.sh, vec![raw.into()]);
            }
            done(&mut h, 60);
            save(&mut h, "astro-8-raw");
        }
        // The first photo again: its edits are still there.
        let fit = out.iter().find(|p| p.extension().is_some_and(|x| x == "fit")).unwrap().clone();
        {
            let app = h.state_mut();
            app.astro.take(&ctx, &mut app.sh, vec![fit]);
        }
        done(&mut h, 60);
        assert_eq!(h.state().astro.test_strokes(), 1, "edits are kept");
        h.state_mut().switch(Tab::Home);
        brief(&mut h);
        save(&mut h, "astro-9-sidebar");
        assert!(h.state_mut().astro.release());
        h.state_mut().astro.close();
        let work = config::data_dir().join("siril/work");
        assert_eq!(std::fs::read_dir(work).map_or(0, |d| d.count()), 0, "Siril's folder is gone");
    }

    /// The Astro tab before Siril is here: FR4_HOME=<empty> FR4_SIRIL="" FR4_SHOTS=<out>.
    #[test]
    #[ignore]
    fn astro_first() {
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1100.0, 720.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        h.state_mut().switch(Tab::Astro);
        brief(&mut h);
        save(&mut h, "astro-first");
        h.state_mut().astro.test_window("guide", true);
        brief(&mut h);
        save(&mut h, "astro-first-guide");
    }

    /// Crop: a drag inside moves the photo behind the frame; a corner is caught from just
    /// outside it and held past the photo's edge.
    #[test]
    #[ignore]
    fn crop_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        {
            let app = h.state_mut();
            app.switch(Tab::Cull);
            app.cull.open(&mut app.sh, &shoot, None);
        }
        settle(&mut h);
        h.key_press(egui::Key::D);
        settle(&mut h);
        h.key_press(egui::Key::R);
        brief(&mut h);
        let mut slow = Duration::ZERO;
        let mut drag = |h: &mut egui_kittest::Harness<'_, App>, from: egui::Pos2, by: egui::Vec2, name: &str| {
            let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            h.event(egui::Event::PointerMoved(from));
            h.step();
            h.event(button(from, true));
            h.step();
            for i in 1..=30 {
                h.event(egui::Event::PointerMoved(from + by * (i as f32 / 30.0)));
                let t = std::time::Instant::now();
                h.step();
                slow = slow.max(t.elapsed());
            }
            save(h, &format!("{name}-held"));
            h.event(button(from + by, false));
            brief(h);
            save(h, name);
        };
        let crop = |h: &egui_kittest::Harness<'_, App>| h.state().develop.test_crop();
        save(&mut h, "crop-start");
        let bx = h.state().develop.crop_box.unwrap();
        drag(&mut h, bx.left_top() + egui::vec2(-9.0, -7.0), egui::vec2(260.0, 190.0), "crop-corner");
        let (a, at) = (crop(&h), h.state().develop.crop_box.unwrap());
        drag(&mut h, at.center(), egui::vec2(120.0, 70.0), "crop-move");
        let (b, now) = (crop(&h), h.state().develop.crop_box.unwrap());
        assert!((now.center() - at.center()).length() < 1.5, "the frame stayed: {at:?} {now:?}");
        assert!(b.left < a.left - 0.02 && b.top < a.top - 0.02, "the crop went the other way: {a:?} {b:?}");
        // Far past the photo's right edge, and a little down.
        drag(&mut h, now.right_bottom() + egui::vec2(8.0, 8.0), egui::vec2(700.0, 60.0), "crop-past-edge");
        let c = crop(&h);
        assert!(c.right > b.right && c.bottom > b.bottom && c.right <= 1.0001 && c.bottom <= 1.0001, "{c:?}");
        eprintln!("slowest frame while dragging {slow:?}\n{a:?}\n{b:?}\n{c:?}");
    }


    /// The main pages at 3.x's rig size, to set beside 3.x's (FR4_HOME FR4_SHOOT = a folder of photos, FR4_SHOTS).
    /// FR4_ONLY=develop,cull... takes only those.
    #[test]
    #[ignore]
    fn audit_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let only = std::env::var("FR4_ONLY").ok();
        let want = |n: &str| only.as_ref().is_none_or(|o| o.split(',').any(|x| n.starts_with(x)));
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1600.0, 1000.0))
            .with_accessibility_check(false)
            .wgpu()
            .build_eframe(|cc| App::new(cc));
        let quick = |h: &mut egui_kittest::Harness<'_, App>| {
            for _ in 0..12 {
                h.step();
                std::thread::sleep(Duration::from_millis(40));
            }
        };
        quick(&mut h);
        if want("home") {
            save(&mut h, "home");
        }
        if want("settings") {
            h.state_mut().switch(Tab::Settings);
            quick(&mut h);
            save(&mut h, "settings");
        }
        if want("gear") {
            h.state_mut().gear.go(crate::gearui::Page::Mine);
            h.state_mut().switch(Tab::Gear);
            quick(&mut h);
            save(&mut h, "gear");
        }
        if want("library") {
            h.state_mut().switch(Tab::Library);
            settle(&mut h);
            save(&mut h, "library");
        }
        {
            let app = h.state_mut();
            app.switch(Tab::Cull);
            app.cull.open(&mut app.sh, &shoot, None);
        }
        if want("cull") {
            settle(&mut h);
            save(&mut h, "cull");
            if want("cull-wheel") {
                // The wheel over the filmstrip scrolls it sideways.
                h.event(egui::Event::PointerMoved(egui::pos2(700.0, 940.0)));
                for _ in 0..6 {
                    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, -1.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Wheel });
                    h.step();
                }
                settle(&mut h);
                save(&mut h, "cull-wheel");
            }
        }
        if want("develop") || want("retouch") || want("crop") {
            h.key_press(egui::Key::ArrowRight);
            h.key_press(egui::Key::D);
            for _ in 0..5 {
                settle(&mut h);
            }
            save(&mut h, "develop");
            if want("develop-strip") {
                // The wheel over the filmstrip, then a click on a photo in it.
                h.event(egui::Event::PointerMoved(egui::pos2(700.0, 944.0)));
                for _ in 0..8 {
                    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, -1.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Wheel });
                    h.step();
                }
                for _ in 0..10 {
                    h.step();
                    std::thread::sleep(Duration::from_millis(30));
                }
                eprintln!("STRIP click");
                let at = egui::pos2(500.0, 944.0);
                h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
                h.step();
                h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
                for _ in 0..60 {
                    h.step();
                    std::thread::sleep(Duration::from_millis(30));
                }
                save(&mut h, "develop-strip");
            }
            if want("develop-scroll") {
                h.event(egui::Event::PointerMoved(egui::pos2(1450.0, 700.0)));
                for _ in 0..8 {
                    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -80.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Wheel });
                    h.step();
                }
                quick(&mut h);
                save(&mut h, "develop-scroll");
            }
            if want("develop-mask") {
                // Create new mask: its menu, then Linear gradient.
                let click = |h: &mut egui_kittest::Harness<'_, App>, at: egui::Pos2| {
                    h.event(egui::Event::PointerMoved(at));
                    h.step();
                    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
                    h.step();
                    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
                    h.step();
                };
                let drag = |h: &mut egui_kittest::Harness<'_, App>, pts: &[egui::Pos2]| {
                    h.event(egui::Event::PointerMoved(pts[0]));
                    h.step();
                    h.event(egui::Event::PointerButton { pos: pts[0], button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
                    h.step();
                    for q in &pts[1..] {
                        h.event(egui::Event::PointerMoved(*q));
                        h.step();
                    }
                    let end = *pts.last().unwrap();
                    h.event(egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
                    h.step();
                };
                {
                    let o = &mut h.state_mut().develop.mk.opts;
                    for k in ["tone", "color", "point", "curve", "effects", "detail"] {
                        o.open.insert(k.into(), true);
                    }
                }
                click(&mut h, egui::pos2(179.0, 366.0));
                quick(&mut h);
                save(&mut h, "mask-menu");
                h.key_press(egui::Key::Escape);
                quick(&mut h);
                // M: a linear gradient, drawn by dragging on the photo.
                h.key_press(egui::Key::M);
                quick(&mut h);
                h.event(egui::Event::PointerMoved(egui::pos2(1450.0, 500.0)));
                for _ in 0..20 {
                    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 200.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Wheel });
                    h.step();
                }
                quick(&mut h);
                save(&mut h, "mask-panel");
                let line: Vec<egui::Pos2> = (0..=8).map(|i| egui::pos2(800.0, 300.0 + i as f32 * 40.0)).collect();
                drag(&mut h, &line);
                settle(&mut h);
                save(&mut h, "mask-linear");
                // A drag off the handles leaves the placed gradient alone.
                let away: Vec<egui::Pos2> = (0..=6).map(|i| egui::pos2(500.0 + i as f32 * 30.0, 650.0)).collect();
                drag(&mut h, &away);
                settle(&mut h);
                save(&mut h, "mask-linear-kept");
                // Shift+M: a radial, drawn, then turned by its top dot.
                h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::M);
                quick(&mut h);
                let out: Vec<egui::Pos2> = (0..=6).map(|i| egui::pos2(800.0 + i as f32 * 30.0, 500.0 + i as f32 * 16.0)).collect();
                drag(&mut h, &out);
                settle(&mut h);
                save(&mut h, "mask-radial");
                let turn: Vec<egui::Pos2> = (0..=6).map(|i| egui::pos2(800.0 + i as f32 * 15.0, 374.0 + i as f32 * 6.0)).collect();
                drag(&mut h, &turn);
                settle(&mut h);
                save(&mut h, "mask-radial-turn");
                // K: a brush; a stroke across the photo, the cursor left over it.
                h.key_press(egui::Key::K);
                quick(&mut h);
                let stroke: Vec<egui::Pos2> = (0..=12).map(|i| egui::pos2(600.0 + i as f32 * 30.0, 500.0 + (i as f32 * 0.6).sin() * 60.0)).collect();
                drag(&mut h, &stroke);
                h.event(egui::Event::PointerMoved(egui::pos2(760.0, 640.0)));
                settle(&mut h);
                save(&mut h, "mask-brush");
                // The selected mask's Add: its menu of tools.
                click(&mut h, egui::pos2(116.0, 527.0));
                quick(&mut h);
                save(&mut h, "mask-addmenu");
                h.key_press(egui::Key::Escape);
                quick(&mut h);
                // A strong edit: the filmstrip's thumbnail shows it once saved.
                h.state_mut().develop.change(|s| s.set("exposure", -2.5), true);
                for _ in 0..6 {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    settle(&mut h);
                }
                save(&mut h, "strip-developed");
                // The right panel scrolled down to the sections.
                h.event(egui::Event::PointerMoved(egui::pos2(1450.0, 700.0)));
                for _ in 0..6 {
                    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -120.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Wheel });
                    h.step();
                }
                quick(&mut h);
                save(&mut h, "mask-sections");
                for _ in 0..8 {
                    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -120.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Wheel });
                    h.step();
                }
                quick(&mut h);
                save(&mut h, "mask-sections2");
            }
            if want("develop-curve") {
                // Tone curve (point mode) and Color grading open, the rest closed.
                {
                    let app = h.state_mut();
                    app.sh.cfg.dev_open = vec!["curve".into(), "grading".into(), "-mood".into()];
                    app.sh.cfg.curve_mode = "curve".into();
                    app.develop.curve_mode = "curve".into();
                }
                h.event(egui::Event::PointerMoved(egui::pos2(1450.0, 700.0)));
                for _ in 0..1 {
                    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -80.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Wheel });
                    h.step();
                }
                quick(&mut h);
                save(&mut h, "develop-curve");
            }
            // Crop & straighten (R), the ratio turned (X), then the wheel zoom and the photo's menu.
            if want("crop") {
                h.event(egui::Event::PointerMoved(egui::pos2(800.0, 450.0)));
                h.key_press(egui::Key::R);
                settle(&mut h);
                save(&mut h, "crop");
                // The top-left handle pulled in: the photo's ratio is kept.
                let press = |h: &mut egui_kittest::Harness<'_, App>, at: egui::Pos2, down: bool| {
                    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: down, modifiers: egui::Modifiers::NONE });
                    h.step();
                };
                h.event(egui::Event::PointerMoved(egui::pos2(548.0, 124.0)));
                h.step();
                press(&mut h, egui::pos2(548.0, 124.0), true);
                for i in 1..=8 {
                    h.event(egui::Event::PointerMoved(egui::pos2(548.0 + i as f32 * 12.0, 124.0 + i as f32 * 12.0)));
                    h.step();
                }
                press(&mut h, egui::pos2(644.0, 220.0), false);
                settle(&mut h);
                save(&mut h, "crop-drag");
                h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
                h.key_press(egui::Key::X);
                settle(&mut h);
                save(&mut h, "crop-x");
                h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
                h.key_press(egui::Key::Enter);
                settle(&mut h);
                h.event(egui::Event::PointerMoved(egui::pos2(760.0, 450.0)));
                for _ in 0..4 {
                    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 1.0), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Wheel });
                    h.step();
                }
                settle(&mut h);
                save(&mut h, "zoom");
                h.key_press(egui::Key::J);
                settle(&mut h);
                save(&mut h, "clip");
                h.key_press(egui::Key::J);
                h.key_press(egui::Key::Escape);
                quick(&mut h);
                h.event(egui::Event::PointerButton { pos: egui::pos2(760.0, 450.0), button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE });
                h.event(egui::Event::PointerButton { pos: egui::pos2(760.0, 450.0), button: egui::PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE });
                quick(&mut h);
                save(&mut h, "menu");
                h.key_press(egui::Key::Escape);
                quick(&mut h);
            }
            if want("retouch") {
                h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::E);
                settle(&mut h);
                save(&mut h, "retouch");
            }
        }
    }

    #[test]
    #[ignore]
    fn shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let photos = Photos::new(config::data_dir().join("thumbs"));
        let mut d = flightroom_core::catalog::Data::default();
        flightroom_core::catalog::index(
            &photos,
            &mut d,
            &[shoot.clone()],
            Some(true),
            |_, _, _| {},
        )
        .unwrap();
        flightroom_core::catalog::write(&config::catalog_file(), &d).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1440.0, 900.0))
            .with_accessibility_check(false)
            .wgpu()
            .build_eframe(|cc| App::new(cc));
        settle(&mut h);
        save(&mut h, "library");
        h.key_press(egui::Key::ArrowRight);
        settle(&mut h);
        save(&mut h, "library-selected");
        h.state_mut().tab = Tab::Cull;
        settle(&mut h);
        save(&mut h, "cull-home");
        let first = std::fs::read_dir(&shoot)
            .unwrap()
            .flatten()
            .find(|e| e.path().is_dir())
            .unwrap()
            .path();
        {
            let app = h.state_mut();
            app.cull.open(&mut app.sh, &first.to_string_lossy(), None);
        }
        settle(&mut h);
        save(&mut h, "cull");
        h.key_press(egui::Key::Num3);
        h.key_press(egui::Key::ArrowRight);
        settle(&mut h);
        save(&mut h, "cull-rated");
        h.key_press(egui::Key::Space);
        settle(&mut h);
        settle(&mut h);
        save(&mut h, "cull-zoom");
        h.key_press(egui::Key::Space);
        h.key_press(egui::Key::End);
        h.key_press(egui::Key::D);
        for _ in 0..6 {
            settle(&mut h);
        }
        save(&mut h, "develop");
        h.state_mut().develop.change(
            |s| {
                s.set("exposure", 0.7);
                s.set("contrast", 25.0);
                s.set("vibrance", 30.0);
                s.look = "fr:warm-film".into();
                s.set("lookAmount", 70.0);
            },
            true,
        );
        for _ in 0..3 {
            settle(&mut h);
        }
        save(&mut h, "develop-edited");
        h.state_mut().develop.test_copy(0);
        settle(&mut h);
        save(&mut h, "develop-copy");
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        h.state_mut().develop.test_copy(1);
        for _ in 0..3 {
            settle(&mut h);
        }
        save(&mut h, "develop-pasted");

        h.key_press(egui::Key::Space);
        for _ in 0..4 {
            settle(&mut h);
        }
        save(&mut h, "develop-zoom");
        h.key_press(egui::Key::Space);
        h.state_mut()
            .develop
            .test_mask(std::env::var("FR4_AI").is_ok().then_some("subject"));
        for _ in 0..8 {
            settle(&mut h);
        }
        save(&mut h, "develop-masks");
        h.state_mut().develop.test_mask(None);
        h.key_press(egui::Key::ArrowLeft);
        for _ in 0..3 {
            settle(&mut h);
        }
        h.state_mut().switch(Tab::Settings);
        settle(&mut h);
        save(&mut h, "settings");
    }

    fn drag_on(h: &mut egui_kittest::Harness<'_, App>, pts: &[(f32, f32)], m: egui::Modifiers) {
        let at = |&(x, y): &(f32, f32)| egui::pos2(x, y);
        h.event(egui::Event::ModifiersChanged(m));
        h.event(egui::Event::PointerMoved(at(&pts[0])));
        h.step();
        h.event(egui::Event::PointerButton { pos: at(&pts[0]), button: egui::PointerButton::Primary, pressed: true, modifiers: m });
        h.step();
        for p in &pts[1..] {
            h.event(egui::Event::PointerMoved(at(p)));
            h.step();
        }
        h.event(egui::Event::PointerButton { pos: at(pts.last().unwrap()), button: egui::PointerButton::Primary, pressed: false, modifiers: m });
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.step();
    }

    /// Gear pages: FR4_HOME (empty: starts with the built-in kits) FR4_SHOTS.
    #[test]
    #[ignore]
    fn gear_shots() {
        use crate::gearui::Page;
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1440.0, 900.0))
            .with_accessibility_check(false)
            .wgpu()
            .build_eframe(|cc| App::new(cc));
        let show = |h: &mut egui_kittest::Harness<'_, App>, p: Page, name: &str| {
            h.state_mut().gear.go(p);
            h.state_mut().switch(Tab::Gear);
            for _ in 0..6 {
                h.step();
            }
            save(h, name);
        };
        show(&mut h, Page::Mine, "gear-mine");
        show(&mut h, Page::Catalog, "gear-catalog");
        show(&mut h, Page::News, "gear-news");
        let gid = h.state().gear.g.groups()[0]["id"].as_str().unwrap().to_string();
        let kid = h.state().gear.g.groups()[0]["presets"][0]["id"].as_str().unwrap().to_string();
        show(&mut h, Page::Group(gid.clone()), "gear-group");
        show(&mut h, Page::Kit(gid, kid), "gear-kit");
        h.state_mut().gear.go(Page::Catalog);
        h.state_mut().gear.open_detail("nikon-z7ii");
        // The panel slides in.
        for _ in 0..10 {
            h.step();
            std::thread::sleep(Duration::from_millis(60));
        }
        save(&mut h, "gear-detail");
        h.state_mut().switch(Tab::Settings);
        for _ in 0..3 {
            h.step();
        }
        save(&mut h, "settings");
    }

    /// Export: FR4_HOME FR4_SHOOT (a folder with one subfolder of photos) FR4_SHOTS.
    #[test]
    #[ignore]
    fn export_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let out = std::env::var("FR4_SHOTS").unwrap();
        let first = std::fs::read_dir(&shoot).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        {
            let app = h.state_mut();
            app.tab = Tab::Cull;
            app.cull.open(&mut app.sh, &first.to_string_lossy(), None);
        }
        settle(&mut h);
        h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::E);
        settle(&mut h);
        save(&mut h, "export-dialog");
        // The whole folder, half size, straight from the worker.
        let photos = flightroom_core::library::scan_photos(&first, false).unwrap();
        let items = photos.into_iter().map(|photo| crate::develop::ExportItem { photo, settings: None }).collect();
        let dest = std::path::PathBuf::from(&out).join("exported");
        let opts = crate::develop::ExportOpts { folder: dest.clone(), long_edge: 2048.0, quality: 90, replace: true };
        let rx = crate::develop::export_batch(items, opts, Default::default(), h.ctx.clone());
        loop {
            match rx.recv_timeout(Duration::from_secs(600)).unwrap() {
                crate::develop::ExportMsg::At { i, name, .. } => eprintln!("exporting {i} {name}"),
                crate::develop::ExportMsg::Finished { saved, failed, .. } => {
                    eprintln!("saved {saved:?} failed {failed:?}");
                    assert!(failed.is_empty());
                    for s in saved {
                        let b = std::fs::read(&s).unwrap();
                        let exif = flightroom_core::photolib::jpeg_segments(&b).iter().any(|g| flightroom_core::photolib::is_exif(&b, g));
                        eprintln!("{}: {} bytes, exif {exif}", s.display(), b.len());
                    }
                    break;
                }
            }
        }
    }

    /// Retouch documents: FR4_HOME FR4_RETOUCH (an empty folder) FR4_PICK_FILE (a Photoshop file) FR4_SHOTS.
    #[test]
    #[ignore]
    fn psd_shots() {
        let docs = std::path::PathBuf::from(std::env::var("FR4_RETOUCH").unwrap());
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        {
            let app = h.state_mut();
            app.develop.set_retouch(true);
            app.tab = Tab::Develop;
        }
        settle(&mut h);
        save(&mut h, "psd-empty");
        h.state_mut().develop.test_file("open");
        for _ in 0..4 {
            settle(&mut h);
        }
        save(&mut h, "psd-opened");
        // Paint on it, then wait for it to be written into.
        h.key_press(egui::Key::B);
        let stroke: Vec<(f32, f32)> = (0..30).map(|i| (500.0 + i as f32 * 10.0, 420.0 + (i as f32 * 0.4).sin() * 40.0)).collect();
        drag_on(&mut h, &stroke, egui::Modifiers::NONE);
        for _ in 0..5 {
            settle(&mut h);
        }
        save(&mut h, "psd-painted");
        let file = docs.join("Poster.psd");
        let bytes = std::fs::read(&file).unwrap();
        let doc = flightroom_core::psd::Doc::parse(&bytes).unwrap();
        let d = flightroom_core::formats::described(&doc);
        eprintln!("saved: {} layers, state ok {}", d["layers"].as_array().map_or(0, |l| l.len()), d["saved"]["ok"]);
        assert_eq!(d["saved"]["ok"], true);
        let back = flightroom_engine::retouch::layers_from_text(d["saved"]["layers"].as_str().unwrap());
        eprintln!("layers: {:?}", back.iter().map(|l| (l["name"].as_str().unwrap_or("").to_string(), l["kind"].as_str().unwrap_or("").to_string())).collect::<Vec<_>>());
        // The flattened picture Photoshop shows.
        let merged = doc.merged().unwrap();
        let rgb: Vec<u8> = merged.iter().map(|&v| (v >> 8) as u8).collect();
        let img = egui::ColorImage::from_rgb([doc.w, doc.h], &rgb);
        let out = std::env::var("FR4_SHOTS").unwrap();
        image::save_buffer(format!("{out}/psd-merged.png"), &img.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect::<Vec<_>>(), doc.w as u32, doc.h as u32, image::ExtendedColorType::Rgb8).unwrap();
        // A new blank document.
        h.state_mut().develop.test_file("new");
        settle(&mut h);
        save(&mut h, "psd-new-dialog");
    }

    /// Retouch, Place: photos dragged from the filmstrip onto the picture and the
    /// Layers panel, File > Place Embedded (FR4_PLACE_FILES), layers dragged in the
    /// panel. FR4_HOME FR4_SHOOT (one subfolder of photos, the third a RAW) FR4_SHOTS.
    #[test]
    #[ignore]
    fn place_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        let first = std::fs::read_dir(&shoot).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
        {
            let app = h.state_mut();
            app.tab = Tab::Cull;
            app.cull.open(&mut app.sh, &first.to_string_lossy(), None);
        }
        settle(&mut h);
        h.key_press(egui::Key::D);
        settle(&mut h);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::E);
        settle(&mut h);
        // The second photo dragged from the filmstrip onto the picture's upper left.
        let cell = |i: f32| (108.0 + i * 96.0 + 4.0 + 44.0, 900.0 - 112.0 + 8.0 + 44.0);
        let (cx, cy) = cell(1.0);
        let path: Vec<(f32, f32)> = (0..=12).map(|i| (cx + (500.0 - cx) * i as f32 / 12.0, cy + (330.0 - cy) * i as f32 / 12.0)).collect();
        drag_on(&mut h, &path, egui::Modifiers::NONE);
        placed(&mut h, 1);
        save(&mut h, "place-strip");
        h.key_press(egui::Key::Enter);
        brief(&mut h);
        // The RAW dragged onto the Layers panel, below the placed picture.
        let (rx, ry) = cell(2.0);
        let layers_row = (1440.0 - 316.0 + 150.0, 405.0);
        let path: Vec<(f32, f32)> = (0..=12).map(|i| (rx + (layers_row.0 - rx) * i as f32 / 12.0, ry + (layers_row.1 - ry) * i as f32 / 12.0)).collect();
        drag_on(&mut h, &path, egui::Modifiers::NONE);
        placed(&mut h, 2);
        save(&mut h, "place-raw");
        h.key_press(egui::Key::Enter);
        brief(&mut h);
        // File > Place Embedded: a PNG with see-through parts.
        let ctx = h.ctx.clone();
        h.state_mut().develop.test_place_files(&ctx);
        placed(&mut h, 3);
        save(&mut h, "place-png");
        h.key_press(egui::Key::Enter);
        brief(&mut h);
        let names = |h: &egui_kittest::Harness<'_, App>| h.state().develop.layer_names();
        eprintln!("layers (bottom first): {:?}", names(&h));
        // The top layer dragged to the bottom of the Layers panel.
        let rows_top = 396.0;
        drag_on(&mut h, &[(layers_row.0, rows_top), (layers_row.0, rows_top + 20.0), (layers_row.0, rows_top + 60.0), (layers_row.0, rows_top + 100.0), (layers_row.0, rows_top + 112.0)], egui::Modifiers::NONE);
        settle(&mut h);
        eprintln!("after the drag: {:?}", names(&h));
        assert_eq!(names(&h), ["b_9251", "c_7451", "logo"]);
        save(&mut h, "place-reordered");
        // Magic Wand on the sky, then Ctrl+C / Ctrl+V of the selected layer; Paint Bucket.
        h.state_mut().develop.test_tool("wand");
        drag_on(&mut h, &[(1050.0, 200.0)], egui::Modifiers::NONE);
        brief(&mut h);
        brief(&mut h);
        save(&mut h, "place-wand");
        assert!(h.state().develop.has_selection());
        let n = names(&h).len();
        h.event(egui::Event::Copy);
        brief(&mut h);
        h.event(egui::Event::Paste("Flightroom layer".into()));
        brief(&mut h);
        assert_eq!(names(&h).len(), n + 1);
        h.state_mut().develop.test_tool("bucket");
        drag_on(&mut h, &[(1050.0, 200.0)], egui::Modifiers::NONE);
        brief(&mut h);
        brief(&mut h);
        save(&mut h, "place-bucket");
        eprintln!("layers: {:?}", names(&h));
    }

    /// Retouch, a document of its own: a picture placed in it is kept inside the
    /// saved Photoshop file. FR4_HOME FR4_RETOUCH FR4_PICK_FILE FR4_PLACE_FILES FR4_SHOTS.
    #[test]
    #[ignore]
    fn place_doc_shots() {
        let docs = std::path::PathBuf::from(std::env::var("FR4_RETOUCH").unwrap());
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        {
            let app = h.state_mut();
            app.develop.set_retouch(true);
            app.tab = Tab::Develop;
        }
        brief(&mut h);
        h.state_mut().develop.test_file("open");
        settle(&mut h);
        let ctx = h.ctx.clone();
        h.state_mut().develop.test_place_files(&ctx);
        placed(&mut h, 1);
        h.key_press(egui::Key::Enter);
        for _ in 0..3 {
            settle(&mut h);
        }
        save(&mut h, "place-doc");
        let file = std::fs::read_dir(&docs).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "psd")).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let doc = flightroom_core::psd::Doc::parse(&bytes).unwrap();
        let kept = flightroom_core::psdwrite::assets(&doc);
        eprintln!("layers in the file: {}, pictures kept: {:?}", doc.layers.len(), kept.iter().map(|(k, b)| (k.clone(), b.len())).collect::<Vec<_>>());
        assert_eq!(kept.len(), 1);
        // On another computer (no copy in the data folder) it's read from the document.
        let src = kept[0].0.clone();
        std::fs::remove_dir_all(crate::config::data_dir().join("placed")).unwrap();
        assert!(flightroom_engine::raster::asset_bytes(&src).is_some());
    }

    /// Retouch: FR4_HOME FR4_SHOOT (a folder with one subfolder of photos) FR4_SHOTS.
    #[test]
    #[ignore]
    fn retouch_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        let first = std::fs::read_dir(&shoot).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
        {
            let app = h.state_mut();
            app.tab = Tab::Cull;
            app.cull.open(&mut app.sh, &first.to_string_lossy(), None);
        }
        settle(&mut h);
        h.key_press(egui::Key::D);
        for _ in 0..6 {
            settle(&mut h);
        }
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::E);
        settle(&mut h);
        save(&mut h, "retouch");
        // A brush stroke (B), then a marquee (M) and a Hue/Saturation layer through it.
        h.key_press(egui::Key::B);
        let none = egui::Modifiers::NONE;
        let stroke: Vec<(f32, f32)> = (0..30).map(|i| (560.0 + i as f32 * 8.0, 380.0 + (i as f32 * 0.4).sin() * 30.0)).collect();
        drag_on(&mut h, &stroke, none);
        settle(&mut h);
        save(&mut h, "retouch-brush");
        h.key_press(egui::Key::M);
        drag_on(&mut h, &[(620.0, 450.0), (700.0, 500.0), (780.0, 560.0)], none);
        settle(&mut h);
        h.state_mut().develop.test_adjust("hsl");
        settle(&mut h);
        save(&mut h, "retouch-adjust");
        // Clone: Alt+click the source, then paint.
        h.key_press(egui::Key::S);
        drag_on(&mut h, &[(500.0, 300.0)], egui::Modifiers::ALT);
        drag_on(&mut h, &[(700.0, 300.0), (720.0, 305.0), (740.0, 310.0), (760.0, 315.0)], none);
        settle(&mut h);
        save(&mut h, "retouch-clone");
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        settle(&mut h);
        save(&mut h, "retouch-undo");
        // A shape, then Free Transform turns it.
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::D);
        h.key_press(egui::Key::U);
        drag_on(&mut h, &[(400.0, 600.0), (450.0, 640.0), (520.0, 690.0)], none);
        settle(&mut h);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::T);
        settle(&mut h);
        save(&mut h, "retouch-transform");
        drag_on(&mut h, &[(560.0, 600.0), (580.0, 640.0), (590.0, 690.0)], none);
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        // Words.
        h.key_press(egui::Key::T);
        drag_on(&mut h, &[(300.0, 250.0)], none);
        h.event(egui::Event::Text("Flightroom 4".into()));
        settle(&mut h);
        save(&mut h, "retouch-type");
        h.key_press(egui::Key::Escape);
        settle(&mut h);
        save(&mut h, "retouch-done");
        h.state_mut().develop.test_fx();
        settle(&mut h);
        save(&mut h, "retouch-filter");
        h.key_press(egui::Key::Enter);
        h.state_mut().develop.test_style_dialog();
        settle(&mut h);
        save(&mut h, "retouch-style");
    }

    /// FR4_HOME=<empty dir> FR4_AI=<models> FR4_SHOOT=<folder with one subfolder of RAW files> FR4_SHOTS=<out dir>
    /// cargo test --release -p flightroom-app denoise_shots -- --ignored
    #[test]
    #[ignore]
    fn denoise_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        let first = std::fs::read_dir(&shoot).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
        {
            let app = h.state_mut();
            app.tab = Tab::Cull;
            app.cull.open(&mut app.sh, &first.to_string_lossy(), None);
        }
        settle(&mut h);
        h.key_press(egui::Key::D);
        for _ in 0..6 {
            settle(&mut h);
        }
        let ctx = h.ctx.clone();
        h.state_mut().develop.test_denoise(&ctx);
        let t = std::time::Instant::now();
        let mut shot = false;
        loop {
            settle(&mut h);
            let (running, done) = h.state().develop.test_denoise_state();
            if !shot && t.elapsed().as_secs() > 20 {
                save(&mut h, "denoise-running");
                shot = true;
            }
            if !running {
                assert!(done, "denoise stopped without a result");
                break;
            }
            assert!(t.elapsed().as_secs() < 3600);
        }
        eprintln!("denoise took {:.0} s", t.elapsed().as_secs_f64());
        for _ in 0..4 {
            settle(&mut h);
        }
        save(&mut h, "denoise-done");
    }

    /// Start page "Last open screen": Develop opens again on the photo it was left on.
    /// FR4_HOME=<empty dir> FR4_SHOOT=<folder of photos> FR4_SHOTS=<out dir>
    #[test]
    #[ignore]
    fn resume_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let build = || egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        let mut h = build();
        {
            let app = h.state_mut();
            app.sh.cfg.start_page = "last".into();
            app.switch(Tab::Cull);
            app.cull.open(&mut app.sh, &shoot, None);
        }
        settle(&mut h);
        h.key_press(egui::Key::ArrowRight);
        h.key_press(egui::Key::ArrowRight);
        h.key_press(egui::Key::D);
        for _ in 0..4 {
            settle(&mut h);
        }
        assert!(h.state().tab == Tab::Develop);
        let left = h.state().develop.current_id().unwrap();
        h.state_mut().remember();
        drop(h);
        let mut h = build();
        for _ in 0..4 {
            settle(&mut h);
        }
        save(&mut h, "resume");
        assert!(h.state().tab == Tab::Develop, "opens in Develop again");
        assert_eq!(h.state().develop.current_id().unwrap(), left);
    }

    /// FR4_HOME=<empty dir> FR4_AI=<models> FR4_SHOOT=<folder with one subfolder of photos> FR4_SHOTS=<out dir> [FR4_MOOD=words]
    /// cargo test --release -p flightroom-app grade_shots -- --ignored
    #[test]
    #[ignore]
    fn grade_shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        let first = std::fs::read_dir(&shoot).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
        {
            let app = h.state_mut();
            app.tab = Tab::Cull;
            app.cull.open(&mut app.sh, &first.to_string_lossy(), None);
        }
        settle(&mut h);
        h.key_press(egui::Key::D);
        for _ in 0..6 {
            settle(&mut h);
        }
        save(&mut h, "grade-before");
        {
            let app = h.state_mut();
            app.develop.test_grade(&mut app.sh, &std::env::var("FR4_MOOD").unwrap_or_default());
        }
        let t = std::time::Instant::now();
        let mut shot = false;
        while h.state().develop.test_grading() {
            settle(&mut h);
            if !shot && t.elapsed().as_secs() > 4 {
                save(&mut h, "grade-running");
                shot = true;
            }
            assert!(t.elapsed().as_secs() < 1800);
        }
        eprintln!("grade took {:.0} s", t.elapsed().as_secs_f64());
        for _ in 0..4 {
            settle(&mut h);
        }
        save(&mut h, "grade-done");
    }
}
