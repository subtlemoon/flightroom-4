//! Export JPEG (3.x export.jsx), from Develop, Retouch or Culling (Ctrl+Shift+E,
//! as in Lightroom): which photos, size, quality, where, and what to do with a
//! file of the same name. The work runs on its own thread (develop::export_batch).

use crate::app::Shared;
use crate::develop::{export_batch, ExportItem, ExportMsg, ExportOpts};
use crate::widgets;
use flightroom_core::library::Photo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

const SIZES: &[(&str, u32)] = &[("Full size", 0), ("Long edge 4096 px", 4096), ("Long edge 2048 px", 2048)];

/// The photos the dialog can export.
pub struct Choices {
    /// The photo on screen, with its settings when open in Develop.
    pub this: Option<ExportItem>,
    pub selected: Vec<Photo>,
    /// What the star filter shows (when it hides some).
    pub shown: Vec<Photo>,
    pub rated: Vec<Photo>,
    /// The folder the photos are in ("Exported" goes inside it).
    pub folder: String,
}

struct Running {
    rx: Receiver<ExportMsg>,
    cancel: Arc<AtomicBool>,
    total: usize,
    at: usize,
    name: String,
    part: f32,
    folder: PathBuf,
}

pub struct ExportDialog {
    c: Choices,
    which: &'static str,
    run: Option<Running>,
}

impl ExportDialog {
    pub fn new(c: Choices) -> ExportDialog {
        let which = if c.selected.len() > 1 { "selected" } else { "this" };
        ExportDialog { c, which, run: None }
    }

    fn list_len(&self) -> usize {
        match self.which {
            "this" => self.c.this.is_some() as usize,
            "selected" => self.c.selected.len(),
            "shown" => self.c.shown.len(),
            _ => self.c.rated.len(),
        }
    }

