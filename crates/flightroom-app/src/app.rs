//! The window: the sidebar (3.x src/App.jsx) and the tab it shows.

use crate::config::{self, Config};
use crate::cull::Cull;
use crate::develop::Develop;
use crate::images::Images;
use crate::library_view::{Action, Library};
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
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Library,
    Cull,
    Develop,
    Settings,
    Gear,
}

pub struct App {
    sh: Shared,
    tab: Tab,
    library: Library,
    cull: Cull,
    develop: Develop,
    gear: crate::gearui::GearUi,
    /// Settings' AI card, filled on a worker thread (checking the models can reach the network).
    ai_status: Arc<std::sync::Mutex<Option<flightroom_ai::Status>>>,
    updates: crate::updater::Updater,
    /// Left Develop at (its photo is let go of after RELEASE_AFTER away).
    away: Option<std::time::Instant>,
    /// Library and Culling open the same folder: the folder each had last frame,
    /// and one picked in the Library that Culling opens when it's next shown.
    link: FolderLink,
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
        let photos = Arc::new(Photos::new(config::data_dir().join("thumbs")));
        let (writes, jobs) = channel::<Write>();
        let (fail_tx, failed) = channel();
        let (p2, ctx) = (photos.clone(), cc.egui_ctx.clone());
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
                    };
                    if let Some(e) = err {
                        let _ = fail_tx.send(e);
                        ctx.request_repaint();
                    }
                }
            })
            .expect("writes thread");
        let cfg = Config::load();
        let tab = match cfg.tab.as_str() {
            "cull" | "develop" => Tab::Cull,
            "gear" => Tab::Gear,
            _ => Tab::Library,
        };
        let mut sh = Shared {
            images: Images::new(photos.clone()),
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
        if let Ok(f) = std::env::var("FR4_OPEN") {
            cull.open(&mut sh, &f, None);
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
            gear: crate::gearui::GearUi::new(&cc.egui_ctx),
            ai_status: Default::default(),
            updates: {
                let u = crate::updater::Updater::default();
                u.start(&cc.egui_ctx);
                u
            },
            away: None,
            link: FolderLink::default(),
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

    fn sidebar(&mut self, ui: &mut Ui) {
        egui::Panel::left("nav")
            .exact_size(200.0)
            .frame(
                egui::Frame::new()
                    .fill(BG2)
                    .inner_margin(egui::Margin::symmetric(12, 16)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new("Flightroom")
                            .font(crate::theme::semibold(16.0))
                            .color(TEXT),
                    );
                    ui.label(widgets::faint("4.0"));
                });
                widgets::section_label(ui, "Photos");
                let go = |ui: &mut Ui, icon: &str, label: &str, t: Tab, this: &mut Self| {
                    // Retouch is Develop in another mode (with its own documents when no photo is open).
                    let retouch = label == "Retouch";
                    let on = t != Tab::Develop
                        || retouch
                        || this.develop.has_photo()
                        || this.cull.has_photos();
                    let here = this.tab == t && (t != Tab::Develop || this.develop.retouch_on() == retouch);
                    let r = widgets::nav_item(ui, icon, label, here, on, None);
                    if !on {
                        r.on_hover_text(
                            "Open a folder in Culling or pick a photo in the Library first (D)",
                        );
                    } else if r.clicked() {
                        if t == Tab::Develop {
                            this.develop.set_retouch(retouch);
                        }
                        this.switch(t);
                    }
                };
                go(ui, "library", "Library", Tab::Library, self);
                go(ui, "photo", "Culling", Tab::Cull, self);
                go(ui, "develop", "Develop", Tab::Develop, self);
                go(ui, "heal", "Retouch", Tab::Develop, self);
                widgets::section_label(ui, "Gear");
                let here = self.tab == Tab::Gear;
                if self.gear.nav(ui, here) {
                    self.switch(Tab::Gear);
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.label(widgets::faint(format!(
                        "Version {}",
                        env!("CARGO_PKG_VERSION")
                    )));
                    ui.add_space(4.0);
                    if widgets::nav_item(
                        ui,
                        "settings",
                        "Settings",
                        self.tab == Tab::Settings,
                        true,
                        None,
                    )
                    .clicked()
                    {
                        self.switch(Tab::Settings);
                    }
                });
            });
    }

    fn switch(&mut self, t: Tab) {
        if self.tab == Tab::Develop && t != Tab::Develop {
            self.develop.flush(&mut self.sh);
            self.away = Some(std::time::Instant::now());
        }
        if t == Tab::Develop {
            self.away = None;
        }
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
            Tab::Gear => "gear",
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

    fn refresh_ai(&self) {
        let (ai, out) = (self.sh.ai.clone(), self.ai_status.clone());
        std::thread::spawn(move || *out.lock().unwrap() = Some(ai.status()));
    }

    fn ai_card(&mut self, ui: &mut Ui) {
        let st = self.ai_status.lock().unwrap().clone();
        let Some(st) = st else {
            ui.label(widgets::dim("Checking the AI models..."));
            return;
        };
        let names = [
            ("subject", "Subject"),
            ("landscape", "Sky and landscape"),
            ("people", "People and skin"),
            ("denoise", "Denoise"),
            ("grade", "Grade by mood"),
        ];
        for (k, n) in names {
            if let Some(&have) = st.features.get(k) {
                let left = st.sizes.get(k).copied().unwrap_or(0) as f64 / 1e6;
                let text = if have {
                    format!("{n}: downloaded")
                } else {
                    format!("{n}: {left:.0} MB to download on first use")
                };
                ui.label(widgets::dim(text));
            }
        }
        if let Some(e) = &st.error {
            ui.label(widgets::faint(format!("Couldn't check for models: {e}")));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(widgets::dim("Run AI on"));
            for (k, n) in [
                ("auto", "Automatic"),
                ("gpu", "Graphics card"),
                ("cpu", "Processor"),
            ] {
                if ui.selectable_label(st.prefer == k, n).clicked() && st.prefer != k {
                    match self.sh.ai.clone().prefer(k) {
                        Ok(()) => self.refresh_ai(),
                        Err(e) => self.sh.say(format!("Couldn't change it: {e}")),
                    }
                }
            }
        });
        if let Some(d) = &st.device {
            ui.label(widgets::faint(format!("Masks run on the {d} now.")));
        }
        if !st.on_cpu.is_empty() {
            ui.label(widgets::faint(
                "Your graphics card turned down some models, so those run on the processor.",
            ));
        }
        ui.add_space(6.0);
        if ui.checkbox(&mut self.sh.cfg.ai_notify, "Tell me when an AI job finishes while Flightroom is in the background").changed() {
            self.sh.cfg.save();
        }
        ui.add_space(4.0);
        ui.label(widgets::faint(format!(
            "Models folder (shared with Flightroom 3.x): {}",
            config::models_dir().display()
        )));
    }

    fn updates_card(&mut self, ui: &mut Ui) {
        let st = self.updates.status();
        ui.label(widgets::dim(format!("You have version {}. 4.0 updates on its own, separate from Flightroom 3.x.", env!("CARGO_PKG_VERSION"))));
        if !st.message.is_empty() {
            ui.add_space(4.0);
            ui.label(widgets::faint(&st.message));
        }
        if matches!(st.state.as_str(), "checking" | "downloading") {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let busy = matches!(st.state.as_str(), "checking" | "downloading");
            if ui.add_enabled_ui(!busy, |ui| widgets::button(ui, "Check now")).inner.clicked() {
                self.updates.check(ui.ctx());
            }
            if st.state == "ready" && widgets::button(ui, "Restart now").clicked() && self.updates.install(true) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }

    fn settings(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(40, 32))).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
            ui.set_max_width(640.0);
            ui.label(egui::RichText::new("Settings").font(crate::theme::semibold(24.0)).color(TEXT));
            ui.add_space(20.0);
            card(ui, "Culling", |ui| {
                if ui.checkbox(&mut self.sh.cfg.auto_advance, "Go to the next photo after rating").changed() {
                    self.sh.cfg.save();
                }
                if ui.checkbox(&mut self.sh.cfg.subfolders, "Include subfolders when opening a folder").changed() {
                    self.sh.cfg.save();
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(widgets::dim("Zoom on click"));
                    for z in config::ZOOM_LEVELS {
                        if ui.selectable_label(self.sh.cfg.zoom == z, format!("{z}%")).clicked() {
                            self.sh.cfg.zoom = z;
                            self.sh.cfg.save();
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(widgets::faint("Keys: 1 to 5 set stars, 0 clears them, arrows move, Space zooms, Delete sends to the Recycle Bin, F shows focus points, D opens Develop."));
            });
            ui.add_space(12.0);
            card(ui, "Thumbnails", |ui| {
                let mb = self.sh.photos.cache_size() as f64 / 1e6;
                ui.label(widgets::dim(format!("{mb:.0} MB of thumbnails kept on disk, so folders open fast the next time.")));
                ui.add_space(4.0);
                if widgets::button(ui, "Clear thumbnails").clicked() {
                    self.sh.photos.clear_cache();
                    self.sh.say("Thumbnails cleared".into());
                }
                ui.add_space(4.0);
                ui.label(widgets::faint(format!("Pictures on the graphics card now: {:.0} MB", self.sh.images.gpu_bytes() as f64 / 1e6)));
            });
            ui.add_space(12.0);
            card(ui, "AI", |ui| self.ai_card(ui));
            ui.add_space(12.0);
            card(ui, "Updates", |ui| self.updates_card(ui));
            ui.add_space(12.0);
            card(ui, "About Flightroom 4.0", |ui| {
                ui.label(widgets::dim(format!("Version {}. Flightroom 4.0 is the all-Rust rebuild: Library, Culling, Develop with masks, looks, presets and AI, Retouch with layers and Photoshop documents, Export, and your gear.", env!("CARGO_PKG_VERSION"))));
                ui.add_space(4.0);
                ui.label(widgets::dim("It has its own install, settings and thumbnails, and never changes Flightroom 3.x. Both read and write the same stars and edits in your sidecars."));
                ui.add_space(4.0);
                ui.label(widgets::faint(format!("Its files: {}", config::data_dir().display())));
            });
            });
        });
    }
}

