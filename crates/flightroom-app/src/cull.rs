//! Culling (3.x src/components/cull.jsx): one photo big, the filmstrip below,
//! stars from the keyboard, saved where 3.x and Lightroom read them.

use crate::app::Shared;
use crate::autorate::AutoRate;
use crate::images::Kind;
use crate::theme::{self, *};
use crate::widgets;
use egui::{Align2, CornerRadius, FontId, Key, Sense, Stroke, Ui};
use flightroom_core::autorate::{subject_group, subject_name, subject_order, SUBJECT_GROUPS};
use flightroom_core::catalog::{in_filter, star_filters};
use flightroom_core::library::{self, list_dirs, Photo};
use flightroom_core::photolib::PhotoInfo;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// Neighbours decoded in advance, in this order.
const AHEAD: [isize; 5] = [1, 2, -1, 3, -2];
const CELL: f32 = 96.0;
const STRIP: f32 = 112.0;

pub const ORDERS: &[(&str, &str)] = &[
    ("name", "Name"),
    ("oldest", "Date and time, oldest first"),
    ("newest", "Date and time, newest first"),
    ("largest", "File size, largest first"),
    ("smallest", "File size, smallest first"),
];

struct Zoom {
    /// The photo point at the stage's centre, in fractions of the upright photo.
    cx: f32,
    cy: f32,
}

pub struct Cull {
    pub folder: Option<String>,
    photos: Vec<Photo>,
    meta: HashMap<String, PhotoInfo>,
    /// The photos shown (filtered and in order), as indexes into `photos`.
    shown: Vec<usize>,
    /// Position in `shown`.
    cur: usize,
    selected: HashSet<String>,
    anchor: Option<usize>,
    zoom: Option<Zoom>,
    full_held: Option<(String, Instant)>,
    scan: Option<Receiver<Result<Vec<Photo>, String>>>,
    meta_rx: Option<Receiver<Vec<(String, PhotoInfo)>>>,
    error: Option<String>,
    confirm_delete: Option<Vec<String>>,
    scroll_strip: bool,
    export: Option<crate::export_dialog::ExportDialog>,
    /// The photo to show once the folder is read (opened from the Library).
    want: Option<String>,
    /// Culling's home page: sibling folders of the recent ones, by parent.
    siblings: Option<Vec<(String, Vec<String>)>>,
    typed: String,
    show_focus: bool,
    /// Auto-rate: measurements, suggestions, a run.
    pub ar: AutoRate,
    /// "all", "sort" (grouped by subject) or a subject group's key (only those).
    subject_view: String,
}

impl Cull {
    pub fn new() -> Self {
        Cull {
            folder: None,
            photos: Vec::new(),
            meta: HashMap::new(),
            shown: Vec::new(),
            cur: 0,
            selected: HashSet::new(),
            export: None,
            anchor: None,
            zoom: None,
            full_held: None,
            scan: None,
            meta_rx: None,
            error: None,
            confirm_delete: None,
            scroll_strip: true,
            want: None,
            siblings: None,
            typed: String::new(),
            show_focus: false,
            ar: AutoRate::default(),
            subject_view: "all".into(),
        }
    }

    /// Opens a folder (and, from the Library, one photo in it).
    pub fn open(&mut self, sh: &mut Shared, folder: &str, photo: Option<&str>) {
        let folder = library::clean(folder).to_string_lossy().to_string();
        if self.folder.as_deref() != Some(folder.as_str()) {
            sh.images.clear();
            self.photos.clear();
            self.shown.clear();
            self.meta.clear();
        }
        if self.folder.as_deref() != Some(folder.as_str()) {
            self.subject_view = "all".into();
            if sh.cfg.filter == "rejects" {
                sh.cfg.filter = "all".into();
            }
        }
        self.ar.load(&folder);
        self.folder = Some(folder.clone());
        self.want = photo.map(String::from);
        self.zoom = None;
        self.error = None;
        sh.cfg.add_recent(&folder);
        sh.cfg.save();
        self.rescan(sh);
    }

    fn rescan(&mut self, sh: &Shared) {
        let Some(folder) = self.folder.clone() else { return };
        let (tx, rx) = channel();
        let sub = sh.cfg.subfolders;
        std::thread::spawn(move || {
            let _ = tx.send(library::scan_photos(Path::new(&folder), sub));
        });
        self.scan = Some(rx);
    }

    /// Back to the folder list (Home's "All folders").
    pub fn close_folder(&mut self, sh: &mut Shared) {
        self.close(sh);
    }

    fn close(&mut self, sh: &mut Shared) {
        self.folder = None;
        self.photos.clear();
        self.shown.clear();
        self.meta.clear();
        self.selected.clear();
        self.zoom = None;
        self.siblings = None;
        sh.images.clear();
    }

    fn rating(&self, p: &Photo) -> i32 {
        p.rating.or_else(|| self.meta.get(&p.id).and_then(|m| m.file_rating)).unwrap_or(0)
    }

    fn current(&self) -> Option<&Photo> {
        self.shown.get(self.cur).map(|&i| &self.photos[i])
    }

    /// Filters and orders the photos again, keeping the current one when it's still shown.
    fn refilter(&mut self, sh: &Shared) {
        let keep = self.current().map(|p| p.id.clone());
        let filter = sh.cfg.filter.clone();
        self.ar.refresh(&self.photos);
        let mut shown: Vec<usize> = (0..self.photos.len())
            .filter(|&i| {
                let p = &self.photos[i];
                if filter == "rejects" {
                    self.ar.sug.get(&p.id).is_some_and(|s| s.stars == 1)
                } else {
                    in_filter(&filter, self.rating(p))
                }
            })
            .collect();
        let order = sh.cfg.order.as_str();
        if order != "name" {
            let key = |i: usize| -> i64 {
                let p = &self.photos[i];
                match order {
                    "oldest" | "newest" => shot_at(p, self.meta.get(&p.id)),
                    _ => p.size as i64,
                }
            };
            let up = order == "oldest" || order == "smallest";
            shown.sort_by(|&a, &b| {
                let o = key(a).cmp(&key(b));
                (if up { o } else { o.reverse() }).then(a.cmp(&b))
            });
        }
        // By subject: grouped (shot order kept within a group, not analyzed last), or one group only.
        match self.subject_view.as_str() {
            "all" => {}
            "sort" => shown.sort_by_key(|&i| subject_order(subject_group(self.ar.measured(&self.photos[i].id)))),
            g => shown.retain(|&i| subject_group(self.ar.measured(&self.photos[i].id)) == g),
        }
        self.shown = shown;
        self.cur = keep.and_then(|id| self.shown.iter().position(|&i| self.photos[i].id == id)).unwrap_or(self.cur.min(self.shown.len().saturating_sub(1)));
        self.scroll_strip = true;
    }

