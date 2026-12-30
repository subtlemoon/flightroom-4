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

/// A grid cell (picture and caption), as 3.x photolib CELL.
const CELL: f32 = 172.0;

enum Msg {
    Progress(String, usize, usize),
    Done(Result<Data, String>, Vec<String>),
}

pub enum Action {
    /// Open this photo in Culling, in its folder.
    Cull { folder: String, id: String },
    /// Develop these photos, starting at the given one.
    Develop { list: Vec<Photo>, at: usize },
    /// Open this photo in Astro, or stack several.
    Astro(Vec<PathBuf>),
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
    /// The folder whose "Remove from library?" is open.
    confirm_remove: Option<String>,
    /// The grid's columns, for the arrow keys.
    cols: usize,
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
            confirm_remove: None,
            cols: 1,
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
        // 3.x .lib: 220 px of sources, the grid, 260 px of info (always there).
        egui::Panel::left("lib-side").exact_size(220.0).frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(8, 12))).show(ui, |ui| self.side(ui, sh));
        egui::Panel::right("lib-info").exact_size(260.0).frame(egui::Frame::new().fill(BG).inner_margin(14)).show(ui, |ui| self.info(ui, sh));
        egui::Panel::top("lib-bar").exact_size(64.0).frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 12, right: 16, top: 0, bottom: 0 })).show(ui, |ui| self.bar(ui, sh));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(6, 0))).show(ui, |ui| {
            if let Some(a) = self.grid(ui, sh) {
                action = Some(a);
            }
        });
        self.remove_dialog(ui, sh);
        if action.is_none() {
            action = self.keys(ui, sh);
        }
        action
    }

    fn side(&mut self, ui: &mut Ui, sh: &mut Shared) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let all = self.data.photos.len();
            let on_all = sh.cfg.library.source == Source::All;
            if lib_src(ui, Some("library"), "All photos", on_all, Some(all), false).clicked() {
                self.set_source(sh, Source::All);
            }
            if lib_head(ui, "Folders", Some("Add a folder")) {
                self.pick_folder(sh);
            }
            let folders = self.data.folders.clone();
            for f in &folders {
                let n = self.data.photos.iter().filter(|e| e.folder.eq_ignore_ascii_case(&f.path)).count();
                let on = matches!(&sh.cfg.library.source, Source::Folder(p) if p.eq_ignore_ascii_case(&f.path));
                let r = lib_src(ui, Some("folder"), &base_name(&f.path), on, Some(n), false).on_hover_text(&f.path);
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
                widgets::context_menu(&r, |ui| {
                    widgets::menu_head(ui, &base_name(&f.path));
                    if widgets::Item::new("Read again").icon("refresh").enabled(self.rx.is_none()).show(ui) {
                        self.index(sh, vec![f.path.clone()], Some(f.subfolders));
                    }
                    if widgets::Item::new("Include subfolders").checked(f.subfolders).enabled(self.rx.is_none()).show(ui) {
                        self.index(sh, vec![f.path.clone()], Some(!f.subfolders));
                    }
                    if widgets::Item::new("Open in Culling").icon("photo").show(ui) {
                        sh.pending = Some(Action::Cull { folder: f.path.clone(), id: String::new() });
                    }
                    if widgets::Item::new(crate::native::SHOW_IN).icon("folder").show(ui) {
                        crate::cull::reveal(&Path::new(&f.path).join(".").to_string_lossy());
                    }
                    widgets::menu_sep(ui);
                    if widgets::Item::new("Remove from library…").icon("trash").danger().show(ui) {
                        self.confirm_remove = Some(f.path.clone());
                    }
                });
            }
            if folders.is_empty() {
                lib_note(ui, "Add the folders your photos are in. They stay where they are; the Library only reads them.");
            }
            if cfg!(target_os = "linux") {
                ui.add_space(6.0);
                let r = ui.add(egui::TextEdit::singleline(&mut self.typed).hint_text("Folder path").desired_width(f32::INFINITY).margin(egui::Margin::symmetric(8, 5)));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !self.typed.is_empty() {
                    let f = std::mem::take(&mut self.typed);
                    self.add_folder(sh, f);
                }
            }
            let kws = facets(self.data.photos.iter()).keywords;
            if !kws.is_empty() {
                lib_head(ui, "Keywords", None);
                for (k, n) in kws {
                    let on = matches!(&sh.cfg.library.source, Source::Keyword(x) if x.eq_ignore_ascii_case(&k));
                    if lib_src(ui, None, &k, on, Some(n), true).clicked() {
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

    fn pick_folder(&mut self, sh: &mut Shared) {
        if self.rx.is_some() {
            return;
        }
        if let Some(f) = crate::app::pick_folder() {
            self.add_folder(sh, f);
        }
    }

    /// "Remove … from the library?" (3.x removeFolder's confirm).
    fn remove_dialog(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let Some(path) = self.confirm_remove.clone() else { return };
        let mut close = false;
        let m = egui::Modal::new(egui::Id::unique("lib-remove")).frame(egui::Frame::popup(ui.style()).inner_margin(24)).show(ui.ctx(), |ui| {
            ui.set_width(400.0);
            ui.label(egui::RichText::new(format!("Remove {} from the library?", base_name(&path))).font(theme::semibold(16.0)).color(TEXT));
            ui.add_space(8.0);
            ui.label(egui::RichText::new("Its photos leave the Library. Nothing is deleted from your disk.").size(13.0).color(TEXT2));
            ui.add_space(20.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::btn(ui, None, "Remove", widgets::Kind::Danger, false).clicked() {
                    catalog::remove_folder(&mut self.data, &path);
                    if matches!(&sh.cfg.library.source, Source::Folder(p) if p.eq_ignore_ascii_case(&path)) {
                        sh.cfg.library.source = Source::All;
                        sh.cfg.save();
                    }
                    self.selected.clear();
                    self.dirty = true;
                    self.save_at = Some(Instant::now() - Duration::from_secs(5));
                    close = true;
                }
                if widgets::btn(ui, None, "Cancel", widgets::Kind::Normal, false).clicked() {
                    close = true;
                }
            });
        });
        if close || m.should_close() {
            self.confirm_remove = None;
        }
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

    fn filtered(v: &View) -> bool {
        !v.q.is_empty() || !v.camera.is_empty() || !v.lens.is_empty() || !v.date.is_empty() || !(v.stars == "all" || v.stars.is_empty()) || !v.edited.is_empty()
    }

    fn clear_filters(&mut self, sh: &mut Shared) {
        let v = &mut sh.cfg.library;
        v.q.clear();
        v.camera.clear();
        v.lens.clear();
        v.date.clear();
        v.stars = "all".into();
        v.edited.clear();
        sh.cfg.save();
        self.dirty = true;
    }

    /// 3.x lib-bar: the source and its count, search, Camera / Lens / Date / Stars / Edited, the sort, refresh.
    fn bar(&mut self, ui: &mut Ui, sh: &mut Shared) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let v = &sh.cfg.library;
            let title = match &v.source {
                Source::Folder(p) => base_name(p),
                Source::Keyword(k) => k.clone(),
                _ => "All photos".into(),
            };
            let filtered = Self::filtered(v);
            let in_source = if filtered {
                let src = View { source: v.source.clone(), sort: "name".into(), ..Default::default() };
                filter_photos(&self.data.photos, &src).len()
            } else {
                self.shown.len()
            };
            let n = self.shown.len();
            let sub = match &self.busy {
                Some((f, d, t)) => format!("Reading {}… {} of {}", base_name(f), d + 1, t),
                None if self.rx.is_some() => "Reading folders…".to_string(),
                None => {
                    let mut s = format!("{n}{} photo{}", if filtered { format!(" of {in_source}") } else { String::new() }, if n == 1 { "" } else { "s" });
                    if !self.selected.is_empty() {
                        s += &format!(" · {} selected", self.selected.len());
                    }
                    s
                }
            };
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add_space(14.0);
                ui.label(egui::RichText::new(&title).size(15.0).color(TEXT));
                ui.label(egui::RichText::new(sub).size(12.0).color(MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let can = self.rx.is_none() && !self.data.folders.is_empty();
                if ui.add_enabled_ui(can, |ui| widgets::icon_btn(ui, "refresh", "Read every folder again", false, 32.0, 16.0)).inner.clicked() {
                    self.index(sh, Vec::new(), None);
                }
                if filtered && widgets::btn(ui, None, "Clear", widgets::Kind::Ghost, true).clicked() {
                    self.clear_filters(sh);
                }
                let before = format!("{:?}", sh.cfg.library);
                let v = &mut sh.cfg.library;
                let sort = SORTS.iter().find(|(k, _)| *k == v.sort).map_or("Newest first", |(_, l)| l);
                bar_dd("lib-sort", sort, false, "Sort").show_ui(ui, |ui| {
                    for (k, l) in SORTS {
                        if widgets::Item::new(l).checked(v.sort == *k).show(ui) {
                            v.sort = k.to_string();
                        }
                    }
                });
                let edited = match v.edited.as_str() {
                    "yes" => "Edited",
                    "no" => "Not edited",
                    _ => "Edited",
                };
                bar_dd("lib-edited", edited, !v.edited.is_empty(), "Edited in Develop or not").show_ui(ui, |ui| {
                    for (k, l) in [("", "Edited or not"), ("yes", "Edited"), ("no", "Not edited")] {
                        if widgets::Item::new(l).checked(v.edited == k).show(ui) {
                            v.edited = k.into();
                        }
                    }
                });
                let any_stars = v.stars == "all" || v.stars.is_empty();
                let stars = if any_stars {
                    "Stars".to_string()
                } else if v.stars == "rated" {
                    "Rated".into()
                } else if v.stars == "unrated" {
                    "Unrated".into()
                } else {
                    star_filters().into_iter().find(|(k, _)| *k == v.stars).map_or("Stars".into(), |(_, l)| l)
                };
                bar_dd("lib-stars", &stars, !any_stars, "Stars").show_ui(ui, |ui| {
                    let mut opts = vec![("all".to_string(), "Any stars".to_string()), ("rated".into(), "Rated".into()), ("unrated".into(), "Unrated".into())];
                    opts.extend(star_filters());
                    for (k, l) in opts {
                        if widgets::Item::new(&l).checked(v.stars == k || (k == "all" && v.stars.is_empty())).show(ui) {
                            v.stars = k;
                        }
                    }
                });
                facet_dd(ui, "lib-date", "Date", "Any date", &mut v.date, &self.facets.dates, |s| if s.len() == 4 { s.to_string() } else { format!("   {}", date_label(s)) });
                facet_dd(ui, "lib-lens", "Lens", "Any lens", &mut v.lens, &self.facets.lenses, |s| s.to_string());
                facet_dd(ui, "lib-camera", "Camera", "Any camera", &mut v.camera, &self.facets.cameras, |s| s.to_string());
                search_box(ui, &mut v.q);
                if format!("{:?}", sh.cfg.library) != before {
                    sh.cfg.save();
                    self.dirty = true;
                }
            });
        });
    }

    fn grid(&mut self, ui: &mut Ui, sh: &mut Shared) -> Option<Action> {
        if self.data.photos.is_empty() && self.rx.is_none() {
            hero(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), Sense::hover());
                ui.painter().rect(r, CornerRadius::same(16), widgets::PANEL2, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
                theme::icon("library", 40.0, TEXT2).paint_at(ui, egui::Rect::from_center_size(r.center(), egui::vec2(40.0, 40.0)));
                ui.add_space(4.0);
                ui.label(egui::RichText::new("All your photos, in one place").font(theme::semibold(20.0)).color(TEXT));
                ui.label(egui::RichText::new("Add your photo folders to search them all at once by camera, lens, date, stars or keywords.").size(14.0).color(MUTED));
                if widgets::btn(ui, Some("folder"), "Add a folder", widgets::Kind::Primary, false).clicked() {
                    self.pick_folder(sh);
                }
            });
            return None;
        }
        if self.shown.is_empty() {
            let filtered = Self::filtered(&sh.cfg.library);
            let mut clear = false;
            hero(ui, |ui| {
                let t = if self.rx.is_some() { "Reading the Library…" } else { "No photos match" };
                ui.label(egui::RichText::new(t).font(theme::semibold(20.0)).color(TEXT));
                if filtered && self.rx.is_none() && widgets::btn(ui, None, "Clear the filters", widgets::Kind::Normal, true).clicked() {
                    clear = true;
                }
            });
            if clear {
                self.clear_filters(sh);
            }
            return None;
        }
        let ctx = ui.ctx().clone();
        let width = ui.available_width();
        let cols = ((width / CELL).floor() as usize).max(1);
        let cell_w = width / cols as f32;
        let rows = self.shown.len().div_ceil(cols);
        let mut action = None;
        let mut clicked: Option<(usize, egui::Modifiers, bool)> = None;
        let mut menu_act: Option<(usize, &'static str)> = None;
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if std::mem::take(&mut self.scroll_to_focus) {
            if let Some(f) = self.focus {
                let row = (f / cols) as f32 * CELL;
                let off = ctx.data(|d| d.get_temp::<f32>(egui::Id::unique("lib-off"))).unwrap_or(0.0);
                let h = ui.available_height();
                if row < off || row + CELL > off + h {
                    area = area.vertical_scroll_offset((row - h / 2.0 + CELL / 2.0).max(0.0));
                }
            }
        }
        self.cols = cols;
        let out = area.show_rows(ui, CELL, rows, |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for row in range {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(width, CELL), Sense::hover());
                for c in 0..cols {
                    let k = row * cols + c;
                    let Some(&i) = self.shown.get(k) else { break };
                    let e = &self.data.photos[i];
                    // .lib-cell: 6 px in; the picture well, 4 px, a 16 px caption.
                    let cell = egui::Rect::from_min_size(egui::pos2(rect.left() + c as f32 * cell_w, rect.top()), egui::vec2(cell_w, CELL)).shrink(6.0);
                    let resp = ui.interact(cell, ui.scope_id().with(("lib-cell", k)), Sense::click());
                    let picked = self.selected.contains(&e.photo.id);
                    let p = ui.painter();
                    let well = egui::Rect::from_min_max(cell.min, egui::pos2(cell.right(), cell.bottom() - 20.0));
                    let fill = if picked {
                        egui::Color32::from_gray(0x3a)
                    } else if resp.hovered() {
                        egui::Color32::from_gray(0x33)
                    } else {
                        BG2
                    };
                    p.rect_filled(well, CornerRadius::same(R), fill);
                    let inner = egui::Rect::from_center_size(well.center(), well.size() * 0.92);
                    if let Some(t) = sh.images.thumb(&ctx, &e.photo) {
                        let a = t.size[0] as f32 / t.size[1] as f32;
                        let s = (inner.width() / a).min(inner.height());
                        t.paint(&p.with_clip_rect(well.intersect(p.clip_rect())), egui::Rect::from_center_size(inner.center(), egui::vec2(s * a, s)));
                    } else if sh.images.failed(&e.photo.id, Kind::Thumb) {
                        p.text(well.center(), Align2::CENTER_CENTER, "No preview", FontId::proportional(12.0), FAINT);
                    }
                    if let Some(n) = e.photo.copy {
                        let g = p.layout_no_wrap(format!("Copy {n}"), FontId::proportional(10.0), TEXT);
                        let r = egui::Rect::from_min_size(well.left_top() + egui::vec2(6.0, 6.0), g.size() + egui::vec2(10.0, 4.0));
                        p.rect_filled(r, CornerRadius::same(4), egui::Color32::from_black_alpha(150));
                        p.galley(r.min + egui::vec2(5.0, 2.0), g, TEXT);
                    }
                    if picked {
                        p.rect_stroke(well, CornerRadius::same(R), Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
                    }
                    let cap_y = cell.bottom() - 8.0;
                    let r = entry_rating(e);
                    let mut stars_w = 0.0;
                    if r > 0 {
                        let g = p.layout_no_wrap("★".repeat(r as usize), FontId::proportional(11.0), STAR);
                        stars_w = g.size().x + 6.0;
                        p.galley(egui::pos2(cell.right() - 2.0 - g.size().x, cap_y - g.size().y / 2.0), g, STAR);
                    }
                    let mut job = egui::text::LayoutJob::simple_singleline(stem_label(&e.photo), FontId::proportional(11.0), TEXT2);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(cell.width() - 4.0 - stars_w);
                    let g = p.layout_job(job);
                    p.galley(egui::pos2(cell.left() + 2.0, cap_y - g.size().y / 2.0), g, TEXT2);
                    if resp.double_clicked() {
                        clicked = Some((k, egui::Modifiers::NONE, true));
                    } else if resp.clicked() {
                        clicked = Some((k, ui.input(|i| i.modifiers), false));
                    }
                    let resp = resp.on_hover_text(format!("{}\n{}", e.photo.label(), e.folder));
                    if resp.secondary_clicked() && !picked {
                        clicked = Some((k, egui::Modifiers::NONE, false));
                    }
                    let many = picked && self.selected.len() > 1;
                    let n_sel = self.selected.len();
                    let head = if many { format!("{n_sel} photos") } else { stem_label(&e.photo) };
                    widgets::context_menu(&resp, |ui| {
                        widgets::menu_head(ui, &head);
                        if !many {
                            if widgets::Item::new("Open in Culling").icon("photo").hint("Enter").show(ui) {
                                menu_act = Some((k, "cull"));
                            }
                            if widgets::Item::new("Open in Develop").icon("develop").hint("D").show(ui) {
                                menu_act = Some((k, "develop"));
                            }
                            widgets::menu_sep(ui);
                            if widgets::Item::new(crate::native::SHOW_IN).icon("folder").show(ui) {
                                menu_act = Some((k, "reveal"));
                            }
                        } else if widgets::Item::new("Open in Develop").icon("develop").hint("D").show(ui) {
                            menu_act = Some((k, "develop"));
                        }
                    });
                }
            }
        });
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("lib-off"), out.state.clamped_offset().y));
        if let Some((k, m, open)) = clicked {
            if open {
                action = Some(self.cull_action(k));
            } else {
                self.click(k, m);
            }
        }
        if let Some((k, what)) = menu_act {
            match what {
                "cull" => action = Some(self.cull_action(k)),
                "develop" => action = Some(self.develop_action(k)),
                _ => crate::cull::reveal(&flightroom_core::library::photo_file(&self.data.photos[self.shown[k]].photo.id)),
            }
        }
        action
    }

    fn cull_action(&self, k: usize) -> Action {
        let id = self.data.photos[self.shown[k]].photo.id.clone();
        let folder = Path::new(flightroom_core::library::photo_file(&id)).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        Action::Cull { folder, id }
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

    /// 3.x photolib's keys: Ctrl+A, Esc, Enter (Culling), D (Develop), the rating keys from Settings;
    /// and the arrows, which move the pick through the grid.
    fn keys(&mut self, ui: &mut Ui, sh: &mut Shared) -> Option<Action> {
        if ui.ctx().memory(|m| m.focused().is_some()) || self.shown.is_empty() || self.confirm_remove.is_some() || egui::Popup::is_any_open(ui.ctx()) {
            return None;
        }
        let cols = self.cols.max(1) as isize;
        let ev = ui.input(|i| i.events.clone());
        for e in ev {
            let egui::Event::Key { key, pressed: true, repeat, modifiers, .. } = e else { continue };
            if modifiers.command && key == Key::A {
                self.selected = self.shown.iter().map(|&i| self.data.photos[i].photo.id.clone()).collect();
                continue;
            }
            if modifiers.command || modifiers.alt {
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
            if key == Key::Escape {
                self.selected.clear();
                continue;
            }
            if self.selected.is_empty() {
                continue;
            }
            let at = self.focus.filter(|&f| self.selected.contains(&self.data.photos[self.shown[f]].photo.id)).or_else(|| self.shown.iter().position(|&i| self.selected.contains(&self.data.photos[i].photo.id)));
            match key {
                Key::Enter => {
                    if let Some(f) = at {
                        return Some(self.cull_action(f));
                    }
                }
                Key::D => {
                    if let Some(f) = at {
                        return Some(self.develop_action(f));
                    }
                }
                _ => {
                    let name = key.name();
                    let r = sh.cfg.keys.iter().take(6).position(|k| k == name).map(|i| if i == 5 { 0 } else { i as i32 + 1 });
                    if let Some(n) = r.filter(|_| !repeat) {
                        self.rate(sh, n);
                    }
                }
            }
        }
        None
    }

    /// 3.x Info: the picked photo's details, its stars, keywords, and where to open it.
    fn info(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let picked: Vec<usize> = self.shown.iter().copied().filter(|&i| self.selected.contains(&self.data.photos[i].photo.id)).collect();
        if picked.is_empty() {
            lib_note(ui, &crate::native::t("Pick a photo to see its details, rate it and add keywords. Ctrl+click or Shift+click picks several."));
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let one = (picked.len() == 1).then(|| self.data.photos[picked[0]].clone());
            let title = one.as_ref().map_or(format!("{} photos", picked.len()), |e| stem_label(&e.photo));
            ui.add(egui::Label::new(egui::RichText::new(title).font(theme::semibold(14.0)).color(TEXT)).wrap());
            if let Some(e) = &one {
                let settings = [
                    e.shot.focal_length.map(|f| format!("{}mm", f.round())),
                    e.shot.exposure.filter(|t| *t > 0.0).map(widgets::shutter),
                    e.shot.f_number.map(|f| format!("f/{}", (f * 10.0).round() / 10.0)),
                    e.shot.iso.map(|i| format!("ISO {}", i.round())),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("  ·  ");
                let rows: Vec<(&str, String)> = [
                    ("Camera", camera_of(&e.shot)),
                    ("Lens", e.shot.lens.clone().unwrap_or_default()),
                    ("Taken", e.shot.taken_at.as_deref().filter(|t| t.len() >= 16).map(|t| format!("{}-{}-{} {}", &t[0..4], &t[5..7], &t[8..10], &t[11..16])).unwrap_or_default()),
                    ("Settings", settings),
                    ("Folder", e.folder.clone()),
                ]
                .into_iter()
                .filter(|(_, v)| !v.is_empty())
                .collect();
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (k, v) in rows {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (r, _) = ui.allocate_exact_size(egui::vec2(64.0, 16.0), Sense::hover());
                            ui.painter().text(r.left_center(), Align2::LEFT_CENTER, k, FontId::proportional(12.0), MUTED);
                            ui.add(egui::Label::new(egui::RichText::new(&v).size(12.0).color(TEXT2)).truncate()).on_hover_text(&v);
                        });
                    }
                });
            }
            lib_sec(ui, "Stars");
            let ratings: Vec<i32> = picked.iter().map(|&i| entry_rating(&self.data.photos[i])).collect();
            let rating = ratings.iter().all(|r| *r == ratings[0]).then_some(ratings[0]);
            if let Some(n) = rate_pill(ui, rating, &sh.cfg.keys) {
                self.rate(sh, if Some(n) == rating { 0 } else { n });
            }
            lib_sec(ui, "Keywords");
            let mut all: Vec<String> = Vec::new();
            for &i in &picked {
                for k in &self.data.photos[i].photo.keywords {
                    if !all.iter().any(|x| x.eq_ignore_ascii_case(k)) {
                        all.push(k.clone());
                    }
                }
            }
            if all.is_empty() {
                ui.label(egui::RichText::new("None yet").size(12.0).color(MUTED));
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    for k in &all {
                        egui::Frame::new().fill(SEL).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| ui.label(egui::RichText::new(k).size(12.0).color(TEXT)));
                    }
                });
            }
            ui.label(egui::RichText::new("Keywords come from the photos' sidecars, where Lightroom writes them.").size(12.0).color(MUTED));
            if one.is_some() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let k = self.shown.iter().position(|&i| i == picked[0]).unwrap_or(0);
                    if widgets::btn(ui, Some("photo"), "Culling", widgets::Kind::Normal, true).on_hover_text("Open in Culling (Enter)").clicked() {
                        sh.pending = Some(self.cull_action(k));
                    }
                    if widgets::btn(ui, Some("develop"), "Develop", widgets::Kind::Primary, true).on_hover_text("Open in Develop (D)").clicked() {
                        sh.pending = Some(self.develop_action(k));
                    }
                });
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

