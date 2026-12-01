//! The window: the sidebar (3.x src/App.jsx) and the tab it shows.

use crate::config::{self, Config};
use crate::cull::Cull;
use crate::images::Images;
use crate::library_view::{Action, Library};
use crate::theme::*;
use crate::widgets;
use egui::{Stroke, Ui};
use flightroom_core::library::{Photo, Photos};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What every tab shares: the photo reader, the pictures, the settings, the toast.
pub struct Shared {
    pub photos: Arc<Photos>,
    pub images: Images,
    pub cfg: Config,
    toast: Option<(String, Instant)>,
    writes: Sender<(Photo, i32)>,
    failed: Receiver<String>,
    /// Ratings made this frame, for the other tab.
    pub rated: Vec<(String, i32)>,
    pub pending: Option<Action>,
}

impl Shared {
    pub fn say(&mut self, s: String) {
        self.toast = Some((s, Instant::now()));
    }

    /// Saves stars in the background, one at a time in the order given (so quick
    /// key presses on one photo end with the last one).
    pub fn rate(&mut self, p: Photo, n: i32) {
        self.rated.push((p.id.clone(), n));
        let _ = self.writes.send((p, n));
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Library,
    Cull,
    Settings,
}

pub struct App {
    sh: Shared,
    tab: Tab,
    library: Library,
    cull: Cull,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::theme::fonts(&cc.egui_ctx);
        crate::theme::style(&cc.egui_ctx);
        let photos = Arc::new(Photos::new(config::data_dir().join("thumbs")));
        let (writes, jobs) = channel::<(Photo, i32)>();
        let (fail_tx, failed) = channel();
        let (p2, ctx) = (photos.clone(), cc.egui_ctx.clone());
        std::thread::Builder::new()
            .name("ratings".into())
            .spawn(move || {
                for (p, n) in jobs {
                    if let Err(e) = p2.rate(&p, n) {
                        let _ = fail_tx.send(format!("Couldn't save the stars of {}: {e}", p.label()));
                        ctx.request_repaint();
                    }
                }
            })
            .expect("ratings thread");
        let cfg = Config::load();
        let tab = match cfg.tab.as_str() {
            "cull" => Tab::Cull,
            _ => Tab::Library,
        };
        let mut sh = Shared { images: Images::new(photos.clone()), photos, cfg, toast: None, writes, failed, rated: Vec::new(), pending: None };
        let library = Library::new(&mut sh);
        let mut cull = Cull::new();
        // FR4_OPEN=<folder> opens it in Culling at the start (for testing).
        if let Ok(f) = std::env::var("FR4_OPEN") {
            cull.open(&mut sh, &f, None);
        }
        App { sh, tab: if std::env::var("FR4_OPEN").is_ok() { Tab::Cull } else { tab }, library, cull }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        egui::Panel::left("nav").exact_size(200.0).frame(egui::Frame::new().fill(BG2).inner_margin(egui::Margin::symmetric(12, 16))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new("Flightroom").font(crate::theme::semibold(16.0)).color(TEXT));
                ui.label(widgets::faint("4.0"));
            });
            widgets::section_label(ui, "Photos");
            let go = |ui: &mut Ui, icon: &str, label: &str, t: Tab, this: &mut Self| {
                if widgets::nav_item(ui, icon, label, this.tab == t, true, None).clicked() {
                    this.tab = t;
                    this.sh.cfg.tab = if t == Tab::Cull { "cull".into() } else { "library".into() };
                    this.sh.cfg.save();
                }
            };
            go(ui, "library", "Library", Tab::Library, self);
            go(ui, "photo", "Culling", Tab::Cull, self);
            widgets::nav_item(ui, "develop", "Develop", false, false, Some("soon")).on_hover_text("Develop comes in a later 4.0 preview. 3.x keeps working for it.");
            widgets::nav_item(ui, "heal", "Retouch", false, false, Some("soon")).on_hover_text("Retouch comes in a later 4.0 preview.");
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                ui.label(widgets::faint(format!("Preview {}", env!("CARGO_PKG_VERSION"))));
                ui.add_space(4.0);
                if widgets::nav_item(ui, "settings", "Settings", self.tab == Tab::Settings, true, None).clicked() {
                    self.tab = Tab::Settings;
                }
            });
        });
    }

    fn settings(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(40, 32))).show(ui, |ui| {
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
                ui.label(widgets::faint("Keys: 1 to 5 set stars, 0 clears them, arrows move, Space zooms, Delete sends to the Recycle Bin, F shows focus points."));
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
            card(ui, "About this preview", |ui| {
                ui.label(widgets::dim("Flightroom 4.0 is the all-Rust rebuild. This preview has the Library and Culling. Develop, Retouch and Export come next."));
                ui.add_space(4.0);
                ui.label(widgets::dim("It has its own install, settings and thumbnails, and never changes Flightroom 3.x. Both read and write the same stars in your sidecars."));
                ui.add_space(4.0);
                ui.label(widgets::faint(format!("Its files: {}", config::data_dir().display())));
            });
        });
    }
}

