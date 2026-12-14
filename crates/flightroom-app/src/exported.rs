//! Photos exported with the edits they have now: the filmstrip's check and the
//! photo name's "Exported" label (3.x develop/exported.js). Kept across
//! restarts in <data>/exported.json; any edit takes it off. The first start
//! reads 3.x's localStorage "flightroom-exported".

use std::sync::Mutex;

const MAX: usize = 5000;

/// Oldest first, as 3.x's Set (a new export goes to the back).
static IDS: Mutex<Option<Vec<String>>> = Mutex::new(None);
/// The same ids, for asking per thumbnail.
static SET: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);

fn file() -> std::path::PathBuf {
    crate::config::data_dir().join("exported.json")
}

fn with<R>(f: impl FnOnce(&mut Vec<String>) -> R) -> R {
    let mut g = IDS.lock().unwrap_or_else(|e| e.into_inner());
    let ids = g.get_or_insert_with(load);
    let r = f(ids);
    *SET.lock().unwrap_or_else(|e| e.into_inner()) = Some(ids.iter().cloned().collect());
    r
}

fn load() -> Vec<String> {
    if let Ok(b) = std::fs::read(file()) {
        return serde_json::from_slice(&b).unwrap_or_default();
    }
    let from3: Vec<String> = if std::env::var("FR4_HOME").is_err() {
        flightroom_core::webstore::flightroom3_dir()
            .and_then(|d| flightroom_core::webstore::read(&d, |k| k == "flightroom-exported").ok())
            .and_then(|m| m.get("flightroom-exported").cloned())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    save(&from3);
    from3
}

fn save(ids: &[String]) {
    let _ = std::fs::create_dir_all(crate::config::data_dir());
    if let Ok(b) = serde_json::to_vec(ids) {
        let _ = flightroom_core::library::atomic_write(&file(), &b);
    }
}

pub fn is_exported(id: &str) -> bool {
    if SET.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        with(|_| ());
    }
    SET.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.contains(id))
}

/// Labels photos exported (`on`) or takes the label off after an edit.
pub fn set_exported(list: &[&str], on: bool) {
    with(|ids| {
        let mut changed = false;
        for id in list {
            let at = ids.iter().position(|i| i == id);
            if !on && at.is_none() {
                continue;
            }
            if let Some(at) = at {
                ids.remove(at);
            }
            if on {
                ids.push(id.to_string());
            }
            changed = true;
        }
        if !changed {
            return;
        }
        if ids.len() > MAX {
            let extra = ids.len() - MAX;
            ids.drain(..extra);
        }
        save(ids);
    })
}

/// 3.x .thumb-exported: a check in the cell's top left corner.
pub fn paint_check(ui: &egui::Ui, cell: egui::Rect) {
    let r = egui::Rect::from_min_size(cell.min + egui::vec2(3.0, 3.0), egui::vec2(16.0, 16.0));
    ui.painter().with_clip_rect(cell.intersect(ui.clip_rect())).rect_filled(r, egui::CornerRadius::same(3), egui::Color32::from_black_alpha(153));
    crate::theme::icon("check", 10.0, crate::theme::OK).paint_at(ui, egui::Rect::from_center_size(r.center(), egui::vec2(10.0, 10.0)));
}

/// 3.x .pill-mini.exported beside the photo's name: its width.
pub fn paint_pill(painter: &egui::Painter, left: f32, mid_y: f32) -> f32 {
    let g = painter.layout_no_wrap("Exported".into(), egui::FontId::monospace(11.0), crate::theme::OK);
    let r = egui::Rect::from_min_size(egui::pos2(left, mid_y - g.size().y / 2.0 - 2.0), g.size() + egui::vec2(12.0, 4.0));
    painter.rect_filled(r, egui::CornerRadius::same(4), egui::Color32::from_black_alpha(115));
    painter.galley(r.min + egui::vec2(6.0, 2.0), g, crate::theme::OK);
    r.width()
}