    /// Draws the dialog; false once it's closed.
    pub fn ui(&mut self, ctx: &egui::Context, sh: &mut Shared) -> bool {
        if let Some(r) = &mut self.run {
            for m in r.rx.try_iter().collect::<Vec<_>>() {
                match m {
                    ExportMsg::At { i, name, part } => {
                        r.at = i;
                        r.name = name;
                        r.part = part;
                    }
                    ExportMsg::Finished { saved, failed, stopped } => {
                        let dir = r.folder.file_name().map_or(String::new(), |d| d.to_string_lossy().to_string());
                        sh.say(if !failed.is_empty() {
                            format!("Exported {}, {} failed ({})", saved.len(), failed.len(), failed[0])
                        } else if stopped {
                            format!("Stopped after {} photos", saved.len())
                        } else if saved.len() == 1 {
                            format!("Saved {} to {dir}", saved[0].file_name().map_or(String::new(), |f| f.to_string_lossy().to_string()))
                        } else {
                            format!("Saved {} JPEGs to {dir}", saved.len())
                        });
                        return false;
                    }
                }
            }
        }
        let mut open = true;
        let mut start = false;
        let target = if sh.cfg.export_dest.is_empty() { Path::new(&self.c.folder).join("Exported") } else { PathBuf::from(&sh.cfg.export_dest) };
        egui::Window::new("Export JPEG")
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center() - egui::vec2(220.0, 160.0))
            .default_width(440.0)
            .show(ctx, |ui| {
                if let Some(r) = &self.run {
                    ui.label(format!("Exporting {} ({} of {})…", r.name, r.at + 1, r.total));
                    ui.add_space(6.0);
                    widgets::bar(ui, (r.at as f32 + r.part) / r.total.max(1) as f32, 400.0);
                    ui.add_space(8.0);
                    if widgets::button(ui, "Stop").clicked() {
                        r.cancel.store(true, Ordering::Relaxed);
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    return;
                }
                egui::Grid::new(ui.scope_id().with("export-grid")).num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
                    ui.label("Photos");
                    let this_label = match &self.c.this {
                        Some(it) => format!("This photo ({})", it.photo.name),
                        None => "This photo".into(),
                    };
                    let mut opts: Vec<(&'static str, String, bool)> = vec![("this", this_label, self.c.this.is_some())];
                    if self.c.selected.len() > 1 {
                        opts.push(("selected", format!("Selected photos ({})", self.c.selected.len()), true));
                    }
                    if !self.c.shown.is_empty() {
                        opts.push(("shown", format!("Photos the star filter shows ({})", self.c.shown.len()), true));
                    }
                    opts.push(("rated", format!("Rated photos in this folder ({})", self.c.rated.len()), !self.c.rated.is_empty()));
                    let cur = opts.iter().find(|o| o.0 == self.which).map_or(String::new(), |o| o.1.clone());
                    crate::widgets::Dd::from_id_salt("export-which").width(300.0).selected_text(cur).show_ui(ui, |ui| {
                        for (k, label, on) in &opts {
                            if ui.add_enabled(*on, egui::Button::selectable(self.which == *k, label.as_str())).clicked() {
                                self.which = k;
                            }
                        }
                    });
                    ui.end_row();
                    ui.label("Size");
                    let cur = SIZES.iter().find(|s| s.1 == sh.cfg.export_edge).map_or("Full size", |s| s.0);
                    crate::widgets::Dd::from_id_salt("export-size").width(300.0).selected_text(cur).show_ui(ui, |ui| {
                        for &(label, v) in SIZES {
                            ui.selectable_value(&mut sh.cfg.export_edge, v, label);
                        }
                    });
                    ui.end_row();
                    ui.label("Quality");
                    ui.allocate_ui(egui::vec2(300.0, 36.0), |ui| {
                        if let Some(c) = crate::develop::panels::slider(ui, "export-quality", "", sh.cfg.export_quality as f64, 60.0, 100.0, 92.0, 1.0, 0, false, true) {
                            sh.cfg.export_quality = c.value.round().clamp(60.0, 100.0) as u8;
                        }
                    });
                    ui.end_row();
                    ui.label("Save to");
                    ui.horizontal(|ui| {
                        let t = target.to_string_lossy().to_string();
                        ui.add(egui::Label::new(widgets::dim(&t)).truncate()).on_hover_text(&t);
                    });
                    ui.end_row();
                    ui.label("");
                    ui.horizontal(|ui| {
                        if ui.button("Change…").clicked() {
                            if let Some(d) = crate::app::pick_folder_titled("Export to") {
                                sh.cfg.export_dest = d;
                            }
                        }
                        if !sh.cfg.export_dest.is_empty() && ui.button("Use \"Exported\"").clicked() {
                            sh.cfg.export_dest.clear();
                        }
                    });
                    ui.end_row();
                    ui.label("Existing").on_hover_text("When a JPEG of the same name is already in the folder");
                    let cur = if sh.cfg.export_replace { "Replace the old file" } else { "Keep both (add -2, -3…)" };
                    crate::widgets::Dd::from_id_salt("export-replace").width(300.0).selected_text(cur).show_ui(ui, |ui| {
                        ui.selectable_value(&mut sh.cfg.export_replace, false, "Keep both (add -2, -3…)");
                        ui.selectable_value(&mut sh.cfg.export_replace, true, "Replace the old file");
                    });
                    ui.end_row();
                });
                ui.add_space(6.0);
                ui.label(widgets::dim("JPEGs in sRGB, with the camera and lens details."));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let n = self.list_len();
                    let label = if n == 1 { "Export 1 photo".to_string() } else { format!("Export {n} photos") };
                    if ui.add_enabled_ui(n > 0, |ui| widgets::primary(ui, &label)).inner.clicked() {
                        start = true;
                    }
                    if widgets::button(ui, "Cancel").clicked() {
                        open = false;
                    }
                });
            });
        if self.run.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            open = false;
        }
        if start {
            sh.cfg.save();
            let items: Vec<ExportItem> = match self.which {
                "this" => self.c.this.take().into_iter().collect(),
                "selected" => self.c.selected.drain(..).map(|photo| ExportItem { photo, settings: None }).collect(),
                "shown" => self.c.shown.drain(..).map(|photo| ExportItem { photo, settings: None }).collect(),
                _ => self.c.rated.drain(..).map(|photo| ExportItem { photo, settings: None }).collect(),
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let opts = ExportOpts { folder: target.clone(), long_edge: sh.cfg.export_edge as f64, quality: sh.cfg.export_quality, replace: sh.cfg.export_replace };
            let total = items.len();
            let rx = export_batch(items, opts, cancel.clone(), ctx.clone());
            self.run = Some(Running { rx, cancel, total, at: 0, name: String::new(), part: 0.0, folder: target });
        }
        open
    }
}