    fn take_messages(&mut self, sh: &mut Shared) {
        if let Some(rx) = &self.scan {
            if let Ok(res) = rx.try_recv() {
                self.scan = None;
                match res {
                    Ok(list) => {
                        let fresh = list != self.photos;
                        self.photos = list;
                        if fresh {
                            self.load_meta(sh);
                        }
                        self.refilter(sh);
                        if let Some(want) = self.want.take() {
                            if let Some(at) = self.shown.iter().position(|&i| self.photos[i].id == want) {
                                self.cur = at;
                            }
                        }
                        self.save_stats(sh);
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
        let mut got = false;
        if let Some(rx) = &self.meta_rx {
            while let Ok(batch) = rx.try_recv() {
                got = true;
                for (id, m) in batch {
                    self.meta.insert(id, m);
                }
            }
        }
        if got && (sh.cfg.order == "oldest" || sh.cfg.order == "newest" || sh.cfg.filter != "all") {
            self.refilter(sh);
        }
        self.poll(sh);
    }

    /// Auto-rate's measurements as they come in (also called from the other tabs).
    pub fn poll(&mut self, sh: &mut Shared) {
        let got = self.ar.poll();
        if got.more {
            self.ar.refresh(&self.photos);
            if self.subject_view != "all" || sh.cfg.filter == "rejects" {
                self.refilter(sh);
            }
        }
        if let Some((n, stopped)) = got.finished {
            self.ar.refresh(&self.photos);
            self.refilter(sh);
            if !stopped && n > 0 {
                let rejects = self.ar.sug.values().filter(|s| s.stars == 1).count();
                let what = format!("{n} photo{} analyzed, {rejects} likely reject{}", if n == 1 { "" } else { "s" }, if rejects == 1 { "" } else { "s" });
                sh.say(format!("Auto-rate: {what}"));
                sh.ai_done("Auto-rate is done", what);
            }
        }
    }

    /// Screenshot test: a subject view, and auto-rate's analysis.
    #[cfg(test)]
    pub fn test_auto(&mut self, ctx: &egui::Context, sh: &mut Shared, view: Option<&str>, analyze: bool) {
        if let Some(v) = view {
            self.subject_view = v.into();
            self.refilter(sh);
        }
        if analyze {
            self.analyze(ctx, sh);
        }
    }

    fn analyze(&mut self, ctx: &egui::Context, sh: &Shared) {
        self.ar.analyze(ctx, &sh.photos, &sh.ai, &self.photos);
    }

    /// Accepts auto-rate's suggestion for the photo on screen (Enter).
    fn accept(&mut self, sh: &mut Shared) {
        let Some(p) = self.current().cloned() else { return };
        let Some(stars) = self.ar.sug.get(&p.id).map(|s| s.stars) else { return };
        if !self.ar.may_rate(&p.id, self.rating(&p)) {
            return;
        }
        self.ar.applied(&[(p.id.clone(), stars)]);
        let keep = std::mem::take(&mut self.selected);
        self.rate(sh, stars);
        self.selected = keep;
    }

    /// Writes every suggestion to photos you haven't rated yourself.
    fn apply_all(&mut self, sh: &mut Shared) {
        let mut written = Vec::new();
        for i in 0..self.photos.len() {
            let p = self.photos[i].clone();
            let r = self.rating(&p);
            let Some(stars) = self.ar.sug.get(&p.id).map(|s| s.stars) else { continue };
            if stars != r && self.ar.may_rate(&p.id, r) {
                self.photos[i].rating = Some(stars);
                sh.rate(self.photos[i].clone(), stars);
                written.push((p.id.clone(), stars));
            }
        }
        self.ar.applied(&written);
        sh.say(format!("Rated {} photos", written.len()));
        self.save_stats(sh);
        self.refilter(sh);
    }

    /// Photos auto-rate would change: suggested, not rated by you, not already at the suggestion.
    fn applicable(&self) -> usize {
        self.photos.iter().filter(|p| self.ar.sug.get(&p.id).is_some_and(|s| s.stars != self.rating(p) && self.ar.may_rate(&p.id, self.rating(p)))).count()
    }

    /// Reads every photo's shooting info in the background (for the date order and the info line).
    fn load_meta(&mut self, sh: &Shared) {
        let (tx, rx) = channel();
        let ids: Vec<String> = self.photos.iter().map(|p| p.id.clone()).collect();
        let photos = sh.photos.clone();
        std::thread::spawn(move || {
            for chunk in ids.chunks(48) {
                use rayon::prelude::*;
                let batch: Vec<(String, PhotoInfo)> = chunk.par_iter().filter_map(|id| photos.info(Path::new(library::photo_file(id))).ok().map(|(_, i)| (id.clone(), i))).collect();
                if tx.send(batch).is_err() {
                    return;
                }
            }
        });
        self.meta_rx = Some(rx);
    }

    fn save_stats(&self, sh: &mut Shared) {
        if let Some(f) = &self.folder {
            let rated = self.photos.iter().filter(|p| self.rating(p) > 0).count();
            sh.cfg.stats.insert(f.to_lowercase(), crate::config::FolderStats { photos: self.photos.len(), rated, at: flightroom_core::catalog::now() });
        }
    }

    fn go(&mut self, to: isize) {
        if self.shown.is_empty() {
            return;
        }
        let n = self.shown.len() as isize;
        let to = to.clamp(0, n - 1) as usize;
        if to != self.cur {
            self.cur = to;
            self.zoom = None;
            self.scroll_strip = true;
        }
    }

    /// Rates the selection (or the photo on screen).
    fn rate(&mut self, sh: &mut Shared, n: i32) {
        let ids: Vec<String> = if self.selected.len() > 1 { self.selected.iter().cloned().collect() } else { self.current().map(|p| vec![p.id.clone()]).unwrap_or_default() };
        let mut last = None;
        for id in &ids {
            if let Some(p) = self.photos.iter_mut().find(|p| &p.id == id) {
                p.rating = Some(n);
                sh.rate(p.clone(), n);
                last = Some(p.clone());
            }
        }
        if let Some(p) = last {
            let file = Path::new(if p.rating_in == "file" { library::photo_file(&p.id) } else { &p.sidecar }).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let what = if ids.len() > 1 { format!("{} photos", ids.len()) } else { file };
            sh.say(if n > 0 { format!("{} saved to {what}", "★".repeat(n as usize)) } else { format!("Stars cleared in {what}") });
        }
        self.save_stats(sh);
        let before = self.cur;
        if sh.cfg.filter != "all" {
            self.refilter(sh);
        }
        if sh.cfg.auto_advance && self.selected.len() <= 1 && self.cur == before {
            self.go(self.cur as isize + 1);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        self.take_messages(sh);
        if self.folder.is_none() {
            self.home(ui, sh);
            return;
        }
        self.keys(ui, sh);
        egui::Panel::top("cull-bar").exact_size(64.0).frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 12, right: 16, top: 0, bottom: 0 })).show(ui, |ui| self.bar(ui, sh));
        if sh.cfg.filmstrip {
            egui::Panel::bottom("cull-strip").exact_size(STRIP).frame(egui::Frame::new().fill(BG2)).show(ui, |ui| self.filmstrip(ui, sh));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(STAGE)).show(ui, |ui| self.stage(ui, sh));
        self.delete_dialog(ui, sh);
        self.auto_dialog(ui, sh);
        if let Some(d) = &mut self.export {
            if !d.ui(ui.ctx(), sh) {
                self.export = None;
            }
        }
        // Pictures kept: the photo on screen and its neighbours.
        let mut keep = HashSet::new();
        if let Some(p) = self.current() {
            keep.insert(p.id.clone());
        }
        for d in AHEAD {
            if let Some(&i) = self.shown.get((self.cur as isize + d).max(0) as usize) {
                keep.insert(self.photos[i].id.clone());
            }
        }
        let edge = fit_edge(ui.ctx());
        sh.images.prune(&keep, edge);
        // The full-size picture goes 8 s after zooming out of it.
        if let Some((id, at)) = &self.full_held {
            let still = self.zoom.is_some() && self.current().is_some_and(|p| &p.id == id);
            if still {
                self.full_held = Some((id.clone(), Instant::now()));
            } else if at.elapsed() > Duration::from_secs(8) {
                sh.images.release_full(id);
                self.full_held = None;
            } else {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
        }
    }

    fn typing(ui: &Ui) -> bool {
        ui.ctx().memory(|m| m.focused().is_some()) || ui.ctx().egui_wants_keyboard_input()
    }

    pub fn has_photos(&self) -> bool {
        !self.shown.is_empty()
    }

    pub fn develop_list(&self) -> Option<crate::library_view::Action> {
        self.develop_action()
    }

    /// Develop the shown photos, starting at the current one.
    fn develop_action(&self) -> Option<crate::library_view::Action> {
        (!self.shown.is_empty()).then(|| crate::library_view::Action::Develop { list: self.shown.iter().map(|&i| self.photos[i].clone()).collect(), at: self.cur })
    }

    fn keys(&mut self, ui: &mut Ui, sh: &mut Shared) {
        if Self::typing(ui) || self.confirm_delete.is_some() || self.shown.is_empty() {
            return;
        }
        let (ev, cmd) = ui.input(|i| (i.events.clone(), i.modifiers.command));
        for e in ev {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = e else { continue };
            let stars = match key {
                Key::Num0 => Some(0),
                Key::Num1 => Some(1),
                Key::Num2 => Some(2),
                Key::Num3 => Some(3),
                Key::Num4 => Some(4),
                Key::Num5 => Some(5),
                _ => None,
            };
            if let Some(n) = stars.filter(|_| !modifiers.command) {
                self.rate(sh, n);
                continue;
            }
            match key {
                Key::ArrowRight | Key::ArrowDown => self.go(self.cur as isize + 1),
                Key::ArrowLeft | Key::ArrowUp => self.go(self.cur as isize - 1),
                Key::Home => self.go(0),
                Key::End => self.go(self.shown.len() as isize - 1),
                Key::Space => {
                    self.zoom = match self.zoom {
                        Some(_) => None,
                        None => Some(Zoom { cx: 0.5, cy: 0.5 }),
                    }
                }
                Key::Escape => {
                    if self.zoom.is_some() {
                        self.zoom = None;
                    } else if !self.selected.is_empty() {
                        self.selected.clear();
                    }
                }
                Key::A if cmd => {
                    self.selected = self.shown.iter().map(|&i| self.photos[i].id.clone()).collect();
                }
                Key::Delete => self.ask_delete(),
                Key::Enter if !modifiers.command => {
                    let had = self.current().and_then(|p| self.ar.sug.get(&p.id).map(|s| (s.stars, self.ar.may_rate(&p.id, self.rating(p)))));
                    if let Some((_, true)) = had {
                        self.accept(sh);
                    }
                }
                Key::E if modifiers.command && modifiers.shift => self.open_export(),
                Key::F => self.show_focus = !self.show_focus,
                Key::D if !modifiers.command => sh.pending = self.develop_action(),
                _ => {}
            }
        }
    }

    fn ask_delete(&mut self) {
        let ids: Vec<String> = if self.selected.len() > 1 { self.selected.iter().cloned().collect() } else { self.current().map(|p| vec![p.id.clone()]).unwrap_or_default() };
        if !ids.is_empty() {
            self.confirm_delete = Some(ids);
        }
    }

    fn delete_dialog(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let Some(ids) = self.confirm_delete.clone() else { return };
        let picked: Vec<&Photo> = self.photos.iter().filter(|p| ids.contains(&p.id)).collect();
        // Every file of these photos, and the sidecars of their virtual copies.
        let mut files = Vec::new();
        for p in &picked {
            files.extend(p.files());
            if p.copy.is_none() {
                for c in self.photos.iter().filter(|c| c.copy.is_some() && c.raw.is_some() && c.raw == p.raw) {
                    files.push(std::path::PathBuf::from(&c.sidecar));
                }
            }
        }
        files.dedup();
        let mut close = false;
        let mut go = false;
        let m = egui::Modal::new(egui::Id::unique("cull-delete")).frame(egui::Frame::popup(ui.style()).inner_margin(24)).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            let n = picked.len();
            ui.label(egui::RichText::new(if n == 1 { format!("Delete {}?", picked[0].label()) } else { format!("Delete {n} photos?") }).font(theme::semibold(16.0)).color(TEXT));
            ui.add_space(8.0);
            let existing = files.iter().filter(|f| f.is_file()).count();
            ui.label(widgets::dim(format!("{existing} file{} go to the Recycle Bin, where you can restore them.", if existing == 1 { "" } else { "s" })));
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::primary(ui, "Delete").clicked() {
                        go = true;
                    }
                    if widgets::button(ui, "Cancel").clicked() {
                        close = true;
                    }
                });
            });
            if ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
            }
        });
        if m.should_close() {
            close = true;
        }
        if go {
            match sh.photos.trash(&files) {
                Ok(n) => {
                    sh.say(format!("{n} file{} moved to the Recycle Bin", if n == 1 { "" } else { "s" }));
                    for id in &ids {
                        sh.images.forget(id);
                    }
                    self.photos.retain(|p| !ids.contains(&p.id));
                    self.ar.forget(&ids);
                    self.selected.clear();
                    let at = self.cur;
                    self.refilter(sh);
                    self.cur = at.min(self.shown.len().saturating_sub(1));
                    self.save_stats(sh);
                }
                Err(e) => sh.say(format!("Couldn't delete: {e}")),
            }
            close = true;
        }
        if close {
            self.confirm_delete = None;
        }
    }

    fn bar(&mut self, ui: &mut Ui, sh: &mut Shared) {
        ui.horizontal_centered(|ui| {
            if widgets::icon_button(ui, "back", "All folders").clicked() {
                self.close(sh);
                return;
            }
            let name = self.folder.as_deref().map(|f| Path::new(f).file_name().map_or(f.to_string(), |n| n.to_string_lossy().to_string())).unwrap_or_default();
            ui.vertical(|ui| {
                ui.add_space(12.0);
                ui.label(egui::RichText::new(&name).font(theme::semibold(15.0)).color(TEXT));
                let count = if self.scan.is_some() && self.photos.is_empty() {
                    "Reading the folder…".to_string()
                } else if self.shown.is_empty() {
                    format!("0 of {}", self.photos.len())
                } else {
                    format!("{} of {}", self.cur + 1, self.shown.len())
                };
                ui.label(widgets::faint(count));
            });
            ui.add_space(16.0);
            let mut f = match sh.cfg.filter.as_str() {
                "all" | "rated" | "unrated" => sh.cfg.filter.clone(),
                _ => "stars".to_string(),
            };
            if widgets::segmented(ui, &mut f, &[("all".to_string(), "All"), ("rated".to_string(), "★ Rated"), ("unrated".to_string(), "Unrated")]) {
                sh.cfg.filter = f;
                sh.cfg.save();
                self.refilter(sh);
            }
            let measured = self.ar.measured_count(&self.photos);
            let label = if sh.cfg.filter == "rejects" { "Likely rejects".to_string() } else { star_filters().into_iter().find(|(k, _)| *k == sh.cfg.filter).map_or("Stars…".to_string(), |(_, l)| l) };
            let before = sh.cfg.filter.clone();
            crate::widgets::Dd::from_id_salt("cull-stars").selected_text(label).width(140.0).show_ui(ui, |ui| {
                for (k, l) in star_filters() {
                    ui.selectable_value(&mut sh.cfg.filter, k, l);
                }
                if measured > 0 {
                    let n = self.ar.sug.values().filter(|s| s.stars == 1).count();
                    ui.selectable_value(&mut sh.cfg.filter, "rejects".to_string(), format!("Likely rejects ({n})"));
                }
            });
            if sh.cfg.filter != before {
                sh.cfg.save();
                self.refilter(sh);
            }
            ui.add_space(8.0);
            self.subject_menu(ui, sh);
            ui.add_space(8.0);
            if ui.add(egui::Button::new("Export…").min_size(egui::vec2(0.0, 28.0))).on_hover_text("Export JPEG (Ctrl+Shift+E)").clicked() {
                self.open_export();
            }
            self.auto_button(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let more = egui::containers::menu::MenuButton::from_button(egui::Button::image(theme::icon("more", 18.0, TEXT2)).frame(false).min_size(egui::vec2(32.0, 32.0)));
                more.ui(ui, |ui| {
                    ui.set_min_width(260.0);
                    if crate::widgets::check(ui, &mut sh.cfg.auto_advance, "Go to the next photo after rating").changed() {
                        sh.cfg.save();
                    }
                    if crate::widgets::check(ui, &mut self.show_focus, "Show focus points (F)").changed() {}
                    if crate::widgets::check(ui, &mut sh.cfg.subfolders, "Include subfolders").changed() {
                        sh.cfg.save();
                        self.rescan(sh);
                    }
                    if crate::widgets::check(ui, &mut sh.cfg.filmstrip, "Filmstrip").changed() {
                        sh.cfg.save();
                    }
                    ui.separator();
                    ui.label(widgets::faint("Order"));
                    for (k, l) in ORDERS {
                        if ui.radio(sh.cfg.order == *k, *l).clicked() {
                            sh.cfg.order = k.to_string();
                            sh.cfg.save();
                            self.refilter(sh);
                        }
                    }
                    ui.separator();
                    ui.label(widgets::faint("Zoom on click"));
                    ui.horizontal(|ui| {
                        for z in crate::config::ZOOM_LEVELS {
                            if ui.selectable_label(sh.cfg.zoom == z, format!("{z}%")).clicked() {
                                sh.cfg.zoom = z;
                                sh.cfg.save();
                            }
                        }
                    });
                    ui.separator();
                    if ui.button("Delete photo…").clicked() {
                        self.ask_delete();
                        ui.close();
                    }
                    if ui.button("Read the folder again").clicked() {
                        sh.images.retry();
                        self.rescan(sh);
                        ui.close();
                    }
                });
                if widgets::icon_toggle(ui, "focus", "Focus points (F)", self.show_focus).clicked() {
                    self.show_focus = !self.show_focus;
                }
                if widgets::icon_button(ui, "export", "Export comes in a later 4.0 preview").clicked() {
                    sh.say("Export comes in a later 4.0 preview. 3.x can export these photos.".into());
                }
                if widgets::icon_button(ui, "develop", "Develop (D)").clicked() {
                    sh.pending = self.develop_action();
                }
                if !self.selected.is_empty() {
                    ui.label(widgets::dim(format!("{} selected", self.selected.len())));
                }
            });
        });
    }

    /// "Subject…": all photos, sorted by subject, or one kind only (finding the missing subjects first).
    fn subject_menu(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for p in &self.photos {
            *counts.entry(subject_group(self.ar.measured(&p.id))).or_default() += 1;
        }
        let unknown = counts.get("unknown").copied().unwrap_or(0);
        let finding = self.ar.running() && self.subject_view != "all";
        let label = match self.subject_view.as_str() {
            _ if finding => {
                let r = self.ar.run.as_ref().unwrap();
                format!("Finding subjects {}/{}", r.done, r.total)
            }
            "all" => "Subject…".to_string(),
            "sort" => "Sort by subject".to_string(),
            g => format!("Only {}", subject_name(g).to_lowercase()),
        };
        let mut view = self.subject_view.clone();
        let r = crate::widgets::Dd::from_id_salt("cull-subject")
            .selected_text(label)
            .width(if finding { 170.0 } else { 140.0 })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut view, "all".to_string(), format!("All subjects ({})", self.photos.len()));
                ui.selectable_value(&mut view, "sort".to_string(), "Sort by subject");
                for (k, l) in SUBJECT_GROUPS {
                    let n = counts.get(k).copied().unwrap_or(0);
                    ui.add_enabled_ui(n > 0 || unknown > 0, |ui| {
                        ui.selectable_value(&mut view, k.to_string(), format!("Only {} ({n})", l.to_lowercase()));
                    });
                }
            })
            .response
            .on_hover_text("Sort or show photos by what they're of (people, vehicles, animals…), found by AI on this computer");
        crate::develop::ai_ring(ui, r.rect.expand(1.0), finding);
        if view != self.subject_view {
            self.subject_view = view;
            // Grouping needs every photo's subject: picking a view finds the missing ones.
            if self.subject_view != "all" && unknown > 0 {
                self.analyze(ui.ctx(), sh);
            }
            self.refilter(sh);
        }
    }

    /// The Export dialog: this photo, the selected ones, what the filter shows, or the rated ones.
    fn open_export(&mut self) {
        let Some(folder) = self.folder.clone() else { return };
        let item = |p: &Photo| crate::develop::ExportItem { photo: p.clone(), settings: None };
        let selected: Vec<Photo> = self.photos.iter().filter(|p| self.selected.contains(&p.id)).cloned().collect();
        let shown: Vec<Photo> = if self.shown.len() < self.photos.len() { self.shown.iter().map(|&i| self.photos[i].clone()).collect() } else { Vec::new() };
        let rated: Vec<Photo> = self.photos.iter().filter(|p| self.rating(p) > 0).cloned().collect();
        let this = self.current().map(item);
        self.export = Some(crate::export_dialog::ExportDialog::new(crate::export_dialog::Choices { this, selected, shown, rated, folder }));
    }

    fn auto_button(&mut self, ui: &mut Ui) {
        let label = match &self.ar.run {
            Some(r) => format!("Analyzing {}/{}", r.done, r.total),
            None => "Auto-rate".to_string(),
        };
        let r = ui.add(egui::Button::new(label).min_size(egui::vec2(0.0, 28.0))).on_hover_text("Suggests stars from sharpness, exposure and bursts, with AI finding each photo's subject");
        crate::develop::ai_ring(ui, r.rect.expand(1.0), self.ar.running());
        if r.clicked() {
            self.ar.dialog = true;
        }
    }

    /// The Auto-rate window (3.x AutoRatePanel).
    fn auto_dialog(&mut self, ui: &mut Ui, sh: &mut Shared) {
        if !self.ar.dialog {
            return;
        }
        let total = self.photos.len();
        let measured = self.ar.measured_count(&self.photos);
        let left = total - measured;
        let sug: Vec<&flightroom_core::autorate::Suggestion> = self.photos.iter().filter_map(|p| self.ar.sug.get(&p.id)).collect();
        let counts: Vec<(i32, usize)> = [4, 3, 2, 1].iter().map(|&n| (n, sug.iter().filter(|s| s.stars == n).count())).collect();
        let soft = sug.iter().filter(|s| s.soft).count();
        let dups = sug.iter().filter(|s| s.duplicate).count();
        let bursts = sug.iter().filter(|s| s.group_size > 1).map(|s| s.group).collect::<HashSet<_>>().len();
        let max = counts.iter().map(|c| c.1).max().unwrap_or(1).max(1);
        let applicable = self.applicable();
        let hand = self.photos.iter().filter(|p| !self.ar.may_rate(&p.id, self.rating(p))).count();
        #[derive(PartialEq)]
        enum Do {
            Nothing,
            Close,
            Analyze,
            Apply,
            Review,
            Reset,
            Stop,
        }
        let mut act = Do::Nothing;
        let m = egui::Modal::new(egui::Id::unique("cull-autorate")).frame(egui::Frame::popup(ui.style()).inner_margin(24)).show(ui.ctx(), |ui| {
            ui.set_width(480.0);
            ui.label(egui::RichText::new("Auto-rate").font(theme::semibold(17.0)).color(TEXT));
            ui.add_space(10.0);
            if let Some(r) = &self.ar.run {
                ui.label(widgets::dim(format!("{}… {} of {}", r.note.as_deref().filter(|n| n.ends_with('…')).unwrap_or("Looking at photos"), r.done, r.total)));
                ui.add_space(6.0);
                widgets::bar(ui, r.done as f32 / r.total.max(1) as f32, 432.0);
                ui.add_space(6.0);
                if let Some(n) = r.note.as_deref().filter(|n| !n.ends_with('…')) {
                    ui.label(widgets::faint(n));
                }
                ui.label(widgets::faint("You can close this window; it keeps going."));
            } else if measured == 0 {
                ui.label(widgets::dim("Flightroom looks at each photo's built-in preview and suggests stars:"));
                ui.add_space(6.0);
                for (b, t) in [
                    ("Subject:", "a small AI model finds what the photo is of (a kart, car, bike, person, animal) and focus is judged on that. Hover a suggestion to see what it picked."),
                    ("Sort by subject:", "once analyzed, the Subject menu groups photos into people, vehicles, animals and the rest."),
                    ("Sharpness:", "missed focus and motion blur on the subject, checked on the full-size preview, as you'd see it zoomed in. A person's is checked at the head. A blurred background is fine. Without a clear subject, the middle of the frame counts."),
                    ("Exposure:", "blown highlights, crushed shadows, very dark or bright frames."),
                    ("Bursts:", "similar shots taken seconds apart. The best one keeps its stars, and the rest get one star less."),
                ] {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(egui::RichText::new(b).color(TEXT).strong());
                        ui.label(widgets::dim(t));
                    });
                    ui.add_space(2.0);
                }
                ui.add_space(6.0);
                ui.label(widgets::faint("Nothing is changed until you accept. Photos you've rated yourself are never changed. Everything runs on this PC; the first time, the AI runtime downloads (it's shared with Develop's AI)."));
            } else {
                ui.label(widgets::dim(format!(
                    "{measured} of {total} photos analyzed{}. Found {soft} soft or blurry and {dups} extra shots in {bursts} bursts.",
                    if left > 0 { format!(" ({left} not yet)") } else { String::new() }
                )));
                ui.add_space(10.0);
                for (n, c) in &counts {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(96.0, 18.0), Sense::hover());
                        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, format!("{}{}", "★".repeat(*n as usize), if *n == 1 { " reject?" } else { "" }), FontId::proportional(12.0), if *n == 1 { MUTED } else { STAR });
                        let (b, _) = ui.allocate_exact_size(egui::vec2(300.0, 18.0), Sense::hover());
                        let bar = egui::Rect::from_min_size(egui::pos2(b.left(), b.center().y - 4.0), egui::vec2(b.width(), 8.0));
                        ui.painter().rect_filled(bar, CornerRadius::same(4), WELL);
                        let mut f = bar;
                        f.set_width(bar.width() * *c as f32 / max as f32);
                        ui.painter().rect_filled(f, CornerRadius::same(4), if *n == 1 { FAINT } else { TEXT2 });
                        ui.label(widgets::dim(c.to_string()));
                    });
                }
                ui.add_space(10.0);
                ui.label(widgets::faint(format!(
                    "★★★★ goes to the best third of the sharp keepers, ★★★ to most of the rest and ★★ to the weakest. Photos a little soft at full size get at most ★★★, soft ones ★★. Five stars are left for you to give.{} Press Enter on a photo to accept just that suggestion.",
                    if hand > 0 { format!(" {hand} photos you rated yourself won't be touched.") } else { String::new() }
                )));
            }
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.ar.running() {
                        if widgets::button(ui, "Stop").clicked() {
                            act = Do::Stop;
                        }
                        if widgets::button(ui, "Close").clicked() {
                            act = Do::Close;
                        }
                        return;
                    }
                    if measured > 0 {
                        let r = ui.add_enabled(applicable > 0, egui::Button::new(egui::RichText::new(format!("Rate {applicable} photos")).color(ACCENT_INK)).fill(ACCENT).min_size(egui::vec2(0.0, 30.0)));
                        if r.clicked() {
                            act = Do::Apply;
                        }
                        if widgets::button(ui, "Review likely rejects").clicked() {
                            act = Do::Review;
                        }
                    }
                    if left > 0 {
                        let text = if left == total { format!("Analyze {total} photos") } else { format!("Analyze {left} new photos") };
                        let r = if measured == 0 { widgets::primary(ui, &text) } else { widgets::button(ui, &text) };
                        if r.clicked() {
                            act = Do::Analyze;
                        }
                    }
                    if measured > 0 && widgets::button(ui, "Start over").clicked() {
                        act = Do::Reset;
                    }
                });
            });
        });
        if m.should_close() && act == Do::Nothing {
            act = Do::Close;
        }
        match act {
            Do::Nothing => {}
            Do::Close => self.ar.dialog = false,
            Do::Analyze => self.analyze(ui.ctx(), sh),
            Do::Apply => {
                self.apply_all(sh);
                self.ar.dialog = false;
            }
            Do::Review => {
                sh.cfg.filter = "rejects".into();
                sh.cfg.save();
                self.ar.dialog = false;
                self.refilter(sh);
            }
            Do::Reset => {
                self.ar.reset();
                self.refilter(sh);
            }
            Do::Stop => self.ar.stop(),
        }
    }

    /// Auto-rate's suggestion for the photo on screen, above the stars (3.x Suggestion).
    fn suggestion(&mut self, ui: &mut Ui, sh: &mut Shared, p: &Photo, rect: egui::Rect) {
        self.ar.hover = false;
        let Some(sug) = self.ar.sug.get(&p.id).cloned() else { return };
        let rating = self.rating(p);
        let stars = "★".repeat(sug.stars as usize);
        let may = self.ar.may_rate(&p.id, rating);
        let (label, action) = if self.ar.a.applied.get(&p.id) == Some(&rating) && rating > 0 {
            (format!("Auto-rated {stars}"), false)
        } else if rating == sug.stars {
            (format!("Matches the suggestion {stars}"), false)
        } else if !may {
            (format!("Suggested {stars} · you rated it yourself"), false)
        } else {
            (format!("Suggested {stars}{}", if sug.stars == 1 { " · likely reject" } else { "" }), true)
        };
        let why = sug.reasons.join(" · ");
        let subject = self.ar.measured(&p.id).is_some_and(|m| m.subject.is_some());
        let area = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.bottom() - 112.0), egui::vec2((rect.width() - 32.0).min(720.0), 40.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Center)));
        let frame = egui::Frame::new().fill(egui::Color32::from_black_alpha(170)).corner_radius(CornerRadius::same(R2)).inner_margin(egui::Margin::symmetric(12, 6)).stroke(Stroke::new(1.0, if sug.stars == 1 { white(40) } else { LINE }));
        let shown = frame.show(&mut child, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(label).size(13.0).color(if sug.stars == 1 { TEXT2 } else { TEXT }));
                ui.add(egui::Label::new(egui::RichText::new(why).size(12.0).color(MUTED)).truncate());
                if subject {
                    ui.label(egui::RichText::new("Subject").size(11.0).color(TEXT2)).on_hover_text("Focus was checked on this part of the photo");
                }
                if action && ui.add(egui::Button::new(egui::RichText::new("Accept  Enter").size(12.0))).clicked() {
                    self.accept(sh);
                }
            });
        });
        self.ar.hover = shown.response.contains_pointer();
    }

    fn stage(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let rect = ui.max_rect();
        let resp = ui.interact(rect, ui.scope_id().with("stage"), Sense::click_and_drag());
        if let Some(e) = &self.error {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, format!("Couldn't read this folder: {e}"), FontId::proportional(14.0), MUTED);
            return;
        }
        let Some(p) = self.current().cloned() else {
            let msg = if self.scan.is_some() {
                "Reading the folder…"
            } else if self.photos.is_empty() {
                "No photos in this folder"
            } else {
                "No photos match this filter"
            };
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, msg, FontId::proportional(14.0), MUTED);
            return;
        };
        let ctx = ui.ctx().clone();
        let edge = fit_edge(&ctx);
        // The neighbours, ahead of time.
        for d in AHEAD {
            let at = self.cur as isize + d;
            if at >= 0 {
                if let Some(&i) = self.shown.get(at as usize) {
                    let id = self.photos[i].id.clone();
                    sh.images.preload(&ctx, &id, Kind::Fit(edge));
                }
            }
        }
        let ppp = ctx.pixels_per_point();
        let area = rect.shrink(16.0);
        // The photo's upright size, from whichever picture is ready.
        let fit = sh.images.get(&ctx, &p.id, Kind::Fit(edge)).map(|t| t.size);
        let size = fit.or_else(|| sh.images.get(&ctx, &p.id, Kind::Thumb).map(|t| t.size));
        let full_size = self.meta.get(&p.id).and_then(|m| {
            let (w, h) = sh.photos.meta(Path::new(library::photo_file(&p.id))).and_then(|x| x.size)?;
            Some(if crate::images::rotation(m.orientation) % 180 == 90 { [h as usize, w as usize] } else { [w as usize, h as usize] })
        });
        let Some(size) = size else {
            let failed = sh.images.failed(&p.id, Kind::Fit(edge));
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, if failed { "This file has no preview to show" } else { "" }, FontId::proportional(14.0), MUTED);
            self.overlay(ui, sh, &p, rect);
            return;
        };
        let aspect = size[0] as f32 / size[1] as f32;
        let fit_scale = (area.width() / aspect).min(area.height());
        let fit_rect = egui::Rect::from_center_size(area.center(), egui::vec2(fit_scale * aspect, fit_scale));
        // Click: zoom in at the pointer, or back out. Drag: move around.
        if resp.clicked() {
            if self.zoom.is_some() {
                self.zoom = None;
            } else if let Some(pos) = resp.interact_pointer_pos() {
                let fx = ((pos.x - fit_rect.left()) / fit_rect.width()).clamp(0.0, 1.0);
                let fy = ((pos.y - fit_rect.top()) / fit_rect.height()).clamp(0.0, 1.0);
                // Keeps the clicked point under the pointer.
                let [fw, fh] = full_size.unwrap_or(size);
                let scale = sh.cfg.zoom as f32 / 100.0 / ppp;
                let (zw, zh) = (fw as f32 * scale, fh as f32 * scale);
                self.zoom = Some(Zoom { cx: fx - (pos.x - rect.center().x) / zw, cy: fy - (pos.y - rect.center().y) / zh });
            }
        }
        let painter = ui.painter_at(rect);
        match &mut self.zoom {
            None => {
                if let Some(t) = sh.images.get(&ctx, &p.id, Kind::Fit(edge)) {
                    t.paint(&painter, fit_rect);
                } else if let Some(t) = sh.images.get(&ctx, &p.id, Kind::Thumb) {
                    t.paint(&painter, fit_rect);
                }
                if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::ZoomIn);
                }
            }
            Some(z) => {
                let [fw, fh] = full_size.unwrap_or(size);
                let scale = sh.cfg.zoom as f32 / 100.0 / ppp;
                let (zw, zh) = (fw as f32 * scale, fh as f32 * scale);
                if resp.dragged() {
                    let d = resp.drag_delta();
                    z.cx -= d.x / zw;
                    z.cy -= d.y / zh;
                }
                // Kept from leaving the photo (centred when it's smaller than the stage).
                let hx = rect.width() / 2.0 / zw;
                let hy = rect.height() / 2.0 / zh;
                z.cx = if hx >= 0.5 { 0.5 } else { z.cx.clamp(hx, 1.0 - hx) };
                z.cy = if hy >= 0.5 { 0.5 } else { z.cy.clamp(hy, 1.0 - hy) };
                let at = egui::Rect::from_min_size(egui::pos2(rect.center().x - z.cx * zw, rect.center().y - z.cy * zh), egui::vec2(zw, zh));
                let full = sh.images.get(&ctx, &p.id, Kind::Full);
                self.full_held = Some((p.id.clone(), Instant::now()));
                if let Some(t) = full {
                    t.paint(&painter, at);
                } else if let Some(t) = sh.images.get(&ctx, &p.id, Kind::Fit(edge)) {
                    t.paint(&painter, at);
                }
                ctx.set_cursor_icon(if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
            }
        }
        if self.show_focus {
            self.focus_boxes(&painter, &p, fit_rect);
        }
        // The subject auto-rate judged focus on, while the pointer is on its suggestion.
        if self.ar.hover && self.zoom.is_none() {
            if let Some(b) = self.ar.measured(&p.id).and_then(|m| m.subject.as_ref()).map(|s| s.rect) {
                let r = egui::Rect::from_min_size(fit_rect.min + egui::vec2(b.x as f32 * fit_rect.width(), b.y as f32 * fit_rect.height()), egui::vec2(b.w as f32 * fit_rect.width(), b.h as f32 * fit_rect.height()));
                painter.rect_stroke(r, CornerRadius::same(3), Stroke::new(2.0, ACCENT), egui::StrokeKind::Middle);
            }
        }
        self.overlay(ui, sh, &p, rect);
    }

    fn focus_boxes(&self, painter: &egui::Painter, p: &Photo, fit: egui::Rect) {
        if self.zoom.is_some() {
            return;
        }
        let Some(m) = self.meta.get(&p.id) else { return };
        let Some(f) = &m.focus else { return };
        for b in &f.boxes {
            // Boxes are in the camera's unturned frame.
            let (x, y, w, h) = match crate::images::rotation(m.orientation) {
                90 => (1.0 - b.y - b.h, b.x, b.h, b.w),
                180 => (1.0 - b.x - b.w, 1.0 - b.y - b.h, b.w, b.h),
                270 => (b.y, 1.0 - b.x - b.w, b.h, b.w),
                _ => (b.x, b.y, b.w, b.h),
            };
            let r = egui::Rect::from_min_size(fit.min + egui::vec2(x * fit.width(), y * fit.height()), egui::vec2(w * fit.width(), h * fit.height()));
            painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.5, if b.hit { OK } else { white(140) }), egui::StrokeKind::Middle);
        }
    }

    /// Name, stars and shooting info over the bottom of the stage.
    fn overlay(&mut self, ui: &mut Ui, sh: &mut Shared, p: &Photo, rect: egui::Rect) {
        shade(ui.painter(), rect, 110.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 84.0), rect.max)).layout(egui::Layout::top_down(egui::Align::Center)));
        child.add_space(8.0);
        let rating = self.rating(p);
        if let Some(n) = widgets::stars(&mut child, rating, 20.0, true) {
            self.rate(sh, n);
        }
        child.add_space(6.0);
        let mut line = vec![p.label()];
        if let Some(m) = self.meta.get(&p.id) {
            line.extend(shot_line(m));
        }
        child.label(egui::RichText::new(line.join("   ·   ")).size(13.0).color(TEXT2));
        self.suggestion(ui, sh, p, rect);
    }

    fn filmstrip(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        let n = self.shown.len();
        let scroll_to = std::mem::take(&mut self.scroll_strip);
        let cur = self.cur;
        let mut clicked: Option<(usize, egui::Modifiers)> = None;
        let mut area = egui::ScrollArea::horizontal().auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
        if scroll_to {
            // Keeps the photo on screen near the middle.
            let w = ui.available_width();
            let off = ui.ctx().data(|d| d.get_temp::<f32>(egui::Id::unique("strip-off"))).unwrap_or(0.0);
            let x = cur as f32 * CELL;
            if x < off + CELL || x > off + w - 2.0 * CELL {
                area = area.horizontal_scroll_offset((x - w / 2.0 + CELL / 2.0).max(0.0));
            }
        }
        let out = area.show_viewport(ui, |ui, vp| {
            ui.set_min_size(egui::vec2(n as f32 * CELL, STRIP));
            let first = ((vp.left() / CELL).floor() as isize - 4).max(0) as usize;
            let last = (((vp.right() / CELL).ceil() as usize) + 4).min(n);
            let origin = ui.min_rect().min;
            for k in first..last {
                let p = self.photos[self.shown[k]].clone();
                let r = egui::Rect::from_min_size(origin + egui::vec2(k as f32 * CELL + 4.0, 8.0), egui::vec2(88.0, 88.0));
                let resp = ui.interact(r, ui.scope_id().with(("cell", k)), Sense::click());
                let picked = self.selected.contains(&p.id);
                let painter = ui.painter();
                painter.rect_filled(r, CornerRadius::same(R), if picked && k != cur { STAGE } else { WELL });
                if let Some(t) = sh.images.get(&ctx, &p.id, Kind::Thumb) {
                    let s = t.size;
                    let a = s[0] as f32 / s[1] as f32;
                    let inner = r.shrink(2.0);
                    let sc = (inner.width() / a).min(inner.height());
                    let ir = egui::Rect::from_center_size(inner.center(), egui::vec2(sc * a, sc));
                    t.paint(&painter.with_clip_rect(inner.intersect(painter.clip_rect())), ir);
                }
                let rating = self.rating(&p);
                let suggested = self.ar.sug.get(&p.id).map_or(0, |s| s.stars);
                if rating > 0 || suggested > 0 {
                    let sr = egui::Rect::from_min_max(egui::pos2(r.left(), r.bottom() - 16.0), r.max);
                    painter.rect_filled(sr, CornerRadius { nw: 0, ne: 0, sw: R, se: R }, egui::Color32::from_black_alpha(150));
                    if rating > 0 {
                        painter.text(sr.center(), Align2::CENTER_CENTER, "★".repeat(rating as usize), FontId::proportional(10.0), STAR);
                    } else {
                        // Suggested by auto-rate, not given yet.
                        painter.text(sr.center(), Align2::CENTER_CENTER, "☆".repeat(suggested as usize), FontId::proportional(10.0), white(150));
                    }
                }
                // Sorted by subject: where each group starts.
                if self.subject_view == "sort" {
                    let g = subject_group(self.ar.measured(&p.id));
                    let starts = k == 0 || subject_group(self.ar.measured(&self.photos[self.shown[k - 1]].id)) != g;
                    if starts {
                        let text = subject_name(g);
                        let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(10.0), TEXT);
                        let tr = egui::Rect::from_min_size(r.min + egui::vec2(3.0, 3.0), galley.size() + egui::vec2(8.0, 4.0));
                        painter.rect_filled(tr, CornerRadius::same(4), egui::Color32::from_black_alpha(190));
                        painter.galley(tr.min + egui::vec2(4.0, 2.0), galley, TEXT);
                    }
                }
                let border = if k == cur {
                    ACCENT
                } else if picked {
                    white(115)
                } else if resp.hovered() {
                    LINE2
                } else {
                    widgets::NONE
                };
                painter.rect_stroke(r, CornerRadius::same(R), Stroke::new(2.0, border), egui::StrokeKind::Inside);
                if resp.clicked() {
                    clicked = Some((k, ui.input(|i| i.modifiers)));
                }
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("strip-off"), out.state.clamped_offset().x));
        if let Some((k, m)) = clicked {
            let id = self.photos[self.shown[k]].id.clone();
            if m.command {
                if !self.selected.remove(&id) {
                    self.selected.insert(id);
                }
                if let Some(c) = self.current().map(|p| p.id.clone()) {
                    if self.selected.len() == 1 && !self.selected.contains(&c) {
                        self.selected.insert(c);
                    }
                }
                self.anchor = Some(k);
            } else if m.shift {
                let a = self.anchor.unwrap_or(self.cur);
                let (lo, hi) = (a.min(k), a.max(k));
                self.selected = (lo..=hi).map(|j| self.photos[self.shown[j]].id.clone()).collect();
            } else {
                self.selected.clear();
                self.anchor = Some(k);
            }
            self.cur = k;
            self.zoom = None;
        }
    }

    /// Culling's home page: open a folder, or one of the recent ones (by parent, their sibling folders dimmed).
    fn home(&mut self, ui: &mut Ui, sh: &mut Shared) {
        if self.siblings.is_none() {
            let mut by_parent: Vec<(String, Vec<String>)> = Vec::new();
            for f in sh.cfg.recent.iter().take(12) {
                let parent = Path::new(f).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                if !by_parent.iter().any(|(p, _)| p.eq_ignore_ascii_case(&parent)) {
                    let subs = list_dirs(Path::new(&parent)).unwrap_or_default();
                    by_parent.push((parent, subs));
                }
            }
            self.siblings = Some(by_parent);
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(40, 32))).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(760.0);
                ui.label(egui::RichText::new("Culling").font(theme::semibold(24.0)).color(TEXT));
                ui.add_space(4.0);
                ui.label(widgets::dim("Go through a shoot fast: stars from the keyboard, saved where Lightroom and Flightroom 3.x read them."));
                ui.add_space(20.0);
                let mut open: Option<String> = None;
                ui.horizontal(|ui| {
                    if widgets::primary(ui, "Open folder…").clicked() {
                        open = crate::app::pick_folder();
                    }
                    if !cfg!(windows) {
                        let r = ui.add(egui::TextEdit::singleline(&mut self.typed).hint_text("or type a folder path").desired_width(320.0));
                        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !self.typed.is_empty() {
                            open = Some(self.typed.clone());
                        }
                    }
                });
                ui.add_space(24.0);
                let recent = sh.cfg.recent.clone();
                if recent.is_empty() {
                    ui.label(widgets::dim("Folders you open show up here."));
                }
                for (parent, subs) in self.siblings.clone().unwrap_or_default() {
                    ui.add_space(8.0);
                    ui.label(widgets::faint(&parent));
                    ui.add_space(4.0);
                    let mine: Vec<&String> = recent.iter().filter(|f| Path::new(f).parent().is_some_and(|p| p.to_string_lossy().eq_ignore_ascii_case(&parent))).collect();
                    for f in &mine {
                        if folder_row(ui, sh, f, true).clicked() {
                            open = Some(f.to_string());
                        }
                    }
                    for s in subs.iter().filter(|s| !mine.iter().any(|m| Path::new(m).file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(s)))).take(8) {
                        let f = Path::new(&parent).join(s).to_string_lossy().to_string();
                        if folder_row(ui, sh, &f, false).clicked() {
                            open = Some(f);
                        }
                    }
                }
                if let Some(f) = open {
                    self.open(sh, &f, None);
                }
            });
        });
    }
}

