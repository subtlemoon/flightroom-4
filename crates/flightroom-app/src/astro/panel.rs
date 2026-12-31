//! The Astro tab's right panel: Siril's steps in the order they run, then
//! Flightroom's nebula colors, brush and stars.

use super::{setup, tint, Astro, Edit};
use crate::app::Shared;
use crate::develop::panels::{header, slider, slider_ex};
use crate::theme::*;
use crate::widgets::{self, Kind as B};
use egui::{Rect, Sense, Stroke as Line, Ui};
use flightroom_astro::nebula::{Look, Tool, TINTS};
use flightroom_astro::steps::{self, Steps};

/// A slider over one of the edit's numbers.
struct Sl {
    label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    decimals: usize,
}

const fn sl(label: &'static str, min: f64, max: f64) -> Sl {
    Sl { label, min, max, step: 1.0, decimals: 0 }
}

/// Which section a setting belongs to: its values put back (Reset), or compared (edited).
fn reset(sec: &str, e: &mut Edit, d: &Edit) {
    let (s, ds) = (&mut e.steps, &d.steps);
    let mut l = (*e.look).clone();
    let dl = &*d.look;
    match sec {
        "background" => {
            l.retrim(s.trim, ds.trim);
            *s = Steps { trim: ds.trim, bg: ds.bg, bg_rbf: ds.bg_rbf, bg_degree: ds.bg_degree, bg_samples: ds.bg_samples, bg_tolerance: ds.bg_tolerance, bg_smooth: ds.bg_smooth, ..s.clone() };
        }
        "color" => {
            *s = Steps { stars: ds.stars, target: ds.target.clone(), ra: ds.ra, dec: ds.dec, focal: ds.focal, pixel: ds.pixel, green: ds.green, sat: ds.sat, ..s.clone() };
        }
        "detail" => *s = Steps { sharpen: ds.sharpen, denoise: ds.denoise, banding: ds.banding, banding_vert: ds.banding_vert, ..s.clone() },
        "stretch" => {
            *s = Steps { stretch: ds.stretch.clone(), shadows: ds.shadows, sky: ds.sky, low: ds.low, high: ds.high, lift: ds.lift, asinh: ds.asinh, asinh_black: ds.asinh_black, d: ds.d, b: ds.b, sp: ds.sp, lp: ds.lp, hp: ds.hp, ..s.clone() };
        }
        "nebula" => {
            l = Look { stars: l.stars, star_size: l.star_size, star_color: l.star_color, purple: l.purple, bright: l.bright, contrast: l.contrast, black: l.black, warmth: l.warmth, tint: l.tint, curves: l.curves, ..dl.clone() };
        }
        "stars" => l = Look { stars: dl.stars, star_size: dl.star_size, star_color: dl.star_color, purple: dl.purple, ..l },
        _ => l = Look { bright: dl.bright, contrast: dl.contrast, black: dl.black, warmth: dl.warmth, tint: dl.tint, curves: dl.curves.clone(), ..l },
    }
    if l != *e.look {
        e.look = std::sync::Arc::new(l);
    }
}

fn edited(sec: &str, e: &Edit, d: &Edit) -> bool {
    let mut x = e.clone();
    reset(sec, &mut x, d);
    x != *e
}

/// The panel's sections, in the order a photo is edited.
pub(super) const SECTIONS: [(&str, &str); 7] = [("background", "Background"), ("color", "Color"), ("detail", "Detail"), ("stretch", "Stretch"), ("nebula", "Nebula"), ("stars", "Stars"), ("finish", "Finish")];

