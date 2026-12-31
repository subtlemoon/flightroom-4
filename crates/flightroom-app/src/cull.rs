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
    /// "Clear ratings…" waiting for an answer: the photos.
    confirm_clear: Option<Vec<String>>,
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
            confirm_clear: None,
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
            // Files that must download first (OneDrive) come last and one at a time, so
            // the photo being looked at gets the connection.
            let (cloud, here): (Vec<String>, Vec<String>) = ids.into_iter().partition(|id| flightroom_core::catalog::cloud_only(Path::new(library::photo_file(id))));
            let read = |id: &String| photos.info(Path::new(library::photo_file(id))).ok().map(|(_, i)| (id.clone(), i));
            for chunk in here.chunks(48) {
                use rayon::prelude::*;
                let batch: Vec<(String, PhotoInfo)> = library::file_pool().install(|| chunk.par_iter().filter_map(read).collect());
                if tx.send(batch).is_err() {
                    return;
                }
            }
            for id in &cloud {
                if tx.send(read(id).into_iter().collect()).is_err() {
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
        let stage = egui::CentralPanel::default().frame(egui::Frame::new().fill(STAGE)).show(ui, |ui| self.stage(ui, sh)).response.rect;
        // The filmstrip's hide/show handle (3.x Filmstrip's PanelHandle, F6).
        let open = sh.cfg.filmstrip;
        if widgets::panel_handle(ui, widgets::Side::Bottom, open, stage.bottom(), stage.x_range(), if open { "Hide filmstrip (F6)" } else { "Show filmstrip (F6)" }) {
            sh.cfg.filmstrip = !open;
            sh.cfg.save();
        }
        self.delete_dialog(ui, sh);
        self.clear_dialog(ui, sh);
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

    /// The folder's photos are in (the scan is done).
    pub fn scanned(&self) -> bool {
        self.folder.is_some() && self.scan.is_none()
    }

    pub fn current_id(&self) -> Option<String> {
        self.current().map(|p| p.id.clone())
    }

    pub fn develop_list(&self) -> Option<crate::library_view::Action> {
        self.develop_action()
    }

    /// Develop the shown photos, starting at the current one.
    fn develop_action(&self) -> Option<crate::library_view::Action> {
        (!self.shown.is_empty()).then(|| crate::library_view::Action::Develop { list: self.shown.iter().map(|&i| self.photos[i].clone()).collect(), at: self.cur })
    }

    fn keys(&mut self, ui: &mut Ui, sh: &mut Shared) {
        if Self::typing(ui) || self.confirm_delete.is_some() || self.confirm_clear.is_some() || self.ar.dialog || self.export.is_some() || self.shown.is_empty() {
            return;
        }
        let (ev, cmd) = ui.input(|i| (i.events.clone(), i.modifiers.command));
        for e in ev {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = e else { continue };
            // Rating and zoom keys come from Settings (3.x keys.js), the number row and pad alike.
            let name = key.name();
            let stars = sh.cfg.keys.iter().take(6).position(|k| k == name).map(|i| if i == 5 { 0 } else { i as i32 + 1 });
            let zoom_key = sh.cfg.keys.get(6).is_some_and(|k| k == name);
            if zoom_key && !modifiers.command {
                self.zoom = match self.zoom {
                    Some(_) => None,
                    None => Some(Zoom { cx: 0.5, cy: 0.5 }),
                };
                continue;
            }
            if let Some(n) = stars.filter(|_| !modifiers.command) {
                self.rate(sh, n);
                continue;
            }
            match key {
                Key::ArrowRight | Key::ArrowDown => self.go(self.cur as isize + 1),
                Key::ArrowLeft | Key::ArrowUp => self.go(self.cur as isize - 1),
                Key::Home => self.go(0),
                Key::End => self.go(self.shown.len() as isize - 1),
                Key::Escape => {
                    if !self.selected.is_empty() {
                        self.selected.clear();
                    } else {
                        self.zoom = None;
                    }
                }
                Key::A if cmd => {
                    self.selected = self.shown.iter().map(|&i| self.photos[i].id.clone()).collect();
                    sh.say(format!("{} photos selected: ratings and Export apply to all of them (Esc to clear)", self.selected.len()));
                }
                k if crate::native::is_delete(k) && !self.ar.running() => self.ask_delete(),
                Key::Enter if !modifiers.command => {
                    let had = self.current().and_then(|p| self.ar.sug.get(&p.id).map(|s| (s.stars, self.ar.may_rate(&p.id, self.rating(p)))));
                    if let Some((_, true)) = had {
                        self.accept(sh);
                    }
                }
                Key::E if modifiers.command && modifiers.shift => self.open_export(),
                Key::F if !modifiers.command => self.show_focus = !self.show_focus,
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
            ui.label(widgets::dim(crate::native::t(&format!("{existing} file{} go to the Recycle Bin, where you can restore them.", if existing == 1 { "" } else { "s" }))));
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
                    sh.say(crate::native::t(&format!("{n} file{} moved to the Recycle Bin", if n == 1 { "" } else { "s" })).into());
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
        // A right-click on the bar's empty space: the less-used switches (3.x barMenu).
        let bar_resp = ui.interact(ui.max_rect(), ui.scope_id().with("cull-bar-bg"), Sense::click());
        widgets::context_menu(&bar_resp, |ui| self.bar_menu(ui, sh));
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if widgets::icon_btn(ui, "back", "Back to your folders", false, 32.0, 16.0).clicked() {
                self.close(sh);
                return;
            }
            let name = self.folder.as_deref().map(|f| Path::new(f).file_name().map_or(f.to_string(), |n| n.to_string_lossy().to_string())).unwrap_or_default();
            let count = if self.scan.is_some() && self.photos.is_empty() {
                "Reading folder…".to_string()
            } else {
                format!("{} of {}", if self.shown.is_empty() { 0 } else { self.cur + 1 }, self.shown.len())
            };
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add_space(14.0);
                ui.label(egui::RichText::new(&name).size(15.0).color(TEXT)).on_hover_text(self.folder.clone().unwrap_or_default());
                ui.label(egui::RichText::new(count).size(12.0).color(MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let more = widgets::icon_btn(ui, "more", "More options", false, 32.0, 16.0);
                widgets::button_menu(&more, |ui| self.bar_menu(ui, sh));
                let tip = if self.show_focus { "Hide focus points (F)" } else { "Show focus points (F)" };
                if widgets::icon_btn(ui, "focus", tip, self.show_focus, 32.0, 16.0).clicked() {
                    self.show_focus = !self.show_focus;
                }
                self.auto_button(ui);
                if ui
                    .add_enabled_ui(!self.photos.is_empty(), |ui| widgets::btn(ui, Some("export"), "Export", widgets::Kind::Normal, true))
                    .inner
                    .on_hover_text(crate::native::t("Export JPEGs of this photo, the rated ones or the ones shown (Ctrl+Shift+E)"))
                    .clicked()
                {
                    self.open_export();
                }
                if ui.add_enabled_ui(self.current().is_some(), |ui| widgets::btn(ui, Some("develop"), "Develop", widgets::Kind::Normal, true)).inner.on_hover_text("Edit this photo (D)").clicked() {
                    sh.pending = self.develop_action();
                }
                let (g, _) = ui.allocate_exact_size(egui::vec2(5.0, 22.0), Sense::hover());
                ui.painter().vline(g.center().x, g.y_range(), Stroke::new(1.0, LINE));
                self.subject_menu(ui, sh);
                let label = star_filters().into_iter().find(|(k, _)| *k == sh.cfg.filter && k.starts_with("stars:")).map_or("Stars…".to_string(), |(_, l)| l);
                let before = sh.cfg.filter.clone();
                let on = sh.cfg.filter.starts_with("stars:");
                crate::widgets::Dd::from_id_salt("cull-stars").selected_text(label).width(128.0).size(30.0, 13.0).on(on).tip("Show photos by star rating").show_ui(ui, |ui| {
                    for (k, l) in star_filters() {
                        if crate::widgets::Item::new(&l).checked(sh.cfg.filter == k).show(ui) {
                            sh.cfg.filter = k;
                        }
                    }
                });
                // All / Rated / Unrated (and Likely rejects once analyzed), each with its count.
                let rated = self.photos.iter().filter(|p| self.rating(p) > 0).count();
                let all = self.photos.len();
                let mut opts = vec![("all", "All".to_string(), all), ("rated", "★ Rated".to_string(), rated), ("unrated", "Unrated".to_string(), all - rated)];
                if self.ar.measured_count(&self.photos) > 0 {
                    opts.push(("rejects", "Likely rejects".to_string(), self.ar.sug.values().filter(|s| s.stars == 1).count()));
                }
                if let Some(k) = filter_seg(ui, &sh.cfg.filter, &opts) {
                    sh.cfg.filter = k.to_string();
                }
                if sh.cfg.filter != before {
                    sh.cfg.save();
                    self.refilter(sh);
                }
                if !self.selected.is_empty() {
                    ui.label(widgets::small(format!("{} selected", self.selected.len())));
                }
            });
        });
    }

    /// The ⋯ menu and a right-click on the bar (3.x barMenu).
    fn bar_menu(&mut self, ui: &mut Ui, sh: &mut Shared) {
        use crate::widgets::{menu_head, menu_sep, Item};
        if Item::new("Auto-advance after rating").checked(sh.cfg.auto_advance).show(ui) {
            sh.cfg.auto_advance = !sh.cfg.auto_advance;
            sh.cfg.save();
        }
        if Item::new("Show focus points").hint("F").checked(self.show_focus).show(ui) {
            self.show_focus = !self.show_focus;
        }
        if Item::new("Include subfolders").checked(sh.cfg.subfolders).show(ui) {
            sh.cfg.subfolders = !sh.cfg.subfolders;
            sh.cfg.save();
            self.rescan(sh);
        }
        menu_sep(ui);
        menu_head(ui, "Sort by");
        for (k, l) in ORDERS {
            if Item::new(l).checked(sh.cfg.order == *k).show(ui) {
                sh.cfg.order = k.to_string();
                sh.cfg.save();
                self.refilter(sh);
            }
        }
        menu_sep(ui);
        let busy = self.ar.running();
        let n = self.selected.len();
        let clear = if n > 1 { format!("Clear ratings of {n} selected…") } else { "Clear ratings…".into() };
        if Item::new(&clear).icon("x").enabled(!busy).show(ui) {
            self.ask_clear(sh);
        }
        let del = if n > 1 { format!("Delete {n} selected…") } else { "Delete this photo…".into() };
        if Item::new(&del).icon("trash").danger().enabled(self.current().is_some() && !busy).show(ui) {
            self.ask_delete();
        }
        menu_sep(ui);
        if Item::new("Reload folder").icon("refresh").show(ui) {
            sh.images.retry();
            self.rescan(sh);
        }
        if Item::new("Back to folders").icon("back").show(ui) {
            self.close(sh);
        }
    }

    /// Right-click on a photo (the big one or the filmstrip), as 3.x's photoMenu.
    fn photo_menu(&mut self, ui: &mut Ui, sh: &mut Shared, k: usize) {
        use crate::widgets::{menu_head, menu_sep, Item};
        let Some(&i) = self.shown.get(k) else { return };
        let p = self.photos[i].clone();
        let in_pick = self.selected.len() > 1 && self.selected.contains(&p.id);
        let many = if in_pick { self.selected.len() } else { 0 };
        menu_head(ui, &if many > 0 { format!("{many} photos selected") } else { p.label() });
        if Item::new("Open in Develop").icon("develop").hint("D").show(ui) {
            self.cur = k;
            sh.pending = self.develop_action();
        }
        let astro = if many > 0 { format!("Stack {many} photos in Astro") } else { "Open in Astro".into() };
        if Item::new(&astro).icon("astro").show(ui) {
            let of = |p: &Photo| std::path::PathBuf::from(p.raw.clone().or(p.jpeg.clone()).unwrap_or_else(|| library::photo_file(&p.id).to_string()));
            let files = if many > 0 { self.photos.iter().filter(|p| self.selected.contains(&p.id)).map(of).collect() } else { vec![of(&p)] };
            sh.pending = Some(crate::library_view::Action::Astro(files));
        }
        menu_sep(ui);
        let cur = if many > 0 { -1 } else { self.rating(&p) };
        let keys = sh.cfg.keys.clone();
        let mut rate_to = None;
        ui.menu_button("      Set rating", |ui| {
            crate::widgets::menu_style(ui);
            for r in 0..=5 {
                let label = if r == 0 { "No stars".to_string() } else { "★".repeat(r) };
                let key = keys.get(if r == 0 { 5 } else { r - 1 }).cloned().unwrap_or_default();
                if Item::new(&label).hint(&key).checked(cur == r as i32).show(ui) {
                    rate_to = Some(r as i32);
                }
            }
        });
        if let Some(r) = rate_to {
            if !in_pick {
                self.selected.clear();
                self.cur = k;
            }
            self.rate(sh, r);
        }
        if many == 0 {
            if let Some(sug) = self.ar.sug.get(&p.id).cloned() {
                if self.ar.may_rate(&p.id, self.rating(&p)) && Item::new(&format!("Accept suggestion ({})", "★".repeat(sug.stars as usize))).icon("ai").hint("Enter").show(ui) {
                    self.cur = k;
                    self.accept(sh);
                }
            }
        }
        menu_sep(ui);
        let del = if many > 0 { format!("Delete {many} photos…") } else { "Delete photo…".into() };
        if Item::new(&del).icon("trash").danger().hint("Del").enabled(!self.ar.running()).show(ui) {
            if !in_pick {
                self.selected.clear();
                self.cur = k;
            }
            self.ask_delete();
        }
        menu_sep(ui);
        let ex = if many > 0 { format!("Export {many} photos…") } else { "Export…".into() };
        if Item::new(&ex).icon("export").hint("Ctrl+Shift+E").show(ui) {
            self.open_export();
        }
        if Item::new("Select all").hint("Ctrl+A").show(ui) {
            self.selected = self.shown.iter().map(|&i| self.photos[i].id.clone()).collect();
        }
        if !self.selected.is_empty() && Item::new("Clear selection").hint("Esc").show(ui) {
            self.selected.clear();
        }
        if many == 0 {
            menu_sep(ui);
            let file = p.raw.clone().or(p.jpeg.clone()).unwrap_or_else(|| library::photo_file(&p.id).to_string());
            if Item::new(crate::native::SHOW_IN).icon("folder").show(ui) {
                reveal(&file);
            }
            if Item::new("Copy file path").icon("copy").show(ui) {
                ui.ctx().copy_text(file);
            }
        }
    }

    /// "Clear ratings…": the selected photos', or every rated one shown.
    fn ask_clear(&mut self, sh: &mut Shared) {
        let ids: Vec<String> = if self.selected.len() > 1 {
            self.photos.iter().filter(|p| self.selected.contains(&p.id) && self.rating(p) > 0).map(|p| p.id.clone()).collect()
        } else {
            self.shown.iter().map(|&i| &self.photos[i]).filter(|p| self.rating(p) > 0).map(|p| p.id.clone()).collect()
        };
        if ids.is_empty() {
            sh.say("No ratings to clear here".into());
        } else {
            self.confirm_clear = Some(ids);
        }
    }

    fn clear_dialog(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let Some(ids) = self.confirm_clear.clone() else { return };
        let n = ids.len();
        let mut close = false;
        let mut go = false;
        let which = if self.selected.len() > 1 {
            "The selected photos"
        } else if sh.cfg.filter == "all" && self.subject_view == "all" {
            "Every photo in this folder"
        } else {
            "The photos shown"
        };
        let m = egui::Modal::new(egui::Id::new("cull-clear")).frame(egui::Frame::popup(ui.style()).inner_margin(24)).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            ui.label(egui::RichText::new(format!("Clear the ratings of {n} {}?", if n == 1 { "photo" } else { "photos" })).font(theme::semibold(16.0)).color(TEXT));
            ui.add_space(8.0);
            ui.label(widgets::dim(format!("{which} go back to no stars. Edits are kept.")));
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::btn(ui, None, "Clear ratings", widgets::Kind::Primary, false).clicked() {
                    go = true;
                }
                if widgets::btn(ui, None, "Cancel", widgets::Kind::Ghost, false).clicked() {
                    close = true;
                }
            });
        });
        if m.should_close() {
            close = true;
        }
        if go {
            for p in self.photos.iter_mut().filter(|p| ids.contains(&p.id)) {
                p.rating = Some(0);
                sh.rate(p.clone(), 0);
            }
            for id in &ids {
                self.ar.a.applied.remove(id);
            }
            self.ar.applied(&[]);
            sh.say(format!("Ratings cleared on {n} photos"));
            self.save_stats(sh);
            self.refilter(sh);
            close = true;
        }
        if close {
            self.confirm_clear = None;
        }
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
            .width(if finding { 180.0 } else { 128.0 })
            .size(30.0, 13.0)
            .on(self.subject_view != "all")
            .show_ui(ui, |ui| {
                let all_n = self.photos.len().to_string();
                if crate::widgets::Item::new("All subjects").hint(&all_n).checked(view == "all").show(ui) {
                    view = "all".into();
                }
                if crate::widgets::Item::new("Sort by subject").checked(view == "sort").show(ui) {
                    view = "sort".into();
                }
                for (k, l) in SUBJECT_GROUPS {
                    let n = counts.get(k).copied().unwrap_or(0);
                    let text = format!("Only {}", l.to_lowercase());
                    let hint = n.to_string();
                    if crate::widgets::Item::new(&text).hint(&hint).checked(view == k).enabled(n > 0 || unknown > 0).show(ui) {
                        view = k.to_string();
                    }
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
        let kind = if self.ar.measured_count(&self.photos) > 0 { widgets::Kind::Normal } else { widgets::Kind::Primary };
        let r = ui
            .add_enabled_ui(!self.photos.is_empty(), |ui| widgets::btn(ui, Some("ai"), &label, kind, true))
            .inner
            .on_hover_text("Suggests stars from sharpness, exposure and bursts, with AI finding each photo's subject");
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
                ui.label(widgets::faint(crate::native::t("Nothing is changed until you accept. Photos you've rated yourself are never changed. Everything runs on this PC; the first time, the AI runtime downloads (it's shared with Develop's AI).")));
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
        let area = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.bottom() - 84.0), egui::vec2((rect.width() - 32.0).min(720.0), 40.0));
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
        if self.current().is_some() {
            let k = self.cur;
            widgets::context_menu(&resp, |ui| self.photo_menu(ui, sh, k));
        }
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
        let area = rect;
        // The photo's upright size, from whichever picture is ready.
        let fit = sh.images.get(&ctx, &p.id, Kind::Fit(edge)).map(|t| t.size);
        let size = fit.or_else(|| sh.images.get(&ctx, &p.id, Kind::Thumb).map(|t| t.size));
        let full_size = self.meta.get(&p.id).and_then(|m| {
            let (w, h) = sh.photos.meta(Path::new(library::photo_file(&p.id))).and_then(|x| x.size)?;
            Some(if crate::images::rotation(m.orientation) % 180 == 90 { [h as usize, w as usize] } else { [w as usize, h as usize] })
        });
        let Some(size) = size else {
            let failed = sh.images.failed(&p.id, Kind::Fit(edge));
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, if failed {
                "This file has no preview to show"
            } else if flightroom_core::catalog::cloud_only(Path::new(library::photo_file(&p.id))) {
                "Downloading this photo…"
            } else {
                ""
            }, FontId::proportional(14.0), MUTED);
            self.overlay(ui, sh, &p, rect);
            return;
        };
        let aspect = size[0] as f32 / size[1] as f32;
        let fit_scale = (area.width() / aspect).min(area.height());
        let fit_rect = egui::Rect::from_center_size(area.center(), egui::vec2(fit_scale * aspect, fit_scale));
        // Click: zoom in at the pointer, or back out. Drag: move around.
        // On a Mac's trackpad a pinch zooms in or back out, and two fingers move the zoomed photo.
        let (pan, pinch) = if resp.hovered() { crate::native::trackpad(ui) } else { (egui::Vec2::ZERO, 1.0) };
        let turn = resp.clicked() || if self.zoom.is_some() { pinch < 0.98 } else { pinch > 1.02 };
        if turn {
            if self.zoom.is_some() {
                self.zoom = None;
            } else if let Some(pos) = resp.interact_pointer_pos().or(resp.hover_pos()) {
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
                if resp.dragged() || pan != egui::Vec2::ZERO {
                    let d = resp.drag_delta() + pan;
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

    /// Over the stage (3.x .stage-top / .stage-bottom): the name and shot along the
    /// top, the auto-rate suggestion and the stars pill at the bottom.
    fn overlay(&mut self, ui: &mut Ui, sh: &mut Shared, p: &Photo, rect: egui::Rect) {
        let painter = ui.painter_at(rect);
        fade(&painter, egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + 46.0)), true);
        // Top line: name (with RAW+JPG), the shot, the zoom.
        let mut x = rect.left() + 16.0;
        let y = rect.top() + 21.0;
        let g = painter.layout_no_wrap(stage_label(p), FontId::proportional(14.0), TEXT);
        let gw = g.size().x;
        painter.galley(egui::pos2(x, y - g.size().y / 2.0), g, TEXT);
        x += gw + 8.0;
        let pill = |painter: &egui::Painter, x: f32, text: &str, color: egui::Color32| -> f32 {
            let g = painter.layout_no_wrap(text.to_string(), FontId::monospace(11.0), color);
            let r = egui::Rect::from_min_size(egui::pos2(x, y - g.size().y / 2.0 - 2.0), g.size() + egui::vec2(12.0, 4.0));
            painter.rect_filled(r, CornerRadius::same(4), egui::Color32::from_black_alpha(115));
            painter.galley(r.min + egui::vec2(6.0, 2.0), g, color);
            r.width()
        };
        if p.raw.is_some() && p.jpeg.is_some() {
            let kind = p.jpeg.as_deref().and_then(|j| Path::new(j).extension()).map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
            x += pill(&painter, x, &format!("RAW+{kind}"), TEXT2) + 12.0;
        } else {
            x += 4.0;
        }
        if crate::exported::is_exported(&p.id) {
            x += crate::exported::paint_pill(&painter, x - 4.0, y).max(0.0) + 8.0;
        }
        if let Some(m) = self.meta.get(&p.id) {
            let info = shot_info(m);
            if !info.is_empty() {
                let g = painter.layout_no_wrap(info, FontId::proportional(13.0), TEXT2);
                let w = g.size().x;
                painter.galley(egui::pos2(x, y - g.size().y / 2.0), g, TEXT2);
                x += w + 12.0;
            }
        }
        if self.subject_view != "all" {
            x += pill(&painter, x, subject_name(subject_group(self.ar.measured(&p.id))), TEXT2) + 12.0;
        }
        if self.show_focus {
            let t = match self.meta.get(&p.id) {
                Some(m) => m.focus.as_ref().map_or("No focus point in this file".to_string(), |f| f.mode.clone().unwrap_or_else(|| "Focus point".into())),
                None => String::new(),
            };
            if !t.is_empty() {
                pill(&painter, x, &t, TEXT2);
            }
        }
        if self.zoom.is_some() {
            let t = format!("{}%", sh.cfg.zoom);
            let g = painter.layout_no_wrap(t.clone(), FontId::monospace(11.0), TEXT2);
            pill(&painter, rect.right() - 16.0 - g.size().x - 12.0, &t, TEXT2);
        }

        // Bottom: the stars pill (40 px, rounded), the suggestion above it.
        fade(&painter, egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 72.0), rect.max), false);
        let rating = self.rating(p);
        let keys = sh.cfg.keys.clone();
        let hint = if rating > 0 { format!("{rating} of 5") } else { format!("Press {}–{} to rate", keys.first().cloned().unwrap_or_default(), keys.get(4).cloned().unwrap_or_default()) };
        let hint_g = painter.layout_no_wrap(hint, FontId::proportional(12.0), MUTED);
        let star_w = 28.0;
        let w = 12.0 + 5.0 * star_w + 8.0 * 0.0 + 8.0 + hint_g.size().x.max(120.0) + 12.0;
        let pr = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.bottom() - 16.0 - 20.0), egui::vec2(w, 40.0));
        painter.rect(pr, CornerRadius::same(20), egui::Color32::from_rgba_unmultiplied(28, 28, 28, 219), Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
        let hover_id = ui.scope_id().with("stars-hover");
        let mut hovered = 0;
        let mut clicked = None;
        for n in 1..=5 {
            let r = egui::Rect::from_min_size(egui::pos2(pr.left() + 12.0 + (n - 1) as f32 * star_w, pr.top() + 6.0), egui::vec2(star_w, 28.0));
            let resp = ui.interact(r, hover_id.with(n), Sense::click());
            let key = keys.get(n - 1).cloned().unwrap_or_default();
            let resp = resp.on_hover_text(format!("{n} star{} (key {key})", if n > 1 { "s" } else { "" }));
            if resp.hovered() {
                hovered = n as i32;
            }
            if resp.clicked() {
                clicked = Some(if n as i32 == rating { 0 } else { n as i32 });
            }
        }
        let shown = if hovered > 0 { hovered } else { rating };
        for n in 1..=5 {
            let c = if n <= shown {
                if hovered > 0 && n > rating { egui::Color32::from_rgba_unmultiplied(255, 194, 71, 153) } else { STAR }
            } else {
                white(56)
            };
            let cx = pr.left() + 12.0 + (n - 1) as f32 * star_w + star_w / 2.0;
            painter.text(egui::pos2(cx, pr.center().y), Align2::CENTER_CENTER, "★", FontId::proportional(24.0), c);
        }
        painter.galley(egui::pos2(pr.left() + 12.0 + 5.0 * star_w + 8.0, pr.center().y - hint_g.size().y / 2.0), hint_g, MUTED);
        if let Some(n) = clicked {
            self.rate(sh, n);
        }
        self.suggestion(ui, sh, p, rect);
    }

    fn filmstrip(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        let n = self.shown.len();
        let scroll_to = std::mem::take(&mut self.scroll_strip);
        let cur = self.cur;
        let mut clicked: Option<(usize, egui::Modifiers)> = None;
        crate::widgets::wheel_sideways(ui, ui.max_rect());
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
                let r = egui::Rect::from_min_size(origin + egui::vec2(k as f32 * CELL, 8.0), egui::vec2(88.0, 88.0));
                let resp = ui.interact(r, ui.scope_id().with(("cell", k)), Sense::click());
                widgets::context_menu(&resp, |ui| self.photo_menu(ui, sh, k));
                let picked = self.selected.contains(&p.id);
                let painter = ui.painter();
                painter.rect_filled(r, CornerRadius::same(R), if picked && k != cur { STAGE } else { WELL });
                if let Some(t) = sh.images.thumb(&ctx, &p) {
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
                    // .thumb-stars: a dark fade under the stars.
                    let sr = egui::Rect::from_min_max(egui::pos2(r.left() + 2.0, r.bottom() - 22.0), egui::pos2(r.right() - 2.0, r.bottom() - 2.0));
                    fade(painter, sr, false);
                    let sr = egui::Rect::from_min_max(egui::pos2(r.left(), r.bottom() - 15.0), r.max);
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
                if crate::exported::is_exported(&p.id) {
                    crate::exported::paint_check(ui, r);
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
                    if cfg!(target_os = "linux") {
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

/// 3.x .seg.small with a count after each label (.seg-count): the Culling filter.
fn filter_seg<'a>(ui: &mut Ui, value: &str, opts: &[(&'a str, String, usize)]) -> Option<&'a str> {
    let font = FontId::proportional(13.0);
    let mono = FontId::monospace(12.0);
    let widths: Vec<(f32, f32)> = opts
        .iter()
        .map(|(_, l, n)| {
            let a = ui.painter().layout_no_wrap(l.clone(), font.clone(), TEXT).size().x;
            let b = ui.painter().layout_no_wrap(n.to_string(), mono.clone(), MUTED).size().x;
            (a, b)
        })
        .collect();
    let total: f32 = widths.iter().map(|(a, b)| a + b + 6.0 + 20.0).sum::<f32>() + 6.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(total, 30.0), Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(R2), widgets::PANEL2, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    let mut x = rect.left() + 3.0;
    let mut out = None;
    for ((k, l, n), (a, b)) in opts.iter().zip(widths) {
        let w = a + b + 6.0 + 20.0;
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 3.0), egui::vec2(w, 24.0));
        let resp = ui.interact(r, ui.scope_id().with(("fseg", *k)), Sense::click());
        let on = value == *k;
        if on {
            ui.painter().rect_filled(r, CornerRadius::same(R), SEL);
        }
        let c = if on || resp.hovered() { TEXT } else { MUTED };
        ui.painter().text(egui::pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, l, font.clone(), c);
        ui.painter().text(egui::pos2(r.left() + 10.0 + a + 6.0, r.center().y), Align2::LEFT_CENTER, n.to_string(), mono.clone(), MUTED);
        if resp.clicked() && !on {
            out = Some(*k);
        }
        x += w;
    }
    out
}

