//! The stacking window: which photos, how, and how far along Siril is.

use super::{engine::Kind, pick_files, setup, Astro};
use crate::app::Shared;
use crate::theme::*;
use crate::widgets::{self, Kind as B};
use egui::{Stroke as Line, Ui};
use flightroom_astro::stack::Job;
use flightroom_core::photolib;
use std::path::{Path, PathBuf};

pub struct Stack {
    pub job: Job,
    pub running: bool,
    pub error: Option<String>,
    more: bool,
    /// Pixels of one photo.
    px: u64,
}

#[cfg(test)]
impl Stack {
    pub fn test_more(&mut self, on: bool) {
        self.more = on;
    }
}

impl Default for Stack {
    fn default() -> Self {
        Stack { job: Job { keep: 90, sigma: 3.0, ..Job::default() }, running: false, error: None, more: false, px: 24_000_000 }
    }
}

impl Stack {
    pub fn add_lights(&mut self, f: Vec<PathBuf>) {
        add(&mut self.job.lights, f);
        if let Some(px) = self.job.lights.first().and_then(|p| pixels(p)) {
            self.px = px;
        }
        self.error = None;
    }

    pub fn start(&mut self, e: &super::Engine) {
        self.running = true;
        self.error = None;
        e.stack(self.job.clone(), self.save_to());
    }

    /// Beside the photos, named after their folder.
    fn save_to(&self) -> PathBuf {
        let dir = self.job.lights[0].parent().unwrap_or(Path::new("."));
        let name = dir.file_name().map_or("Stack".into(), |n| n.to_string_lossy().to_string());
        dir.join("Flightroom Astro").join(format!("{name}{}.fit", if self.job.trails { " trails" } else { "" }))
    }
}

fn add(to: &mut Vec<PathBuf>, f: Vec<PathBuf>) {
    to.extend(f.into_iter().filter(|p| super::is_photo(p)));
    to.sort_by(|a, b| photolib::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    to.dedup();
    // A RAW + JPEG pair is one photo: the RAW.
    let raw: std::collections::HashSet<PathBuf> = to.iter().filter(|p| photolib::RAW_EXTS.contains(&photolib::ext_of(&p.to_string_lossy()).as_str())).map(|p| p.with_extension("")).collect();
    to.retain(|p| !photolib::JPEG_EXTS.contains(&photolib::ext_of(&p.to_string_lossy()).as_str()) || !raw.contains(&p.with_extension("")));
}

/// How many pixels a photo has, going by its biggest preview (not read from the cloud).
fn pixels(p: &Path) -> Option<u64> {
    if flightroom_core::catalog::cloud_only(p) {
        return None;
    }
    let ext = photolib::ext_of(&p.to_string_lossy());
    if flightroom_astro::fits::is_fits(&ext) {
        let h = flightroom_astro::fits::Header::read(p).ok()?;
        return Some((h.num("NAXIS1")? * h.num("NAXIS2")?) as u64);
    }
    let j = photolib::read_photo_info(&photolib::FileSource::open(p).ok()?, &ext).preview?;
    Some(j.width as u64 * j.height as u64).filter(|n| *n > 1_000_000)
}

fn gb(b: u64) -> String {
    if b >= 1_000_000_000 { format!("{:.0} GB", (b as f64 / 1e9).ceil()) } else { format!("{} MB", b.div_ceil(1_000_000)) }
}

impl Astro {
    pub(super) fn stack_window(&mut self, ctx: &egui::Context, _sh: &mut Shared) {
        let Some(mut s) = self.stack.take() else { return };
        let busy = self.eng.as_ref().and_then(|e| e.out().busy.clone()).filter(|b| b.kind == Kind::Stack);
        let mut start = false;
        let mut stop = false;
        let mut hide = false;
        let need = setup::installed().is_none();
        let (stay, ()) = widgets::modal(ctx, "astro-stack", "Stack photos", 520.0, |ui| {
            widgets::modal_body(ui, |ui| {
                if s.running {
                    let (t, p) = busy.as_ref().map_or(("Starting".into(), 0.0), |b| (b.text.clone(), b.part));
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(format!("{t}…")).size(14.0).color(TEXT));
                    widgets::bar(ui, p, ui.available_width());
                    ui.add(egui::Label::new(widgets::small(format!("{} photos. You can keep working in other tabs; Flightroom tells you when it's done.", s.job.lights.len()))).wrap());
                    return;
                }
                s.form(ui);
            });
            widgets::modal_foot(ui, |ui| {
                if s.running {
                    hide = widgets::btn(ui, None, "Hide", B::Normal, false).clicked();
                    stop = widgets::btn(ui, None, "Stop", B::Ghost, false).clicked();
                    return;
                }
                let ok = s.job.lights.len() > 1 && !need;
                start = ui.add_enabled_ui(ok, |ui| widgets::btn(ui, None, "Stack", B::Primary, false)).inner.clicked();
                let t = if need {
                    "Download Siril first, in the Astro tab".into()
                } else if s.job.lights.len() > 1 {
                    format!("Needs about {} of free space while it works", gb(s.job.space(s.px)))
                } else {
                    String::new()
                };
                ui.add_space(8.0);
                ui.label(widgets::small(t));
            });
        });
        if start {
            s.start(self.eng(ctx));
        }
        if stop {
            self.eng(ctx).cancel();
        }
        // Closed while it runs: it goes on, and shows in the bar.
        if stay && !hide || (s.running && stop) {
            self.stack = Some(s);
        }
    }
}