fn card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)).corner_radius(egui::CornerRadius::same(R3)).inner_margin(20).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(egui::RichText::new(title).font(crate::theme::semibold(15.0)).color(TEXT));
        ui.add_space(8.0);
        body(ui);
    });
}

impl eframe::App for App {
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
            Tab::Settings => self.settings(ui),
        }
        if let Some(Action::Cull { folder, id }) = self.sh.pending.take() {
            self.cull.open(&mut self.sh, &folder, Some(&id));
            self.tab = Tab::Cull;
        }
        for (id, n) in std::mem::take(&mut self.sh.rated) {
            self.library.rated(&id, n);
        }
        if let Some((text, at)) = &self.sh.toast {
            let t = at.elapsed().as_secs_f32();
            if t > 3.5 {
                self.sh.toast = None;
            } else {
                let alpha = ((3.5 - t) / 0.3).clamp(0.0, 1.0);
                let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("toast"));
                let painter_ui = Ui::new(ctx.clone(), egui::Id::unique("toast-ui"), egui::UiBuilder::new().layer_id(layer).max_rect(ctx.content_rect()));
                widgets::toast(&painter_ui, ctx.content_rect().shrink2(egui::vec2(0.0, 112.0)), text, alpha);
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
    }
}

/// Asks for a folder (Windows' own folder picker).
pub fn pick_folder() -> Option<String> {
    #[cfg(windows)]
    {
        rfd::FileDialog::new().set_title("Choose a folder of photos").pick_folder().map(|p| p.to_string_lossy().to_string())
    }
    #[cfg(not(windows))]
    {
        std::env::var("FR4_PICK").ok()
    }
}

/// Pictures of the window, drawn without a screen:
/// FR4_HOME=<empty dir> FR4_SHOOT=<folder of photos> FR4_SHOTS=<out dir> cargo test --release -p flightroom-app shots -- --ignored
#[cfg(test)]
mod shots {
    use super::*;

    fn settle(h: &mut egui_kittest::Harness<'_, App>) {
        for _ in 0..80 {
            h.step();
            std::thread::sleep(Duration::from_millis(60));
        }
    }

    fn save(h: &mut egui_kittest::Harness<'_, App>, name: &str) {
        let out = std::env::var("FR4_SHOTS").unwrap();
        h.render().unwrap().save(format!("{out}/{name}.png")).unwrap();
    }

    #[test]
    #[ignore]
    fn shots() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let photos = Photos::new(config::data_dir().join("thumbs"));
        let mut d = flightroom_core::catalog::Data::default();
        flightroom_core::catalog::index(&photos, &mut d, &[shoot.clone()], Some(true), |_, _, _| {}).unwrap();
        flightroom_core::catalog::write(&config::catalog_file(), &d).unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_accessibility_check(false).wgpu().build_eframe(|cc| App::new(cc));
        settle(&mut h);
        save(&mut h, "library");
        h.key_press(egui::Key::ArrowRight);
        settle(&mut h);
        save(&mut h, "library-selected");
        h.state_mut().tab = Tab::Cull;
        settle(&mut h);
        save(&mut h, "cull-home");
        let first = std::fs::read_dir(&shoot).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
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
        h.state_mut().tab = Tab::Settings;
        settle(&mut h);
        save(&mut h, "settings");
    }
}