/// A bar dropdown (.lib-bar .dd): 30 px, 13 px, muted until a filter is set, at most 150 wide.
fn bar_dd(id: &str, text: &str, on: bool, tip: &str) -> widgets::Dd {
    let d = widgets::Dd::from_id_salt(id.to_string()).selected_text(text.to_string()).size(30.0, 13.0).on(on).tip(tip).height(360.0);
    if text.chars().count() > 14 {
        d.width(150.0)
    } else {
        d
    }
}

/// Camera / Lens / Date: the bare name until one is picked, then the pick.
fn facet_dd(ui: &mut Ui, id: &str, name: &str, any: &str, value: &mut String, items: &[(String, usize)], label: impl Fn(&str) -> String) {
    let shown = if value.is_empty() {
        name.to_string()
    } else if id == "lib-date" {
        date_label(value)
    } else {
        value.clone()
    };
    bar_dd(id, &shown, !value.is_empty(), name).show_ui(ui, |ui| {
        if widgets::Item::new(any).checked(value.is_empty()).show(ui) {
            value.clear();
        }
        for (k, n) in items {
            let l = label(k);
            let h = n.to_string();
            if widgets::Item::new(&l).hint(&h).checked(value == k).show(ui) {
                *value = k.clone();
            }
        }
    });
}