impl Stack {
    fn form(&mut self, ui: &mut Ui) {
        let mut trails = self.job.trails;
        if widgets::segmented(ui, &mut trails, &[(false, "Deep sky"), (true, "Star trails")]) {
            self.job.trails = trails;
        }
        let row = |ui: &mut Ui, name: &str, what: &str, list: &mut Vec<PathBuf>, main: bool| -> bool {
            let mut changed = false;
            egui::Frame::new().fill(widgets::PANEL).stroke(Line::new(1.0, LINE)).corner_radius(R2).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(36.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.set_width(300.0);
                        ui.label(egui::RichText::new(name).size(14.0).color(TEXT));
                        ui.add(egui::Label::new(widgets::small(what)).wrap());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let kind = if main && list.is_empty() { B::Primary } else { B::Normal };
                        if widgets::btn(ui, None, "Add…", kind, true).clicked() {
                            let f = pick_files(name);
                            changed = !f.is_empty();
                            add(list, f);
                        }
                        if !list.is_empty() {
                            if widgets::icon_btn(ui, "x", "Clear", false, 26.0, 13.0).clicked() {
                                list.clear();
                            }
                            ui.label(egui::RichText::new(list.len().to_string()).size(14.0).color(TEXT2));
                        }
                    });
                });
            });
            changed
        };
        let j = &mut self.job;
        if row(ui, "Photos of the sky", if j.trails { "All of the shots, in order, with the camera fixed" } else { "The same part of the sky, many times. RAW is best" }, &mut j.lights, true) {
            self.error = None;
            if let Some(px) = j.lights.first().and_then(|p| pixels(p)) {
                self.px = px;
            }
        }
        row(ui, "Darks (optional)", "Same exposure and ISO with the lens cap on. Removes hot pixels", &mut j.darks, false);
        row(ui, "Flats (optional)", "An evenly lit surface, same lens and focus. Removes dust spots and dark corners", &mut j.flats, false);
        if !j.flats.is_empty() || !j.biases.is_empty() || self.more {
            row(ui, "Bias (optional)", "Lens cap on, fastest shutter speed. Makes flats more exact", &mut j.biases, false);
        }
        let arrow = if self.more { "chevD" } else { "chevR" };
        if widgets::btn(ui, Some(arrow), "More options", B::Ghost, true).clicked() {
            self.more = !self.more;
        }
        if self.more {
            use crate::develop::panels::slider;
            if !j.trails {
                if let Some(c) = slider(ui, "st-keep", "Keep best", j.keep as f64, 30.0, 100.0, 90.0, 1.0, 0, false, true) {
                    j.keep = c.value as u32;
                }
                ui.add(egui::Label::new(widgets::small("Percent of the photos to use: the sharpest ones.")).wrap());
                if let Some(c) = slider(ui, "st-sigma", "Rejection", j.sigma, 1.5, 6.0, 3.0, 0.1, 1, false, true) {
                    j.sigma = c.value;
                }
                ui.add(egui::Label::new(widgets::small("Lower takes out satellites and planes more strictly.")).wrap());
            }
            widgets::check(ui, &mut j.small, "Smaller working files (half the space, a little less exact)");
        }
        if let Some(e) = &self.error {
            ui.add(egui::Label::new(egui::RichText::new(e).size(13.0).color(WARN)).wrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_count_once() {
        let mut v = Vec::new();
        add(&mut v, ["/a/DSC_10.NEF", "/a/DSC_2.NEF", "/a/DSC_2.JPG", "/a/x.fit", "/a/notes.txt", "/a/DSC_2.NEF"].map(PathBuf::from).to_vec());
        assert_eq!(v, ["/a/DSC_2.NEF", "/a/DSC_10.NEF", "/a/x.fit"].map(PathBuf::from));
        let s = Stack { job: Job { lights: v, ..Job::default() }, ..Stack::default() };
        assert_eq!(s.save_to(), PathBuf::from("/a/Flightroom Astro/a.fit"));
    }
}