impl Astro {
    pub(super) fn panel(&mut self, ui: &mut Ui, sh: &mut Shared) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 24 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                self.histogram(ui);
                ui.add_space(8.0);
                if widgets::btn_full(ui, Some("ai"), "Auto", B::Normal, true).on_hover_text("Settings that suit most photos of nebulae: a starting point").clicked() {
                    let linear = self.open.as_ref().is_some_and(|o| o.linear);
                    self.change(true, |e| *e = e.auto(linear));
                }
                self.problems(ui);
                ui.add_space(6.0);
                let base = Edit::new(self.open.as_ref().is_some_and(|o| o.linear));
                for (id, title) in SECTIONS {
                    let open = sh.cfg.astro_open.iter().any(|x| x == id);
                    let e = self.open.as_ref().is_some_and(|o| edited(id, &o.edit, &base));
                    let (click, clear, _) = header(ui, title, open, e);
                    if click {
                        if open {
                            sh.cfg.astro_open.retain(|x| x != id);
                        } else {
                            sh.cfg.astro_open.push(id.into());
                        }
                        sh.cfg.save();
                    }
                    if clear {
                        self.change(true, |e| reset(id, e, &base));
                    }
                    if open {
                        match id {
                            "background" => self.background(ui),
                            "color" => self.color(ui),
                            "detail" => self.detail(ui),
                            "stretch" => self.stretch(ui),
                            "nebula" => self.nebula(ui),
                            "stars" => self.stars(ui),
                            _ => self.finish(ui),
                        }
                        ui.add_space(10.0);
                    }
                }
                ui.add_space(12.0);
                let r = ui.add(egui::Label::new(widgets::small(format!("Processing by Siril {}. Nebula, Stars and Finish by Flightroom.", setup::VERSION))).wrap().sense(Sense::click()));
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("About Siril").clicked() {
                    self.credits = true;
                }
            });
        });
    }

    fn histogram(&self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 96.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect(rect, R2, WELL, Line::new(1.0, LINE), egui::StrokeKind::Inside);
        let Some(e) = &self.eng else { return };
        let Some(h) = e.out().hist.clone() else { return };
        let r = rect.shrink(1.0);
        let fill = |col: egui::Color32, y: &dyn Fn(usize) -> f32| {
            let mut m = egui::Mesh::default();
            for i in 0..128 {
                let x = r.left() + i as f32 / 127.0 * r.width();
                m.colored_vertex(egui::pos2(x, r.bottom()), col);
                m.colored_vertex(egui::pos2(x, r.bottom() - y(i) * r.height() * 0.95), col);
                if i > 0 {
                    let k = i as u32 * 2;
                    m.add_triangle(k - 2, k - 1, k);
                    m.add_triangle(k - 1, k + 1, k);
                }
            }
            p.add(m);
        };
        for (c, col) in [(0, [0xc8, 0x4a, 0x4a]), (1, [0x4a, 0xa8, 0x5c]), (2, [0x4a, 0x78, 0xd0])] {
            fill(egui::Color32::from_rgba_unmultiplied(col[0], col[1], col[2], 170), &|i| h[c][i]);
        }
        fill(egui::Color32::from_rgb(0x9c, 0x9c, 0x9c), &|i| h[0][i].min(h[1][i]).min(h[2][i]));
    }

    /// A step that couldn't be done, or all of them.
    fn problems(&mut self, ui: &mut Ui) {
        let Some(e) = &self.eng else { return };
        let (left, err) = {
            let o = e.out();
            (o.left_out.clone(), o.error.clone())
        };
        let mut lines: Vec<String> = left.iter().map(|(n, why)| why_left(n, why)).collect();
        lines.extend(err);
        for l in lines {
            ui.add_space(4.0);
            egui::Frame::new().fill(widgets::PANEL).stroke(Line::new(1.0, LINE)).corner_radius(R2).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(egui::RichText::new(l).size(12.0).color(WARN)).wrap());
            });
        }
    }

    fn step_slider(&mut self, ui: &mut Ui, id: &str, s: Sl, get: fn(&mut Steps) -> &mut f64, tip: &str) {
        let Some(o) = &mut self.open else { return };
        let v = *get(&mut o.edit.steps);
        let def = *get(&mut Steps::default());
        let r = ui.scope(|ui| slider(ui, id, s.label, v, s.min, s.max, def, s.step, s.decimals, false, true));
        let c = r.inner;
        hint(ui, r.response.rect, id, tip);
        if let Some(c) = c {
            self.change(c.done, |e| *get(&mut e.steps) = c.value);
        }
    }

    fn look_slider(&mut self, ui: &mut Ui, id: &str, s: Sl, get: fn(&mut Look) -> &mut f64, color: Option<egui::Color32>, tip: &str) {
        let Some(o) = &self.open else { return };
        let mut l = Look { strokes: Vec::new(), ..scalars(&o.edit.look) };
        let v = *get(&mut l);
        let def = *get(&mut Look::default());
        let r = ui.scope(|ui| slider_ex(ui, id, s.label, v, s.min, s.max, def, s.step, s.decimals, false, true, color));
        hint(ui, r.response.rect, id, tip);
        if let Some(c) = r.inner {
            self.look(c.done, |l| *get(l) = c.value);
        }
    }

    fn check(&mut self, ui: &mut Ui, label: &str, tip: &str, get: fn(&mut Steps) -> &mut bool) -> bool {
        let Some(o) = &mut self.open else { return false };
        let mut on = *get(&mut o.edit.steps);
        if small_check(ui, &mut on, label, tip) {
            self.change(true, |e| *get(&mut e.steps) = on);
        }
        on
    }

    fn background(&mut self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let r = ui.scope(|ui| slider(ui, "as-trim", "Trim edges", o.edit.steps.trim, 0.0, 20.0, 0.0, 0.5, 1, false, true));
        hint(ui, r.response.rect, "as-trim", "Takes ragged or dark edges off all four sides, in percent");
        if let Some(c) = r.inner {
            self.change(c.done, |e| {
                let was = std::mem::replace(&mut e.steps.trim, c.value);
                if !e.look.strokes.is_empty() {
                    std::sync::Arc::make_mut(&mut e.look).retrim(was, c.value);
                }
            });
        }
        if !self.check(ui, "Remove light pollution", "Evens out glow from cities and the moon, and color casts across the sky", |s| &mut s.bg) {
            return;
        }
        let Some(o) = &self.open else { return };
        let mut rbf = o.edit.steps.bg_rbf;
        if widgets::seg_small(ui, &mut rbf, &[(true, "Flexible"), (false, "Simple")]) {
            self.change(true, |e| e.steps.bg_rbf = rbf);
        }
        if rbf {
            self.step_slider(ui, "as-smooth", Sl { step: 0.05, decimals: 2, ..sl("Smoothness", 0.0, 1.0) }, |s| &mut s.bg_smooth, "Lower follows the glow more closely; higher keeps it gentle");
        } else {
            self.step_u32(ui, "as-degree", sl("Shape", 1.0, 4.0), |s| &mut s.bg_degree, "1 for an even slope, up to 4 for glow from several sides");
        }
        self.step_u32(ui, "as-samples", sl("Samples", 5.0, 50.0), |s| &mut s.bg_samples, "How many places across the sky are measured");
        self.step_slider(ui, "as-tol", Sl { step: 0.1, decimals: 1, ..sl("Tolerance", 0.0, 5.0) }, |s| &mut s.bg_tolerance, "Lower leaves out more bright places, so a nebula isn't taken for glow");
    }

    fn step_u32(&mut self, ui: &mut Ui, id: &str, s: Sl, get: fn(&mut Steps) -> &mut u32, tip: &str) {
        let Some(o) = &mut self.open else { return };
        let v = *get(&mut o.edit.steps) as f64;
        let def = *get(&mut Steps::default()) as f64;
        let r = ui.scope(|ui| slider(ui, id, s.label, v, s.min, s.max, def, 1.0, 0, false, true));
        hint(ui, r.response.rect, id, tip);
        if let Some(c) = r.inner {
            self.change(c.done, |e| *get(&mut e.steps) = c.value.round() as u32);
        }
    }

    fn color(&mut self, ui: &mut Ui) {
        self.check(ui, "Remove green noise", "Space has almost no green: what's left of it is noise", |s| &mut s.green);
        self.step_slider(ui, "as-sat", sl("Saturation", -100.0, 100.0), |s| &mut s.sat, "");
        if self.check(ui, "Colors from the stars", "Finds the photo in the sky and sets its colors by the catalogued colors of its stars. Needs the internet.", |s| &mut s.stars) {
            self.target(ui);
        }
    }

    /// What's in the photo, so its stars can be found.
    fn target(&mut self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let (name, focal, pixel) = (o.edit.steps.target.clone(), o.edit.steps.focal, o.edit.steps.pixel);
        let all = self.targets.get_or_insert_with(|| setup::catalogue().map(|c| steps::targets(&c)).unwrap_or_default());
        if !name.is_empty() {
            let mut clear = false;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&name).size(13.0).color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    clear = widgets::icon_btn(ui, "x", "Choose another", false, 20.0, 12.0).clicked();
                });
            });
            if clear {
                self.change(true, |e| e.steps.target.clear());
            }
        } else {
            widgets::input_h(ui, &mut self.find, "What's in the photo? M42, Orion…", ui.available_width(), 28.0);
            let mut pick = None;
            for t in steps::search(all, &self.find, 6) {
                let first = t.name.split(',').next().unwrap_or("").trim();
                let label = if first.is_empty() { t.id.clone() } else { format!("{} · {first}", t.id) };
                if widgets::Item::new(&label).show(ui) {
                    pick = Some((label.clone(), t.ra, t.dec));
                }
            }
            if let Some((l, ra, dec)) = pick {
                self.find.clear();
                self.change(true, |e| (e.steps.target, e.steps.ra, e.steps.dec) = (l, ra, dec));
            }
        }
        // Only when the photo doesn't say.
        let mut set = None;
        for (id, label, v, tip) in [("focal", "Focal length", focal, "In mm. Empty: as the photo says"), ("pixel", "Pixel size", pixel, "In µm, from the camera's specs. Empty: as the photo says")] {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(label).size(12.0).color(TEXT2)).on_hover_text(tip);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let key = ui.make_persistent_id(("astro-num", id));
                    let shown = if v > 0.0 { format!("{v}") } else { String::new() };
                    let mut t: String = ui.ctx().data(|d| d.get_temp(key)).unwrap_or(shown.clone());
                    let r = widgets::input_h(ui, &mut t, "From photo", 96.0, 26.0);
                    if r.has_focus() {
                        ui.ctx().data_mut(|d| d.insert_temp(key, t));
                    } else {
                        ui.ctx().data_mut(|d| d.remove::<String>(key));
                        if r.lost_focus() && t != shown {
                            set = Some((id, crate::develop::panels::eval_number(&t).unwrap_or(0.0).max(0.0)));
                        }
                    }
                });
            });
        }
        if let Some((id, v)) = set {
            self.change(true, |e| if id == "focal" { e.steps.focal = v } else { e.steps.pixel = v });
        }
    }

    fn detail(&mut self, ui: &mut Ui) {
        self.step_slider(ui, "as-denoise", sl("Denoise", 0.0, 100.0), |s| &mut s.denoise, "Siril's noise reduction");
        self.step_u32(ui, "as-sharpen", sl("Sharpen", 0.0, 30.0), |s| &mut s.sharpen, "Siril's deconvolution: undoes the blur of the air and the lens, measured on the stars. 10 is a good start");
        self.step_slider(ui, "as-band", sl("Banding", 0.0, 100.0), |s| &mut s.banding, "Takes off faint stripes that some cameras leave in dark photos");
        if self.open.as_ref().is_some_and(|o| o.edit.steps.banding > 0.0) {
            self.check(ui, "Stripes run up and down", "Off: the stripes run from left to right", |s| &mut s.banding_vert);
        }
    }

    fn stretch(&mut self, ui: &mut Ui) {
        const KINDS: [(&str, &str); 5] = [("auto", "Auto"), ("levels", "Levels"), ("asinh", "Asinh"), ("ghs", "Hyperbolic"), ("none", "None")];
        let Some(o) = &self.open else { return };
        let mut k = o.edit.steps.stretch.clone();
        let was = k.clone();
        let label = KINDS.iter().find(|x| x.0 == k).map_or("Auto", |x| x.1);
        widgets::Dd::from_id_salt("astro-stretch").width(ui.available_width()).size(26.0, 12.0).tip("How the dark photo is brightened").selected_text(label).show_ui(ui, |ui| {
            for ((id, l), h) in KINDS.iter().zip(["Finds it by itself", "Simple, by hand", "Keeps star colors", "Full control", "Already bright"]) {
                if widgets::Item::new(l).hint(h).checked(k == *id).show(ui) {
                    k = id.to_string();
                }
            }
        });
        if k != was {
            self.change(true, |e| e.steps.stretch = k.clone());
        }
        match k.as_str() {
            "auto" => {
                self.step_slider(ui, "as-sky", Sl { step: 0.01, decimals: 2, ..sl("Sky", 0.05, 0.4) }, |s| &mut s.sky, "How bright the sky ends up");
                self.step_slider(ui, "as-shadows", Sl { step: 0.1, decimals: 1, ..sl("Black point", -5.0, 0.0) }, |s| &mut s.shadows, "Closer to 0 makes the sky darker and hides faint parts");
            }
            "levels" => {
                self.step_slider(ui, "as-lift", Sl { step: 0.5, decimals: 1, ..sl("Midtones", 0.0, 100.0) }, |s| &mut s.lift, "How much the dark parts are brightened");
                self.step_slider(ui, "as-low", Sl { step: 0.0005, decimals: 4, ..sl("Black point", 0.0, 0.1) }, |s| &mut s.low, "What becomes black: keep it left of the sky");
                self.step_slider(ui, "as-high", Sl { step: 0.01, decimals: 2, ..sl("White point", 0.1, 1.0) }, |s| &mut s.high, "What becomes white: lower burns out bright stars");
            }
            "asinh" => {
                self.step_slider(ui, "as-asinh", sl("Amount", 1.0, 1000.0), |s| &mut s.asinh, "How much the dark parts are brightened");
                self.step_slider(ui, "as-asinhb", Sl { step: 0.0005, decimals: 4, ..sl("Black point", 0.0, 0.1) }, |s| &mut s.asinh_black, "What becomes black: keep it left of the sky");
            }
            "ghs" => {
                self.step_slider(ui, "as-d", Sl { step: 0.1, decimals: 1, ..sl("Amount", 0.0, 10.0) }, |s| &mut s.d, "How strong the stretch is");
                self.step_slider(ui, "as-b", Sl { step: 0.1, decimals: 1, ..sl("Focus", -5.0, 15.0) }, |s| &mut s.b, "Higher puts more of the stretch around the center");
                self.step_slider(ui, "as-sp", Sl { step: 0.001, decimals: 3, ..sl("Center", 0.0, 0.3) }, |s| &mut s.sp, "The brightness that's stretched most: just over the sky's");
                self.step_slider(ui, "as-lp", Sl { step: 0.001, decimals: 3, ..sl("Protect dark", 0.0, 0.3) }, |s| &mut s.lp, "Below this, the sky's noise is brightened less");
                self.step_slider(ui, "as-hp", Sl { step: 0.01, decimals: 2, ..sl("Protect light", 0.0, 1.0) }, |s| &mut s.hp, "Lower keeps the stars from growing");
            }
            _ => {}
        }
    }

    fn nebula(&mut self, ui: &mut Ui) {
        self.brushes(ui);
        ui.add_space(6.0);
        self.look_slider(ui, "as-faint", sl("Faint glow", 0.0, 100.0), |l| &mut l.faint, None, "Lifts the dim outer parts out of the sky");
        self.look_slider(ui, "as-structure", sl("Structure", -100.0, 100.0), |l| &mut l.structure, None, "Contrast in clouds and dust lanes; stars stay as they are");
        self.look_slider(ui, "as-core", sl("Bright core", 0.0, 100.0), |l| &mut l.core, None, "Holds back a burnt-out middle, such as Orion's");
        ui.add_space(4.0);
        let c = |i: usize| super::tint(TINTS[i].0).map(|c| c.gamma_multiply(0.75));
        self.look_slider(ui, "as-ha", sl("Red", -100.0, 100.0), |l| &mut l.ha, c(0), "Hydrogen: the red of most nebulae");
        self.look_slider(ui, "as-oiii", sl("Teal", -100.0, 100.0), |l| &mut l.oiii, c(1), "Oxygen: the teal in the middle of nebulae");
        self.look_slider(ui, "as-blue", sl("Blue", -100.0, 100.0), |l| &mut l.blue, c(2), "Dust lit by young stars, as around the Pleiades");
        self.look_slider(ui, "as-dust", sl("Gold", -100.0, 100.0), |l| &mut l.dust, c(3), "Warm dust, and the Milky Way's middle");
        self.look_slider(ui, "as-color", sl("All colors", -100.0, 100.0), |l| &mut l.color, None, "Every color of the nebula, not the stars or the sky");
        ui.add_space(4.0);
        const P: [(&str, &str); 3] = [("", "Natural"), ("hoo", "Red and teal"), ("sho", "Hubble: gold and blue")];
        let Some(o) = &self.open else { return };
        let was = o.edit.look.palette.clone();
        let mut now = was.clone();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Palette").size(12.0).color(egui::Color32::from_rgb(0xb4, 0xb4, 0xb4)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::Dd::from_id_salt("astro-palette").width(196.0).size(26.0, 12.0).tip("Shows hydrogen and oxygen in other colors. Best with a dual-band filter").selected_text(P.iter().find(|p| p.0 == was).map_or("Natural", |p| p.1)).show_ui(ui, |ui| {
                    for (k, n) in P {
                        if widgets::Item::new(n).checked(k == now).show(ui) {
                            now = k.into();
                        }
                    }
                });
            });
        });
        if now != was {
            self.look(true, |l| l.palette = now.clone());
        }
        if !now.is_empty() {
            self.look_slider(ui, "as-mix", sl("Amount", 0.0, 100.0), |l| &mut l.palette_mix, None, "");
        }
    }

    /// The nebula brush: what it does, its size and strength.
    fn brushes(&mut self, ui: &mut Ui) {
        const T: [(Tool, &str, &str); 7] = [
            (Tool::Reveal, "luminance", "Reveal: brings out faint glow where you paint"),
            (Tool::Red, "", "Red: strengthens hydrogen's red"),
            (Tool::Teal, "", "Teal: strengthens oxygen's teal"),
            (Tool::Blue, "", "Blue: strengthens dust lit by stars"),
            (Tool::Gold, "", "Gold: strengthens warm dust"),
            (Tool::Darken, "burn", "Darken the sky"),
            (Tool::Erase, "eraser", "Erase what you painted"),
        ];
        ui.horizontal(|ui| {
            ui.add(crate::theme::icon("brush", 14.0, MUTED));
            ui.label(egui::RichText::new("Nebula brush").size(12.0).color(MUTED));
            let n = self.open.as_ref().map_or(0, |o| o.edit.look.strokes.len());
            if n > 0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_btn(ui, "trash", "Remove all brush strokes", false, 20.0, 13.0).clicked() {
                        self.look(true, |l| l.strokes.clear());
                    }
                });
            }
        });
        let gap = 4.0;
        let w = (ui.available_width() - gap * 6.0) / 7.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (t, icon, tip) in T {
                let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 32.0), Sense::click());
                let on = self.brush.tool == Some(t);
                let hot = resp.hovered();
                let p = ui.painter();
                p.rect(r, R, if on { SEL } else if hot { HOVER } else { widgets::PANEL }, Line::new(1.0, if on { ACCENT } else { LINE }), egui::StrokeKind::Inside);
                match tint(t) {
                    Some(c) => {
                        p.circle_filled(r.center(), 7.0, c.gamma_multiply(if on || hot { 1.0 } else { 0.85 }));
                    }
                    None => crate::theme::icon(icon, 16.0, if on || hot { TEXT } else { TEXT2 }).paint_at(ui, Rect::from_center_size(r.center(), egui::vec2(16.0, 16.0))),
                }
                if resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.brush.tool = (!on).then_some(t);
                    self.before = false;
                }
            }
        });
        if self.brush.tool.is_some() {
            ui.add_space(2.0);
            if let Some(c) = slider(ui, "as-bsize", "Size", (self.brush.size * 1000.0) as f64, 4.0, 300.0, 40.0, 1.0, 0, true, true) {
                self.brush.size = c.value as f32 / 1000.0;
            }
            if let Some(c) = slider(ui, "as-bstr", "Strength", (self.brush.strength * 100.0) as f64, 1.0, 100.0, 50.0, 1.0, 0, false, true) {
                self.brush.strength = c.value as f32 / 100.0;
            }
        }
    }

    fn stars(&mut self, ui: &mut Ui) {
        self.look_slider(ui, "as-stars", sl("Stars", 0.0, 100.0), |l| &mut l.stars, None, "0 leaves only the nebula");
        self.look_slider(ui, "as-ssize", sl("Smaller", 0.0, 100.0), |l| &mut l.star_size, None, "Makes stars smaller so the nebula stands out");
        self.look_slider(ui, "as-scolor", sl("Star color", -100.0, 100.0), |l| &mut l.star_color, None, "");
        self.look_slider(ui, "as-purple", sl("Purple fringe", 0.0, 100.0), |l| &mut l.purple, None, "Takes the violet rings off bright stars");
    }

    fn finish(&mut self, ui: &mut Ui) {
        self.look_slider(ui, "as-warm", sl("Warmth", -100.0, 100.0), |l| &mut l.warmth, None, "Bluer or more orange");
        self.look_slider(ui, "as-tint", sl("Tint", -100.0, 100.0), |l| &mut l.tint, None, "Greener or pinker");
        self.look_slider(ui, "as-bright", sl("Brightness", -100.0, 100.0), |l| &mut l.bright, None, "");
        self.look_slider(ui, "as-contrast", sl("Contrast", -100.0, 100.0), |l| &mut l.contrast, None, "");
        self.look_slider(ui, "as-black", sl("Blacks", -100.0, 100.0), |l| &mut l.black, None, "Higher makes the sky darker");
        self.curves(ui);
    }

    /// The curve: light, or one color. Drag to bend it, double-click a point to take it off.
    fn curves(&mut self, ui: &mut Ui) {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Curve").size(12.0).color(MUTED)).on_hover_text("Drag to bend it. Double-click a point to remove it");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::seg_small(ui, &mut self.curve, &[(0, "All"), (1, "Red"), (2, "Green"), (3, "Blue")]);
            });
        });
        ui.add_space(6.0);
        let Some(o) = &self.open else { return };
        let ch = self.curve;
        let mut pts = o.edit.look.curves[ch].clone();
        if pts.len() < 2 {
            pts = vec![[0.0, 0.0], [255.0, 255.0]];
        }
        if let Some((v, done)) = crate::develop::curve_box(ui, &pts, ch, &mut self.curve_held) {
            let v = if v == [[0.0, 0.0], [255.0, 255.0]] { Vec::new() } else { v };
            self.look(done, |l| l.curves[ch] = v);
        }
    }
}