/// .search.lib-search: a 30 px box with the search icon; Esc empties it.
fn search_box(ui: &mut Ui, q: &mut String) {
    let w = 232.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 30.0), Sense::hover());
    let id = egui::Id::unique("lib-search");
    let focused = ui.ctx().memory(|m| m.has_focus(id));
    ui.painter().rect(rect, CornerRadius::same(R2), BG2, Stroke::new(1.0, if focused { white(140) } else { LINE2 }), egui::StrokeKind::Inside);
    theme::icon("search", 14.0, MUTED).paint_at(ui, egui::Rect::from_center_size(egui::pos2(rect.left() + 18.0, rect.center().y), egui::vec2(14.0, 14.0)));
    let inner = egui::Rect::from_min_max(egui::pos2(rect.left() + 32.0, rect.top()), egui::pos2(rect.right() - 8.0, rect.bottom()));
    let r = ui.put(
        inner,
        egui::TextEdit::singleline(q).id(id).frame(egui::Frame::NONE).hint_text(egui::RichText::new("Search names, keywords, camera…").color(MUTED)).font(FontId::proportional(13.0)).vertical_align(egui::Align::Center).desired_width(inner.width()),
    );
    if r.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
        q.clear();
        r.surrender_focus();
    }
}

/// .lib-src: a 30 px row (26 px small) with an icon, the name and a count.
fn lib_src(ui: &mut Ui, icon: Option<&str>, label: &str, on: bool, count: Option<usize>, small: bool) -> egui::Response {
    let h = if small { 26.0 } else { 30.0 };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::click());
    let hot = resp.hovered();
    let p = ui.painter();
    if on || hot {
        p.rect_filled(rect, CornerRadius::same(R), SEL);
    }
    let mut x = rect.left() + 8.0;
    if let Some(i) = icon {
        theme::icon(i, 15.0, MUTED).paint_at(ui, egui::Rect::from_center_size(egui::pos2(x + 7.5, rect.center().y), egui::vec2(15.0, 15.0)));
        x += 23.0;
    }
    let mut right = rect.right() - 8.0;
    if let Some(n) = count {
        let g = p.layout_no_wrap(n.to_string(), FontId::proportional(11.0), FAINT);
        right -= g.size().x;
        p.galley(egui::pos2(right, rect.center().y - g.size().y / 2.0), g, FAINT);
        right -= 8.0;
    }
    let font = if on && !small { theme::semibold(13.0) } else { FontId::proportional(if small { 12.0 } else { 13.0 }) };
    let color = if on || hot { TEXT } else { TEXT2 };
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(10.0));
    let g = p.layout_job(job);
    p.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// .lib-head: a 12 px heading with a tiny + on the right; true when the + is clicked.