/// One folder on the home page: name, photos, rated, when; a bar of how much is rated.
fn folder_row(ui: &mut Ui, sh: &Shared, folder: &str, opened: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(R2), HOVER);
    }
    let name = Path::new(folder).file_name().map_or(folder.to_string(), |n| n.to_string_lossy().to_string());
    let c = if opened { TEXT } else { FAINT };
    theme::icon("folder", 18.0, if opened { TEXT2 } else { FAINT }).paint_at(ui, egui::Rect::from_center_size(egui::pos2(rect.left() + 22.0, rect.center().y), egui::vec2(18.0, 18.0)));
    ui.painter().text(egui::pos2(rect.left() + 44.0, rect.top() + 17.0), Align2::LEFT_CENTER, &name, FontId::proportional(14.0), c);
    if let Some(s) = sh.cfg.stats.get(&folder.to_lowercase()).filter(|_| opened) {
        let line = format!("{} photos · {} rated · {}", s.photos, s.rated, widgets::ago(s.at));
        ui.painter().text(egui::pos2(rect.left() + 44.0, rect.top() + 36.0), Align2::LEFT_CENTER, line, FontId::proportional(12.0), MUTED);
        let bar = egui::Rect::from_min_size(egui::pos2(rect.right() - 136.0, rect.center().y - 2.0), egui::vec2(120.0, 4.0));
        ui.painter().rect_filled(bar, CornerRadius::same(2), LINE2);
        let frac = if s.photos > 0 { s.rated as f32 / s.photos as f32 } else { 0.0 };
        let mut f = bar;
        f.set_width(bar.width() * frac);
        ui.painter().rect_filled(f, CornerRadius::same(2), ACCENT);
    } else if !opened {
        ui.painter().text(egui::pos2(rect.left() + 44.0, rect.top() + 36.0), Align2::LEFT_CENTER, "Not opened yet", FontId::proportional(12.0), FAINT);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A dark fade up from the stage's bottom edge, so the text over it reads (as 3.x's .stage-bottom).