/// A look without its strokes (they can be long, and a slider doesn't need them).
fn scalars(l: &Look) -> Look {
    Look { strokes: Vec::new(), palette: l.palette.clone(), curves: Default::default(), ..*l }
}

/// A tooltip over a slider's label.
fn hint(ui: &mut Ui, row: Rect, id: &str, tip: &str) {
    if tip.is_empty() {
        return;
    }
    let r = Rect::from_min_size(row.min, egui::vec2(76.0, 22.0));
    ui.interact(r, ui.scope_id().with(("hint", id)), Sense::hover()).on_hover_text(tip);
}

/// A 12 px check row, as tall as a slider.
fn small_check(ui: &mut Ui, on: &mut bool, label: &str, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
    let b = Rect::from_center_size(egui::pos2(r.left() + 6.5, r.center().y), egui::vec2(13.0, 13.0));
    widgets::paint_check(ui, b, *on, resp.hovered());
    ui.painter().text(egui::pos2(r.left() + 21.0, r.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), if resp.hovered() { TEXT } else { TEXT2 });
    let c = resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    if c {
        *on = !*on;
    }
    c
}

/// Why a step was left out, in plain words.
fn why_left(step: &str, why: &str) -> String {
    let l = why.to_lowercase();
    let what = match step {
        "Matching the star catalog" => "Colors from the stars couldn't be set",
        "Sharpening" => "Sharpening was left out",
        _ => return format!("{step} was left out. {why}"),
    };
    let because = if step == "Sharpening" && (l.contains("star") || l.contains("psf")) {
        "Siril didn't find enough clear stars to measure the blur.".into()
    } else if l.contains("network") || l.contains("curl") || l.contains("server") || l.contains("fetch") || l.contains("download") || l.contains("create catalogue file") {
        "The star catalog couldn't be reached. Check the internet connection, or try again later: its server is sometimes down.".into()
    } else if l.contains("focal") || l.contains("pixel") {
        "Fill in the focal length and pixel size.".into()
    } else if step == "Matching the star catalog" {
        format!("Check what's in the photo and the focal length. {why}")
    } else {
        why.to_string()
    };
    format!("{what}. {because}")
}