fn card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(BG2)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(egui::CornerRadius::same(R3))
        .inner_margin(20)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(title)
                    .font(crate::theme::semibold(15.0))
                    .color(TEXT),
            );
            ui.add_space(8.0);
            body(ui);
        });
}

impl eframe::App for App {
    /// A downloaded update installs silently once the window has closed.
    fn on_exit(&mut self) {
        self.updates.install(false);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.sh.images.poll(&ctx);
        while let Ok(e) = self.sh.failed.try_recv() {
            self.sh.say(e);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F7)) {
            self.sh.cfg.sidebar = !self.sh.cfg.sidebar;
            self.sh.cfg.save();
        }
        if self.sh.cfg.sidebar {
            self.sidebar(ui);
        }
        match self.tab {
            Tab::Library => {
                if let Some(a) = self.library.ui(ui, &mut self.sh) {
                    self.sh.pending = Some(a);
                }
            }
            Tab::Cull => self.cull.ui(ui, &mut self.sh),
            Tab::Develop => self.develop.ui(ui, &mut self.sh),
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
        match self.sh.pending.take() {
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
    #[cfg(windows)]
    {
        rfd::FileDialog::new()
            .set_title(title)
            .pick_folder()
            .map(|p| p.to_string_lossy().to_string())
    }
    #[cfg(not(windows))]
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
            println!("develop round {round}: RAM {} MB, egui textures {}, threads {}", rss_mb(), h.ctx.tex_manager().read().allocated().count(), std::fs::read_dir("/proc/self/task").unwrap().count());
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