/// A dark fade over the stage's edge (3.x .stage-top / .stage-bottom gradients, black at 50%).
fn fade(p: &egui::Painter, r: egui::Rect, from_top: bool) {
    let mut mesh = egui::Mesh::default();
    let clear = egui::Color32::TRANSPARENT;
    let dark = egui::Color32::from_black_alpha(128);
    let (t, b) = if from_top { (dark, clear) } else { (clear, dark) };
    mesh.colored_vertex(r.left_top(), t);
    mesh.colored_vertex(r.right_top(), t);
    mesh.colored_vertex(r.left_bottom(), b);
    mesh.colored_vertex(r.right_bottom(), b);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    p.add(mesh);
}

/// The shot as 3.x's ShotInfo: "50mm  ·  1/200  ·  f/5  ·  ISO 16000  ·  lens  ·  2026-11-09 18:59".
fn shot_info(m: &PhotoInfo) -> String {
    let mut v = Vec::new();
    if let Some(f) = m.focal_length {
        v.push(format!("{}mm", f.round()));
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
    v.join("  ·  ")
}

/// Shows a file in Explorer (the Finder on a Mac), selected.
pub fn reveal(path: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(format!("/select,{path}")).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let dir = Path::new(path).parent().unwrap_or(Path::new(path));
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

/// The name over the photo, as 3.x photoLabel: the file name without its extension
/// (and a virtual copy's number).
fn stage_label(p: &Photo) -> String {
    let stem = Path::new(&p.name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.name.clone());
    match p.copy {
        Some(n) => format!("{stem} · Copy {n}"),
        None => stem,
    }
}