fn lib_head(ui: &mut Ui, text: &str, add: Option<&str>) -> bool {
    ui.add_space(14.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::hover());
    let r = rect.shrink2(egui::vec2(8.0, 0.0));
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, text, theme::semibold(12.0), TEXT2);
    ui.add_space(4.0);
    let Some(tip) = add else { return false };
    let b = egui::Rect::from_center_size(egui::pos2(r.right() - 10.0, r.center().y), egui::vec2(22.0, 22.0));
    let resp = ui.interact(b, ui.id().with(("lib-head", text)), Sense::click());
    widgets::paint_icon_btn(ui, b, &resp, "plus", false, 14.0, true);
    resp.on_hover_text(tip).clicked()
}

fn lib_note(ui: &mut Ui, text: &str) {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
        ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(MUTED).line_height(Some(17.5))).wrap());
    });
}

/// .lib-sec: 12 px semibold, 10 px above.
fn lib_sec(ui: &mut Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(egui::RichText::new(text).font(theme::semibold(12.0)).color(TEXT));
}

/// .stars.lib-rate: five 20 px stars on a 34 px well-coloured pill; a click gives that many.
fn rate_pill(ui: &mut Ui, rating: Option<i32>, keys: &[String]) -> Option<i32> {
    let w = 5.0 * 24.0 + 16.0 + if rating.is_none() { 44.0 } else { 0.0 };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 34.0), Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(17), WELL, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    let mut out = None;
    let hover = (1..=5).find(|n| {
        let r = egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0 + (*n as f32 - 1.0) * 24.0, rect.top()), egui::vec2(24.0, 34.0));
        ui.rect_contains_pointer(r)
    });
    for n in 1..=5 {
        let r = egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0 + (n as f32 - 1.0) * 24.0, rect.top()), egui::vec2(24.0, 34.0));
        let resp = ui.interact(r, ui.id().with(("lib-rate", n)), Sense::click());
        let lit = match hover {
            Some(h) => n <= h,
            None => rating.is_some_and(|v| n <= v),
        };
        let c = if lit { STAR } else { white(56) };
        ui.painter().text(r.center(), Align2::CENTER_CENTER, "★", FontId::proportional(20.0), c);
        let key = keys.get(n as usize - 1).cloned().unwrap_or_else(|| n.to_string());
        if resp.on_hover_text(format!("{n} star{} (key {key})", if n > 1 { "s" } else { "" })).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            out = Some(n);
        }
    }
    if rating.is_none() {
        ui.painter().text(egui::pos2(rect.left() + 8.0 + 5.0 * 24.0 + 4.0, rect.center().y), Align2::LEFT_CENTER, "mixed", FontId::proportional(12.0), MUTED);
    }
    out
}

/// .hero-empty: centred, 480 wide, 64 px down, 12 px between.
fn hero(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    ui.add_space(84.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(480.0);
        ui.spacing_mut().item_spacing.y = 12.0;
        body(ui);
    });
}

/// A photo's name as 3.x shows it: without the extension (and a virtual copy's number).
fn stem_label(p: &Photo) -> String {
    let stem = Path::new(&p.name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.name.clone());
    match p.copy {
        Some(n) => format!("{stem} · Copy {n}"),
        None => stem,
    }
}

pub fn base_name(p: &str) -> String {
    Path::new(p).file_name().map_or(p.to_string(), |n| n.to_string_lossy().to_string())
}

/// The same folder, whatever the slashes or letter case (Windows paths).
pub fn same_folder(a: &str, b: &str) -> bool {
    let k = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_lowercase();
    k(a) == k(b)
}
