//! The Library (3.x src/components/photolib.jsx): every photo in the folders
//! you add, in one grid, with search and filters by stars, camera, lens and date.

use crate::app::Shared;
use crate::images::Kind;
use crate::theme::{self, *};
use crate::widgets;
use flightroom_core::library::Photo;
use egui::{Align2, CornerRadius, FontId, Key, Sense, Stroke, Ui};
use flightroom_core::catalog::{self, camera_of, date_label, entry_rating, facets, filter_photos, star_filters, Data, Facets, Source, View, SORTS};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const CELL_W: f32 = 172.0;
const CELL_H: f32 = 196.0;

enum Msg {
    Progress(String, usize, usize),
    Done(Result<Data, String>, Vec<String>),
}

pub enum Action {
    /// Open this photo in Culling, in its folder.
    Cull { folder: String, id: String },
    /// Develop these photos, starting at the given one.
    Develop { list: Vec<Photo>, at: usize },
}

pub struct Library {
    file: PathBuf,
    data: Data,
    error: Option<String>,
    rx: Option<Receiver<Msg>>,
    busy: Option<(String, usize, usize)>,
    shown: Vec<usize>,
    dirty: bool,
    facets: Facets,
    selected: HashSet<String>,
    anchor: Option<usize>,
    focus: Option<usize>,
    save_at: Option<Instant>,
    typed: String,
    scroll_to_focus: bool,
    /// A folder to show once it's been read (just added, or opened in Culling).
    show_after: Option<String>,
}

impl Library {
    pub fn new(sh: &mut Shared) -> Self {
        let file = crate::config::catalog_file();
        let (data, error) = match catalog::read(&file) {
            Ok(d) => (d, None),
            Err(e) => (Data::default(), Some(e)),
        };
        let mut lib = Library {
            file,
            data,
            error,
            rx: None,
            busy: None,
            shown: Vec::new(),
            dirty: true,
            facets: Facets::default(),
            selected: HashSet::new(),
            anchor: None,
            focus: None,
            save_at: None,
            typed: String::new(),
            scroll_to_focus: false,
            show_after: None,
        };
        // Read again quietly: stars and keywords may have changed in Culling, 3.x or Lightroom.
        if !lib.data.folders.is_empty() {
            lib.index(sh, Vec::new(), None);
        }
        lib
    }