fn shade(p: &egui::Painter, rect: egui::Rect, height: f32) {
    let mut mesh = egui::Mesh::default();
    let top = rect.bottom() - height;
    let clear = egui::Color32::TRANSPARENT;
    let dark = egui::Color32::from_black_alpha(128);
    mesh.colored_vertex(egui::pos2(rect.left(), top), clear);
    mesh.colored_vertex(egui::pos2(rect.right(), top), clear);
    mesh.colored_vertex(egui::pos2(rect.left(), rect.bottom()), dark);
    mesh.colored_vertex(egui::pos2(rect.right(), rect.bottom()), dark);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    p.add(mesh);
}

/// "70 mm", "1/500", "f/4", "ISO 400", the lens, the date (3.x ShotInfo).
pub fn shot_line(m: &PhotoInfo) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(f) = m.focal_length {
        v.push(format!("{} mm", (f * 10.0).round() / 10.0));
    }
    if let Some(t) = m.exposure.filter(|t| *t > 0.0) {
        v.push(widgets::shutter(t));
    }
    if let Some(f) = m.f_number {
        v.push(format!("f/{}", (f * 10.0).round() / 10.0));
    }
    if let Some(i) = m.iso {
        v.push(format!("ISO {}", i.round()));
    }
    if let Some(l) = &m.lens {
        v.push(l.clone());
    }
    if let Some(t) = &m.taken_at {
        if t.len() >= 16 {
            v.push(format!("{}-{}-{} {}", &t[0..4], &t[5..7], &t[8..10], &t[11..16]));
        }
    }
    v
}

/// When a photo was taken, in whole seconds (the file's time until its info is read).
fn shot_at(p: &Photo, m: Option<&PhotoInfo>) -> i64 {
    m.and_then(|m| m.taken_at.as_deref()).and_then(flightroom_core::catalog::exif_time_ms).map_or((p.modified / 1000) as i64, |ms| ms / 1000)
}

/// Long edge of "fit to screen" pictures: the screen's, so resizing the window needs no new ones (at most 4096).
pub fn fit_edge(ctx: &egui::Context) -> u32 {
    let ppp = ctx.pixels_per_point();
    let size = ctx.input(|i| i.viewport().monitor_size).unwrap_or(egui::vec2(1920.0, 1080.0));
    ((size.x.max(size.y) * ppp).round() as u32).clamp(1024, 4096)
}