    fn index(&mut self, sh: &Shared, folders: Vec<String>, subfolders: Option<bool>) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let mut data = self.data.clone();
        let photos = sh.photos.clone();
        let file = self.file.clone();
        std::thread::spawn(move || {
            let t2 = tx.clone();
            let res = catalog::index(&photos, &mut data, &folders, subfolders, |f, d, n| {
                let _ = t2.send(Msg::Progress(f.to_string(), d, n));
            });
            let res = res.and_then(|_| catalog::write(&file, &data).map(|_| data));
            let _ = tx.send(Msg::Done(res, folders));
        });
        self.rx = Some(rx);
    }

    /// Shows a folder (opened in Culling, or just added): its photos if it's in
    /// the library already, or under a folder that is; otherwise it's added and
    /// shown once it's been read.
    pub fn show_folder(&mut self, sh: &mut Shared, folder: &str) {
        let path = flightroom_core::library::clean(folder).to_string_lossy().to_string();
        if self.knows(&path) {
            if !matches!(&sh.cfg.library.source, Source::Folder(p) if same_folder(p, &path)) {
                self.set_source(sh, Source::Folder(path));
            }
        } else if self.rx.is_none() {
            self.show_after = Some(path.clone());
            self.index(sh, vec![path], Some(sh.cfg.subfolders));
        } else {
            self.show_after = Some(path);
        }
    }

    /// A library folder, or a subfolder of one read with its subfolders.
    fn knows(&self, path: &str) -> bool {
        let key = path.replace('\\', "/").trim_end_matches('/').to_lowercase();
        self.data.folders.iter().any(|f| {
            let root = f.path.replace('\\', "/").trim_end_matches('/').to_lowercase();
            key == root || (f.subfolders && key.starts_with(&format!("{root}/")))
        })
    }

    /// Keeps reading on the other pages (a folder opened in Culling is added here).
    pub fn poll(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        self.take_messages(sh);
        if self.rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn take_messages(&mut self, sh: &mut Shared) {
        let Some(rx) = &self.rx else { return };
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Progress(f, d, n) => self.busy = (d < n).then_some((f, d, n)),
                Msg::Done(res, folders) => {
                    self.busy = None;
                    self.rx = None;
                    match res {
                        Ok(d) => {
                            self.data = d;
                            self.dirty = true;
                            if folders.len() == 1 {
                                sh.say(format!("{} is in your library", base_name(&folders[0])));
                            }
                        }
                        Err(e) => sh.say(format!("Couldn't read the folders: {e}")),
                    }
                    // Just added, or opened in Culling while the library was busy reading
                    // (one that couldn't be read isn't asked for again).
                    if let Some(f) = self.show_after.take() {
                        if self.knows(&f) || !folders.iter().any(|x| same_folder(x, &f)) {
                            self.show_folder(sh, &f);
                        }
                    }
                    return;
                }
            }
        }
    }

    fn view<'a>(&self, sh: &'a mut Shared) -> &'a mut View {
        &mut sh.cfg.library
    }

    fn refilter(&mut self, sh: &Shared) {
        let v = &sh.cfg.library;
        self.shown = filter_photos(&self.data.photos, v);
        let src = View { source: v.source.clone(), sort: "name".into(), ..Default::default() };
        let in_source = filter_photos(&self.data.photos, &src);
        self.facets = facets(in_source.iter().map(|&i| &self.data.photos[i]));
        self.dirty = false;
        if let Some(f) = self.focus {
            if f >= self.shown.len() {
                self.focus = None;
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) -> Option<Action> {
        self.take_messages(sh);
        if self.dirty {
            self.refilter(sh);
        }
        if let Some(at) = self.save_at {
            if at.elapsed() > Duration::from_secs(2) && self.rx.is_none() {
                self.save_at = None;
                let (d, f) = (self.data.clone(), self.file.clone());
                std::thread::spawn(move || catalog::write(&f, &d));
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
        }
        let mut action = None;
        egui::Panel::left("lib-side").exact_size(220.0).frame(egui::Frame::new().fill(BG2).inner_margin(egui::Margin::symmetric(12, 16)).stroke(Stroke::new(1.0, LINE))).show(ui, |ui| self.side(ui, sh));
        egui::Panel::top("lib-bar").exact_size(64.0).frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(16, 0)).stroke(Stroke::new(1.0, LINE))).show(ui, |ui| self.bar(ui, sh));
        egui::Panel::bottom("lib-status").exact_size(28.0).frame(egui::Frame::new().fill(BG2).inner_margin(egui::Margin::symmetric(16, 0)).stroke(Stroke::new(1.0, LINE))).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let total = self.data.photos.len();
                let mut s = format!("{} of {} photos", self.shown.len(), total);
                if !self.selected.is_empty() {
                    s += &format!(" · {} selected", self.selected.len());
                }
                ui.label(widgets::faint(s));
                if let Some((f, d, n)) = &self.busy {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        widgets::bar(ui, *d as f32 / (*n).max(1) as f32, 120.0);
                        ui.label(widgets::faint(format!("Reading {}", base_name(f))));
                    });
                }
            });
        });
        if self.selected.len() == 1 {
            egui::Panel::right("lib-info").exact_size(280.0).frame(egui::Frame::new().fill(BG2).inner_margin(16).stroke(Stroke::new(1.0, LINE))).show(ui, |ui| self.info(ui, sh));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show(ui, |ui| {
            if let Some(a) = self.grid(ui, sh) {
                action = Some(a);
            }
        });
        if action.is_none() {
            action = self.keys(ui, sh);
        }
        action
    }

    fn side(&mut self, ui: &mut Ui, sh: &mut Shared) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.label(egui::RichText::new("Library").font(theme::semibold(18.0)).color(TEXT));
            ui.add_space(8.0);
            let all = self.data.photos.len();
            let on_all = sh.cfg.library.source == Source::All;
            if widgets::nav_item(ui, "library", "All photos", on_all, true, Some(&all.to_string())).clicked() {
                self.set_source(sh, Source::All);
            }
            ui.horizontal(|ui| {
                widgets::section_label(ui, "Folders");
            });
            let folders = self.data.folders.clone();
            for f in &folders {
                let n = self.data.photos.iter().filter(|e| e.folder.eq_ignore_ascii_case(&f.path)).count();
                let on = matches!(&sh.cfg.library.source, Source::Folder(p) if p.eq_ignore_ascii_case(&f.path));
                let r = widgets::nav_item(ui, "folder", &base_name(&f.path), on, true, Some(&n.to_string())).on_hover_text(&f.path);
                if r.clicked() {
                    self.set_source(sh, Source::Folder(f.path.clone()));
                }
                // A subfolder opened in Culling shows under its folder.
                if let Source::Folder(p) = &sh.cfg.library.source {
                    let (k, root) = (p.replace('\\', "/").to_lowercase(), f.path.replace('\\', "/").to_lowercase());
                    let own_root = folders.iter().any(|x| same_folder(&x.path, p));
                    if f.subfolders && !own_root && k.starts_with(&format!("{}/", root.trim_end_matches('/'))) {
                        let p = p.clone();
                        ui.indent(("sub", &f.path), |ui| {
                            let n = self.data.photos.iter().filter(|e| {
                                let d = catalog::folder_of(&e.photo.id);
                                d == k.trim_end_matches('/') || d.starts_with(&format!("{}/", k.trim_end_matches('/')))
                            })
                            .count();
                            widgets::nav_item(ui, "folder", &base_name(&p), true, true, Some(&n.to_string())).on_hover_text(&p);
                        });
                    }
                }
                r.context_menu(|ui| {
                    if ui.button("Open in Culling").clicked() {
                        sh.pending = Some(Action::Cull { folder: f.path.clone(), id: String::new() });
                        ui.close();
                    }
                    if ui.button("Read again").clicked() {
                        self.index(sh, vec![f.path.clone()], Some(f.subfolders));
                        ui.close();
                    }
                    if ui.button("Remove from the library").on_hover_text("The photos stay where they are").clicked() {
                        catalog::remove_folder(&mut self.data, &f.path);
                        if matches!(&sh.cfg.library.source, Source::Folder(p) if p.eq_ignore_ascii_case(&f.path)) {
                            sh.cfg.library.source = Source::All;
                        }
                        self.dirty = true;
                        self.save_at = Some(Instant::now() - Duration::from_secs(5));
                        ui.close();
                    }
                });
            }
            ui.add_space(4.0);
            if widgets::nav_item(ui, "plus", "Add folder…", false, self.rx.is_none(), None).clicked() {
                if let Some(f) = crate::app::pick_folder() {
                    self.add_folder(sh, f);
                }
            }
            if !cfg!(windows) {
                let r = ui.add(egui::TextEdit::singleline(&mut self.typed).hint_text("Folder path").desired_width(f32::INFINITY));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !self.typed.is_empty() {
                    let f = std::mem::take(&mut self.typed);
                    self.add_folder(sh, f);
                }
            }
            if !self.facets.keywords.is_empty() || matches!(sh.cfg.library.source, Source::Keyword(_)) {
                widgets::section_label(ui, "Keywords");
                let kws = facets(self.data.photos.iter()).keywords;
                for (k, n) in kws {
                    let on = matches!(&sh.cfg.library.source, Source::Keyword(x) if x.eq_ignore_ascii_case(&k));
                    if widgets::nav_item(ui, "check", &k, on, true, Some(&n.to_string())).clicked() {
                        self.set_source(sh, Source::Keyword(k.clone()));
                    }
                }
            }
            if let Some(e) = &self.error {
                ui.add_space(12.0);
                ui.label(egui::RichText::new(e).color(WARN).size(12.0));
            }
        });
    }

    /// Adds a folder (with its subfolders) and shows it once it's read, so Culling opens it too.
    pub fn add_folder(&mut self, sh: &mut Shared, f: String) {
        self.show_after = Some(flightroom_core::library::clean(&f).to_string_lossy().to_string());
        self.index(sh, vec![f], Some(true));
    }

    fn set_source(&mut self, sh: &mut Shared, s: Source) {
        let v = self.view(sh);
        v.source = s;
        v.camera.clear();
        v.lens.clear();
        v.date.clear();
        sh.cfg.save();
        self.selected.clear();
        self.focus = None;
        self.dirty = true;
    }

    fn bar(&mut self, ui: &mut Ui, sh: &mut Shared) {
        ui.horizontal_centered(|ui| {
            let before = format!("{:?}", sh.cfg.library);
            let v = &mut sh.cfg.library;
            ui.add(egui::TextEdit::singleline(&mut v.q).hint_text("Search names, folders, cameras, lenses, keywords").desired_width(200.0).margin(egui::Margin::symmetric(10, 8)));
            let stars_label = if v.stars == "all" || v.stars.is_empty() {
                "Any stars".to_string()
            } else if v.stars == "rated" {
                "★ Rated".into()
            } else if v.stars == "unrated" {
                "Unrated".into()
            } else {
                star_filters().into_iter().find(|(k, _)| *k == v.stars).map_or("Stars".into(), |(_, l)| l)
            };
            egui::ComboBox::from_id_salt("lib-stars").selected_text(stars_label).width(100.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut v.stars, "all".into(), "Any stars");
                ui.selectable_value(&mut v.stars, "rated".into(), "★ Rated");
                ui.selectable_value(&mut v.stars, "unrated".into(), "Unrated");
                for (k, l) in star_filters() {
                    ui.selectable_value(&mut v.stars, k, l);
                }
            });
            facet_combo(ui, "lib-camera", "Any camera", &mut v.camera, &self.facets.cameras, |s| s.to_string());
            facet_combo(ui, "lib-lens", "Any lens", &mut v.lens, &self.facets.lenses, |s| s.to_string());
            facet_combo(ui, "lib-date", "Any date", &mut v.date, &self.facets.dates, |s| if s.len() == 4 { s.to_string() } else { format!("   {}", date_label(s)) });
            let edited = match v.edited.as_str() {
                "yes" => "Edited",
                "no" => "Not edited",
                _ => "Edited or not",
            };
            egui::ComboBox::from_id_salt("lib-edited").selected_text(edited).width(100.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut v.edited, String::new(), "Edited or not");
                ui.selectable_value(&mut v.edited, "yes".into(), "Edited");
                ui.selectable_value(&mut v.edited, "no".into(), "Not edited");
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::icon_button(ui, "refresh", "Read every folder again").clicked() {
                    self.index(sh, Vec::new(), None);
                }
                let v = &mut sh.cfg.library;
                let sort = SORTS.iter().find(|(k, _)| *k == v.sort).map_or("Newest first", |(_, l)| l);
                egui::ComboBox::from_id_salt("lib-sort").selected_text(sort).width(110.0).show_ui(ui, |ui| {
                    for (k, l) in SORTS {
                        ui.selectable_value(&mut v.sort, k.to_string(), *l);
                    }
                });
            });
            if format!("{:?}", sh.cfg.library) != before {
                sh.cfg.save();
                self.dirty = true;
            }
        });
    }

    fn grid(&mut self, ui: &mut Ui, sh: &mut Shared) -> Option<Action> {
        if self.data.folders.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() / 3.0);
                ui.label(egui::RichText::new("Your library is empty").font(theme::semibold(18.0)).color(TEXT));
                ui.add_space(6.0);
                ui.label(widgets::dim("Add a folder and every photo in it shows up here, with its stars and keywords."));
                ui.add_space(16.0);
                if widgets::primary(ui, "Add folder…").clicked() {
                    if let Some(f) = crate::app::pick_folder() {
                        self.add_folder(sh, f);
                    }
                }
            });
            return None;
        }
        if self.shown.is_empty() {
            ui.centered_and_justified(|ui| ui.label(widgets::dim(if self.rx.is_some() { "Reading your folders…" } else { "No photos match" })));
            return None;
        }
        let ctx = ui.ctx().clone();
        let width = ui.available_width() - 24.0;
        let cols = ((width / CELL_W).floor() as usize).max(1);
        let gap = (width - cols as f32 * CELL_W) / cols as f32;
        let rows = self.shown.len().div_ceil(cols);
        let mut action = None;
        let mut clicked: Option<(usize, egui::Modifiers, bool)> = None;
        let mut rate: Option<(usize, i32)> = None;
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if std::mem::take(&mut self.scroll_to_focus) {
            if let Some(f) = self.focus {
                let row = (f / cols) as f32 * CELL_H;
                let off = ctx.data(|d| d.get_temp::<f32>(egui::Id::unique("lib-off"))).unwrap_or(0.0);
                let h = ui.available_height();
                if row < off || row + CELL_H > off + h {
                    area = area.vertical_scroll_offset((row - h / 2.0 + CELL_H / 2.0).max(0.0));
                }
            }
        }
        let out = area.show_rows(ui, CELL_H, rows, |ui, range| {
            for row in range {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), CELL_H), Sense::hover());
                for c in 0..cols {
                    let k = row * cols + c;
                    let Some(&i) = self.shown.get(k) else { break };
                    let e = &self.data.photos[i];
                    let cell = egui::Rect::from_min_size(egui::pos2(rect.left() + 12.0 + c as f32 * (CELL_W + gap) + gap / 2.0, rect.top() + 6.0), egui::vec2(CELL_W - 8.0, CELL_H - 12.0));
                    let resp = ui.interact(cell, ui.scope_id().with(("lib-cell", k)), Sense::click());
                    let picked = self.selected.contains(&e.photo.id);
                    let p = ui.painter();
                    if picked {
                        p.rect(cell, CornerRadius::same(R2), SEL, Stroke::new(1.0, if self.focus == Some(k) { ACCENT } else { LINE2 }), egui::StrokeKind::Inside);
                    } else if resp.hovered() {
                        p.rect_filled(cell, CornerRadius::same(R2), HOVER);
                    }
                    let well = egui::Rect::from_min_size(cell.min + egui::vec2(6.0, 6.0), egui::vec2(cell.width() - 12.0, cell.width() - 12.0));
                    p.rect_filled(well, CornerRadius::same(R), WELL);
                    if let Some(t) = sh.images.get(&ctx, &e.photo.id, Kind::Thumb) {
                        let a = t.size[0] as f32 / t.size[1] as f32;
                        let s = (well.width() / a).min(well.height());
                        t.paint(&p.with_clip_rect(well.intersect(p.clip_rect())), egui::Rect::from_center_size(well.center(), egui::vec2(s * a, s)));
                    } else if sh.images.failed(&e.photo.id, Kind::Thumb) {
                        p.text(well.center(), Align2::CENTER_CENTER, "No preview", FontId::proportional(12.0), FAINT);
                    }
                    let name = e.photo.label();
                    let name_pos = egui::pos2(cell.left() + 8.0, well.bottom() + 12.0);
                    let galley = p.layout(name, FontId::proportional(12.0), TEXT2, cell.width() - 16.0);
                    let row1 = galley.rows.first().map(|r| r.text()).unwrap_or_default();
                    p.text(name_pos, Align2::LEFT_CENTER, row1, FontId::proportional(12.0), TEXT2);
                    let r = entry_rating(e);
                    let stars: String = (0..5).map(|j| if j < r { '★' } else { '·' }).collect();
                    p.text(egui::pos2(cell.left() + 8.0, well.bottom() + 28.0), Align2::LEFT_CENTER, if r > 0 { stars } else { String::new() }, FontId::proportional(11.0), STAR);
                    if e.photo.developed {
                        theme::icon("develop", 12.0, FAINT).paint_at(ui, egui::Rect::from_center_size(egui::pos2(cell.right() - 14.0, well.bottom() + 28.0), egui::vec2(12.0, 12.0)));
                    }
                    if resp.double_clicked() {
                        clicked = Some((k, egui::Modifiers::NONE, true));
                    } else if resp.clicked() {
                        clicked = Some((k, ui.input(|i| i.modifiers), false));
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Open in Culling").clicked() {
                            clicked = Some((k, egui::Modifiers::NONE, true));
                            ui.close();
                        }
                        ui.separator();
                        for n in (0..=5).rev() {
                            let label = if n == 0 { "No stars".to_string() } else { "★".repeat(n as usize) };
                            if ui.button(label).clicked() {
                                rate = Some((k, n));
                                ui.close();
                            }
                        }
                    });
                }
            }
        });
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("lib-off"), out.state.clamped_offset().y));
        if let Some((k, m, open)) = clicked {
            let id = self.data.photos[self.shown[k]].photo.id.clone();
            if open {
                let folder = Path::new(flightroom_core::library::photo_file(&id)).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                action = Some(Action::Cull { folder, id });
            } else {
                self.click(k, m);
            }
        }
        if let Some((k, n)) = rate {
            if !self.selected.contains(&self.data.photos[self.shown[k]].photo.id) {
                self.click(k, egui::Modifiers::NONE);
            }
            self.rate(sh, n);
        }
        action
    }

    fn click(&mut self, k: usize, m: egui::Modifiers) {
        let id = self.data.photos[self.shown[k]].photo.id.clone();
        if m.command {
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
            self.anchor = Some(k);
        } else if m.shift {
            let a = self.anchor.or(self.focus).unwrap_or(k);
            let (lo, hi) = (a.min(k), a.max(k));
            self.selected = (lo..=hi).map(|j| self.data.photos[self.shown[j]].photo.id.clone()).collect();
        } else {
            self.selected = [id].into();
            self.anchor = Some(k);
        }
        self.focus = Some(k);
    }

    fn rate(&mut self, sh: &mut Shared, n: i32) {
        let mut count = 0;
        for e in self.data.photos.iter_mut().filter(|e| self.selected.contains(&e.photo.id)) {
            e.photo.rating = Some(n);
            sh.rate(e.photo.clone(), n);
            count += 1;
        }
        if count > 0 {
            let what = if count == 1 { "1 photo".to_string() } else { format!("{count} photos") };
            sh.say(if n > 0 { format!("{} on {what}", "★".repeat(n as usize)) } else { format!("Stars cleared on {what}") });
            self.save_at = Some(Instant::now());
            if sh.cfg.library.stars != "all" || sh.cfg.library.sort == "stars" {
                self.dirty = true;
            }
        }
    }

    fn keys(&mut self, ui: &mut Ui, sh: &mut Shared) -> Option<Action> {
        if ui.ctx().memory(|m| m.focused().is_some()) || self.shown.is_empty() {
            return None;
        }
        let width = ui.ctx().content_rect().width() - 220.0 - if self.selected.len() == 1 { 280.0 } else { 0.0 } - 24.0;
        let cols = ((width / CELL_W).floor() as isize).max(1);
        let ev = ui.input(|i| i.events.clone());
        for e in ev {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = e else { continue };
            let n = match key {
                Key::Num0 => Some(0),
                Key::Num1 => Some(1),
                Key::Num2 => Some(2),
                Key::Num3 => Some(3),
                Key::Num4 => Some(4),
                Key::Num5 => Some(5),
                _ => None,
            };
            if let Some(n) = n.filter(|_| !modifiers.command) {
                self.rate(sh, n);
                continue;
            }
            let step = match key {
                Key::ArrowRight => 1,
                Key::ArrowLeft => -1,
                Key::ArrowDown => cols,
                Key::ArrowUp => -cols,
                _ => 0,
            };
            if step != 0 {
                let to = (self.focus.map_or(0, |f| f as isize + step)).clamp(0, self.shown.len() as isize - 1) as usize;
                self.click(to, if modifiers.shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE });
                self.scroll_to_focus = true;
                continue;
            }
            match key {
                Key::A if modifiers.command => self.selected = self.shown.iter().map(|&i| self.data.photos[i].photo.id.clone()).collect(),
                Key::Escape => self.selected.clear(),
                Key::D if !modifiers.command => {
                    if let Some(f) = self.focus {
                        return Some(self.develop_action(f));
                    }
                }
                Key::Enter => {
                    if let Some(f) = self.focus {
                        let id = self.data.photos[self.shown[f]].photo.id.clone();
                        let folder = Path::new(flightroom_core::library::photo_file(&id)).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                        return Some(Action::Cull { folder, id });
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// The selected photo: bigger, with its stars and shooting details.
    fn info(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let Some(id) = self.selected.iter().next().cloned() else { return };
        let Some(e) = self.data.photos.iter().find(|e| e.photo.id == id).cloned() else { return };
        let ctx = ui.ctx().clone();
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, w * 0.75), Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::same(R), WELL);
        if let Some(t) = sh.images.get(&ctx, &e.photo.id, Kind::Thumb) {
            let a = t.size[0] as f32 / t.size[1] as f32;
            let s = (rect.width() / a).min(rect.height());
            t.paint(ui.painter(), egui::Rect::from_center_size(rect.center(), egui::vec2(s * a, s)));
        }
        ui.add_space(12.0);
        ui.label(egui::RichText::new(e.photo.label()).font(theme::semibold(14.0)).color(TEXT));
        ui.label(widgets::faint(base_name(&e.folder)));
        ui.add_space(8.0);
        if let Some(n) = widgets::stars(ui, entry_rating(&e), 18.0, true) {
            self.rate(sh, n);
        }
        ui.add_space(12.0);
        let rows: Vec<(&str, String)> = [
            ("Camera", camera_of(&e.shot)),
            ("Lens", e.shot.lens.clone().unwrap_or_default()),
            ("Taken", e.shot.taken_at.as_deref().filter(|t| t.len() >= 16).map(|t| format!("{}-{}-{} {}", &t[0..4], &t[5..7], &t[8..10], &t[11..16])).unwrap_or_default()),
            ("Focal length", e.shot.focal_length.map(|f| format!("{} mm", (f * 10.0).round() / 10.0)).unwrap_or_default()),
            ("Shutter", e.shot.exposure.filter(|t| *t > 0.0).map(widgets::shutter).unwrap_or_default()),
            ("Aperture", e.shot.f_number.map(|f| format!("f/{}", (f * 10.0).round() / 10.0)).unwrap_or_default()),
            ("ISO", e.shot.iso.map(|i| format!("{}", i.round())).unwrap_or_default()),
            ("Size", format!("{:.1} MB", e.photo.size as f64 / 1e6)),
        ]
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .collect();
        egui::Grid::new("lib-info-grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            for (k, v) in rows {
                ui.label(widgets::faint(k));
                ui.label(egui::RichText::new(v).size(13.0).color(TEXT2));
                ui.end_row();
            }
        });
        if !e.photo.keywords.is_empty() {
            widgets::section_label(ui, "Keywords");
            ui.horizontal_wrapped(|ui| {
                for k in &e.photo.keywords {
                    egui::Frame::new().fill(RAISED).corner_radius(CornerRadius::same(R)).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| ui.label(egui::RichText::new(k).size(12.0).color(TEXT2)));
                }
            });
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if widgets::button(ui, "Open in Culling").clicked() {
                let folder = Path::new(flightroom_core::library::photo_file(&id)).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                sh.pending = Some(Action::Cull { folder, id: id.clone() });
            }
            if widgets::button(ui, "Develop (D)").clicked() {
                if let Some(k) = self.shown.iter().position(|&i| self.data.photos[i].photo.id == id) {
                    sh.pending = Some(self.develop_action(k));
                }
            }
        });
    }

    /// Develop the grid's photos (as filtered), starting at grid place `k`.
    fn develop_action(&self, k: usize) -> Action {
        Action::Develop { list: self.shown.iter().map(|&i| self.data.photos[i].photo.clone()).collect(), at: k }
    }

    /// Takes in a rating made in Culling, so the grid shows it without a refresh.
    pub fn rated(&mut self, id: &str, n: i32) {
        if let Some(e) = self.data.photos.iter_mut().find(|e| e.photo.id == id) {
            e.photo.rating = Some(n);
            self.save_at = Some(Instant::now());
        }
    }
}

fn facet_combo(ui: &mut Ui, id: &str, any: &str, value: &mut String, items: &[(String, usize)], label: impl Fn(&str) -> String) {
    let shown = if value.is_empty() {
        any.to_string()
    } else if id == "lib-date" {
        date_label(value)
    } else {
        value.clone()
    };
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(100.0).height(360.0).show_ui(ui, |ui| {
        ui.selectable_value(value, String::new(), any);
        for (k, n) in items {
            ui.selectable_value(value, k.clone(), format!("{}  ({n})", label(k)));
        }
    });
}

pub fn base_name(p: &str) -> String {
    Path::new(p).file_name().map_or(p.to_string(), |n| n.to_string_lossy().to_string())
}

/// The same folder, whatever the slashes or letter case (Windows paths).
pub fn same_folder(a: &str, b: &str) -> bool {
    let k = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_lowercase();
    k(a) == k(b)
}
