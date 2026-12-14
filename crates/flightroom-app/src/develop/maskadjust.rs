//! The selected mask's settings in the right panel (3.x masks.jsx MaskAdjust),
//! laid out like Lightroom's mask panel: tools to add to it, the selected
//! part's own settings, preset and amount, then Tone, Color, Point Color,
//! Curve, Effects and Detail, each with an eye to compare without it.

use super::masking::{self, def_of, keep, new_part, AI_TYPES, PART_TYPES, PRESETS};
use super::{panels, rpanel, Develop};
use crate::theme::{self, *};
use crate::widgets;
use egui::{Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, Ui};
use flightroom_engine::params::LINEAR_CURVE;
use serde_json::{json, Value};
use std::collections::HashSet;

type Sl = (&'static str, &'static str, f64, f64, f64, usize);

const TONE: &[Sl] = &[
    ("exposure", "Exposure", -4.0, 4.0, 0.01, 2),
    ("contrast", "Contrast", -100.0, 100.0, 1.0, 0),
    ("highlights", "Highlights", -100.0, 100.0, 1.0, 0),
    ("shadows", "Shadows", -100.0, 100.0, 1.0, 0),
    ("whites", "Whites", -100.0, 100.0, 1.0, 0),
    ("blacks", "Blacks", -100.0, 100.0, 1.0, 0),
];
const EFFECTS: &[Sl] = &[
    ("texture", "Texture", -100.0, 100.0, 1.0, 0),
    ("clarity", "Clarity", -100.0, 100.0, 1.0, 0),
    ("dehaze", "Dehaze", -100.0, 100.0, 1.0, 0),
    ("glow", "Glow", -100.0, 100.0, 1.0, 0),
];
const GRAIN: &[Sl] = &[("grain", "Amount", 0.0, 100.0, 1.0, 0), ("grainSize", "Size", 0.0, 100.0, 1.0, 0), ("grainRough", "Roughness", 0.0, 100.0, 1.0, 0)];
const DETAIL: &[Sl] = &[
    ("sharpness", "Sharpness", -100.0, 100.0, 1.0, 0),
    ("noise", "Noise Reduction", -100.0, 100.0, 1.0, 0),
    ("moire", "Moire Reduction", -100.0, 100.0, 1.0, 0),
    ("defringe", "Defringe", -100.0, 100.0, 1.0, 0),
];
const COLOR_KEYS: [&str; 4] = ["temp", "tint", "hue", "saturation"];
/// Point Color's sliders: key, label, min, max, default.
const POINT_SLIDERS: [(&str, &str, f64, f64, f64); 5] =
    [("hue", "Hue Shift", -100.0, 100.0, 0.0), ("sat", "Sat Shift", -100.0, 100.0, 0.0), ("lum", "Lum Shift", -100.0, 100.0, 0.0), ("variance", "Variance", 0.0, 100.0, 50.0), ("range", "Range", 0.0, 100.0, 50.0)];
const CURVE_TABS: [(&str, &str); 4] = [("curve", "RGB"), ("curveR", "Red"), ("curveG", "Green"), ("curveB", "Blue")];
const SECTIONS: [(&str, &str); 6] = [("tone", "Tone"), ("color", "Color"), ("point", "Point Color"), ("curve", "Curve"), ("effects", "Effects"), ("detail", "Detail")];

fn sec_keys(sec: &str) -> Vec<&'static str> {
    match sec {
        "tone" => TONE.iter().map(|s| s.0).collect(),
        "color" => COLOR_KEYS.to_vec(),
        "effects" => EFFECTS.iter().chain(GRAIN).map(|s| s.0).collect(),
        "detail" => DETAIL.iter().map(|s| s.0).collect(),
        _ => Vec::new(),
    }
}

fn is_linear(c: &Value) -> bool {
    c.as_array().is_some_and(|a| {
        a.len() == LINEAR_CURVE.len() && a.iter().zip(LINEAR_CURVE.iter()).all(|(p, q)| p[0].as_f64() == Some(q[0]) && p[1].as_f64() == Some(q[1]))
    })
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::Null => false,
        _ => true,
    }
}

/// 3.x hsl() to a colour.
fn hsl(h: f64, s: f64, l: f64) -> Color32 {
    let (s, l) = (s / 100.0, l / 100.0);
    let a = s * l.min(1.0 - l);
    let f = |n: f64| {
        let k = (n + h / 30.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Color32::from_rgb((f(0.0) * 255.0).round() as u8, (f(8.0) * 255.0).round() as u8, (f(4.0) * 255.0).round() as u8)
}

/// 3.x .icon-btn.sm (26 px, a 15 px icon), `on` with the selection colour.
fn icon_sm(ui: &mut Ui, icon: &str, tip: &str, on: bool) -> egui::Response {
    widgets::icon_btn(ui, icon, tip, on, 26.0, 15.0)
}

impl Develop {
    pub(super) fn mask_adjust(&mut self, ui: &mut Ui) {
        let Some(m) = self.sel_mask().cloned() else { return };
        let id = m["id"].as_str().unwrap_or("").to_string();
        let parts: Vec<Value> = m["parts"].as_array().cloned().unwrap_or_default();
        let part = self.mk.sel.as_ref().and_then(|s| parts.iter().find(|p| p["id"].as_str() == Some(&s.1))).cloned();
        let edited = m["adj"].as_object().is_some_and(|a| a.values().any(truthy)) || truthy(&m["tint"]) || truthy(&m["point"]) || truthy(&m["curve"]);
        ui.add_space(6.0);
        // .dev-section.dev-tool: a bordered card.
        egui::Frame::new().fill(widgets::PANEL).stroke(Stroke::new(1.0, LINE2)).corner_radius(CornerRadius::same(R)).inner_margin(egui::Margin { left: 10, right: 10, top: 0, bottom: 8 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            // Head: the mask's icon and name, and its reset.
            let (head, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::hover());
            theme::icon("mask", 14.0, TEXT).paint_at(ui, Rect::from_center_size(egui::pos2(head.left() + 9.0, head.center().y), egui::vec2(14.0, 14.0)));
            ui.painter().text(egui::pos2(head.left() + 24.0, head.center().y), Align2::LEFT_CENTER, m["name"].as_str().unwrap_or(""), theme::semibold(13.0), TEXT);
            if edited {
                let b = Rect::from_center_size(egui::pos2(head.right() - 11.0, head.center().y), egui::vec2(22.0, 22.0));
                let r = ui.interact(b, ui.scope_id().with("mask-reset"), Sense::click()).on_hover_text("Reset this mask's sliders");
                widgets::paint_icon_btn(ui, b, &r, "reset", false, 13.0, true);
                if r.clicked() {
                    self.edit_mask(&id, |m| {
                        m["adj"] = json!({});
                        m["tint"] = Value::Null;
                        m["point"] = Value::Null;
                        m["curve"] = Value::Null;
                        m["off"] = json!({});
                    }, true);
                }
            }

            // .mask-tools: add to this mask (AI ones in their glowing group, then the drawn ones).
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let start = ui.cursor().min;
                let mut ai_rect = Rect::NOTHING;
                for (t, label, _, _) in AI_TYPES {
                    let r = icon_sm(ui, t, &format!("Add {} (AI)", label.to_lowercase()), false);
                    ai_rect = ai_rect.union(r.rect);
                    if r.clicked() {
                        self.run_ai(t, Some((id.clone(), "add".into())));
                    }
                }
                let _ = start;
                masking::ai_ring(ui, ai_rect.expand(1.0), false);
                ui.add_space(8.0);
                for (t, label) in PART_TYPES {
                    let on = part.as_ref().is_some_and(|p| p["type"] == t);
                    if icon_sm(ui, t, &format!("Add {}", label.to_lowercase()), on).clicked() {
                        let pid = self.mk.new_id();
                        let p = new_part(pid, t, if t == "luminance" { "intersect" } else { "add" });
                        self.add_part(&id, p);
                    }
                }
            });
            ui.add_space(4.0);
            let y = ui.cursor().top();
            ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, LINE));
            ui.add_space(4.0);

            // The selected part's own settings (.mask-tool).
            if let Some(p) = part.as_ref().filter(|p| p["type"] != "ai") {
                self.part_tool(ui, &id, p, parts.len());
            }

            // Preset, Amount, Invert, Reset Sliders Automatically.
            let preset = PRESETS.iter().find(|(_, a)| {
                let mut keys: HashSet<&str> = a.iter().map(|x| x.0).collect();
                if let Some(o) = m["adj"].as_object() {
                    for (k, v) in o {
                        if v.as_f64().unwrap_or(0.0) != def_of(k) {
                            keys.insert(k.as_str());
                        }
                    }
                }
                keys.iter().all(|k| a.iter().find(|x| x.0 == *k).map_or(def_of(k), |x| x.1) == m["adj"][*k].as_f64().unwrap_or(def_of(k)))
            });
            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                ui.label(widgets::dim("Preset"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    rpanel::dd("mask-preset", preset.map_or("Custom", |p| p.0).to_string()).show_ui(ui, |ui| {
                        ui.add_enabled(false, egui::Button::selectable(preset.is_none(), "Custom"));
                        for (name, a) in PRESETS {
                            if ui.selectable_label(preset.is_some_and(|p| p.0 == name), name).clicked() {
                                let adj: serde_json::Map<String, Value> = a.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
                                self.edit_mask(&id, move |m| m["adj"] = Value::Object(adj), true);
                            }
                        }
                    });
                });
            });
            let amount = m["amount"].as_f64().unwrap_or(100.0);
            if let Some(c) = panels::slider(ui, "mask-amount", "Amount", amount, 0.0, 200.0, 100.0, 1.0, 0, false, true) {
                self.edit_mask(&id, move |m| m["amount"] = json!(c.value), c.done);
            }
            let mut inv = truthy(&m["invert"]);
            if widgets::check(ui, &mut inv, "Invert").changed() {
                self.edit_mask(&id, move |m| m["invert"] = json!(inv), true);
            }
            let mut ra = self.mk.opts.reset_auto;
            if widgets::check(ui, &mut ra, "Reset Sliders Automatically").changed() {
                self.mk.opts.reset_auto = ra;
                keep("mask-options.json", &self.mk.opts);
            }
            ui.add_space(6.0);

            for (sec, title) in SECTIONS {
                self.mask_section(ui, &m, &id, sec, title);
            }

            // Foot: Delete All Masks, Close (Esc).
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if widgets::btn(ui, None, "Delete All Masks", widgets::Kind::Ghost, true).clicked() {
                    self.edit_masks(|ms| ms.clear(), true);
                    self.mk.sel = None;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::btn(ui, None, "Close", widgets::Kind::Normal, true).on_hover_text("Esc").clicked() {
                        self.mk.sel = None;
                    }
                });
            });
        });
    }

    /// The selected part (.mask-tool): its title with Add / Subtract, then its own settings.
    fn part_tool(&mut self, ui: &mut Ui, id: &str, p: &Value, n_parts: usize) {
        let t = p["type"].as_str().unwrap_or("");
        let pid = p["id"].as_str().unwrap_or("").to_string();
        let set = |this: &mut Develop, kv: Vec<(&'static str, Value)>, done: bool| {
            let pid = pid.clone();
            this.edit_mask(id, move |m| {
                if let Some(x) = m["parts"].as_array_mut().and_then(|a| a.iter_mut().find(|x| x["id"].as_str() == Some(&pid))) {
                    for (k, v) in kv {
                        x[k] = v;
                    }
                }
            }, done);
        };
        let label = PART_TYPES.iter().find(|x| x.0 == t).map_or("", |x| x.1);
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            let ir = ui.allocate_exact_size(egui::vec2(13.0, 13.0), Sense::hover()).0;
            theme::icon(t, 13.0, TEXT).paint_at(ui, ir);
            ui.label(egui::RichText::new(label).font(theme::semibold(12.0)).color(TEXT));
            if n_parts > 1 && t != "luminance" {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut mode = if p["mode"] == "subtract" { "subtract" } else { "add" };
                    if widgets::seg_small(ui, &mut mode, &[("add", "Add"), ("subtract", "Subtract")]) {
                        set(self, vec![("mode", json!(mode))], true);
                    }
                });
            }
        });
        let note = |ui: &mut Ui, s: &str| {
            ui.add(egui::Label::new(widgets::faint(s)).wrap());
        };
        match t {
            "brush" => {
                let mut erase = self.mk.brush.erase;
                if widgets::seg_small(ui, &mut erase, &[(false, "Paint"), (true, "Erase")]) {
                    self.mk.brush.erase = erase;
                    keep("brush.json", &self.mk.brush);
                }
                let b = self.mk.brush.clone();
                for (k, label, v, min, d) in [("size", "Size", b.size, 1.0, 20.0), ("feather", "Feather", b.feather, 0.0, 50.0), ("flow", "Flow", b.flow, 1.0, 100.0)] {
                    if let Some(c) = panels::slider(ui, &format!("brush-{k}"), label, v, min, 100.0, d, 1.0, 0, false, true) {
                        match k {
                            "size" => self.mk.brush.size = c.value,
                            "feather" => self.mk.brush.feather = c.value,
                            _ => self.mk.brush.flow = c.value,
                        }
                        if c.done {
                            keep("brush.json", &self.mk.brush);
                        }
                    }
                }
                note(ui, &format!("Paint on the photo. Hold Alt to {}; [ and ] change the size.", if self.mk.brush.erase { "paint" } else { "erase" }));
            }
            "linear" => note(
                ui,
                if p["placed"] == json!(false) {
                    "Drag on the photo, from where the change is full to where it fades out."
                } else {
                    "Drag the end dots to stretch it, the middle dot to move it."
                },
            ),
            "radial" => {
                if p["placed"] == json!(false) {
                    note(ui, "Drag on the photo from the centre outward.");
                } else {
                    note(ui, "Drag the centre to move it, the side dots to size it, the top dot to rotate it (Shift snaps to 15°).");
                }
                if let Some(c) = panels::slider(ui, "rad-feather", "Feather", p["feather"].as_f64().unwrap_or(50.0), 0.0, 100.0, 50.0, 1.0, 0, false, true) {
                    set(self, vec![("feather", json!(c.value))], c.done);
                }
                if let Some(c) = panels::slider(ui, "rad-angle", "Angle", p["angle"].as_f64().unwrap_or(0.0), -180.0, 180.0, 0.0, 1.0, 0, false, true) {
                    set(self, vec![("angle", json!(c.value))], c.done);
                }
                let mut pin = truthy(&p["invert"]);
                if widgets::check(ui, &mut pin, "Outside the shape").changed() {
                    set(self, vec![("invert", json!(pin))], true);
                }
            }
            "luminance" => {
                let (lo, hi) = (p["lo"].as_f64().unwrap_or(0.0), p["hi"].as_f64().unwrap_or(50.0));
                // .mask-lum-bar: black to white, the range outlined.
                ui.add_space(4.0);
                let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 10.0), Sense::hover());
                let mut mesh = egui::Mesh::default();
                for (x, c) in [(bar.left(), Color32::BLACK), (bar.right(), Color32::WHITE)] {
                    mesh.colored_vertex(egui::pos2(x, bar.top()), c);
                    mesh.colored_vertex(egui::pos2(x, bar.bottom()), c);
                }
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(1, 3, 2);
                ui.painter().add(mesh);
                ui.painter().rect_stroke(bar, CornerRadius::same(5), Stroke::new(1.0, LINE2), egui::StrokeKind::Outside);
                let sx = |v: f64| bar.left() + (v / 100.0) as f32 * bar.width();
                let span = Rect::from_min_max(egui::pos2(sx(lo), bar.top() - 2.0), egui::pos2(sx(hi.max(lo)), bar.bottom() + 2.0));
                ui.painter().rect_stroke(span, CornerRadius::same(4), Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
                ui.add_space(4.0);
                if let Some(c) = panels::slider(ui, "lum-lo", "Range low", lo, 0.0, 100.0, 0.0, 1.0, 0, false, true) {
                    set(self, vec![("lo", json!(c.value)), ("hi", json!(hi.max(c.value)))], c.done);
                }
                if let Some(c) = panels::slider(ui, "lum-hi", "Range high", hi, 0.0, 100.0, 50.0, 1.0, 0, false, true) {
                    set(self, vec![("hi", json!(c.value)), ("lo", json!(lo.min(c.value)))], c.done);
                }
                if let Some(c) = panels::slider(ui, "lum-smooth", "Smoothness", p["smooth"].as_f64().unwrap_or(20.0), 0.0, 100.0, 20.0, 1.0, 0, false, true) {
                    set(self, vec![("smooth", json!(c.value))], c.done);
                }
                note(ui, "Keeps the mask to parts of the photo this bright (0 is black, 100 white).");
            }
            _ => {}
        }
        ui.add_space(4.0);
    }

    /// The mask's sliders for one key.
    fn adj_sliders(&mut self, ui: &mut Ui, m: &Value, id: &str, list: &[Sl]) {
        for &(k, label, min, max, step, dec) in list {
            let v = m["adj"][k].as_f64().unwrap_or(def_of(k));
            if let Some(c) = panels::slider(ui, &format!("mask-{k}"), label, v, min, max, def_of(k), step, dec, false, true) {
                self.set_adj(id, k, c.value, c.done);
            }
        }
    }

    fn set_adj(&mut self, id: &str, k: &'static str, v: f64, done: bool) {
        self.edit_mask(id, move |m| {
            if !m["adj"].is_object() {
                m["adj"] = json!({});
            }
            m["adj"][k] = json!(v);
        }, done);
    }

    /// One section (.mask-sec): caret and title, its reset when changed, its eye; then its body when open.
    fn mask_section(&mut self, ui: &mut Ui, m: &Value, id: &str, sec: &'static str, title: &str) {
        let open = self.mk.opts.open.get(sec).copied().unwrap_or(false);
        let off = truthy(&m["off"][sec]);
        let dirty = sec_keys(sec).iter().any(|k| m["adj"][*k].as_f64().is_some_and(|v| v != def_of(k)))
            || (sec == "color" && m["tint"]["sat"].as_f64().unwrap_or(0.0) != 0.0)
            || (sec == "point" && m["point"].is_object())
            || (sec == "curve" && (m["curve"].as_object().is_some_and(|c| c.values().any(|v| !is_linear(v))) || m["refineSat"].as_f64().unwrap_or(100.0) != 100.0));
        let y = ui.cursor().top();
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, LINE));
        let (head, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::click());
        ui.painter().text(egui::pos2(head.left() + 2.0, head.center().y), Align2::LEFT_CENTER, if open { "▾" } else { "▸" }, FontId::proportional(11.0), MUTED);
        ui.painter().text(egui::pos2(head.left() + 16.0, head.center().y), Align2::LEFT_CENTER, title, FontId::proportional(13.0), if off { MUTED } else { TEXT });
        // The eye at the right, the reset before it.
        let eye = Rect::from_center_size(egui::pos2(head.right() - 10.0, head.center().y), egui::vec2(20.0, 20.0));
        let er = ui.interact(eye, ui.scope_id().with(("mask-eye", sec)), Sense::click()).on_hover_text(if off { format!("Turn {title} back on") } else { format!("Hide {title} to compare") });
        widgets::paint_icon_btn(ui, eye, &er, if off { "eyeOff" } else { "eye" }, off, 13.0, true);
        let mut reset = false;
        if dirty {
            let rr = Rect::from_center_size(egui::pos2(eye.left() - 13.0, head.center().y), egui::vec2(20.0, 20.0));
            let r = ui.interact(rr, ui.scope_id().with(("mask-sec-reset", sec)), Sense::click()).on_hover_text(format!("Reset {title}"));
            widgets::paint_icon_btn(ui, rr, &r, "reset", false, 12.0, true);
            reset = r.clicked();
        }
        if er.clicked() {
            self.edit_mask(id, move |m| {
                if !m["off"].is_object() {
                    m["off"] = json!({});
                }
                m["off"][sec] = json!(!off);
            }, true);
        } else if reset {
            let keys = sec_keys(sec);
            self.edit_mask(id, move |m| {
                if let Some(a) = m["adj"].as_object_mut() {
                    for k in keys {
                        a.remove(k);
                    }
                }
                match sec {
                    "color" => {
                        m["tint"] = Value::Null;
                        m["fineHue"] = json!(false);
                    }
                    "point" => m["point"] = Value::Null,
                    "curve" => {
                        m["curve"] = Value::Null;
                        m["refineSat"] = json!(100);
                    }
                    _ => {}
                }
            }, true);
        } else if resp.clicked() {
            self.mk.opts.open.insert(sec.to_string(), !open);
            keep("mask-options.json", &self.mk.opts);
        }
        if !open {
            return;
        }
        ui.scope(|ui| {
            if off {
                ui.multiply_opacity(0.5);
            }
            match sec {
                "tone" => self.adj_sliders(ui, m, id, TONE),
                "color" => self.color_sec(ui, m, id),
                "point" => self.point_sec(ui, m, id),
                "curve" => self.curve_sec(ui, m, id),
                "effects" => {
                    self.adj_sliders(ui, m, id, EFFECTS);
                    ui.label(egui::RichText::new("Grain").font(theme::semibold(12.0)).color(TEXT));
                    self.adj_sliders(ui, m, id, GRAIN);
                }
                _ => self.adj_sliders(ui, m, id, DETAIL),
            }
            ui.add_space(8.0);
        });
    }

    fn color_sec(&mut self, ui: &mut Ui, m: &Value, id: &str) {
        let adj = |k: &str| m["adj"][k].as_f64().unwrap_or(0.0);
        for (k, label) in [("temp", "Temp"), ("tint", "Tint")] {
            if let Some(c) = panels::slider(ui, &format!("mask-{k}"), label, adj(k), -100.0, 100.0, 0.0, 1.0, 0, false, true) {
                self.set_adj(id, k, c.value, c.done);
            }
        }
        let fine = truthy(&m["fineHue"]);
        let c = if fine {
            panels::slider(ui, "mask-hue", "Hue", adj("hue").clamp(-10.0, 10.0), -10.0, 10.0, 0.0, 0.1, 1, false, true)
        } else {
            panels::slider(ui, "mask-hue", "Hue", adj("hue"), -100.0, 100.0, 0.0, 1.0, 0, false, true)
        };
        if let Some(c) = c {
            self.set_adj(id, "hue", c.value, c.done);
        }
        let mut f = fine;
        if widgets::check(ui, &mut f, "Use Fine Adjustment").changed() {
            self.edit_mask(id, move |m| m["fineHue"] = json!(f), true);
        }
        if let Some(c) = panels::slider(ui, "mask-saturation", "Saturation", adj("saturation"), -100.0, 100.0, 0.0, 1.0, 0, false, true) {
            self.set_adj(id, "saturation", c.value, c.done);
        }
        // Color: a swatch that opens the tint's hue and saturation.
        let tint = &m["tint"];
        let (th, ts) = (tint["hue"].as_f64().unwrap_or(0.0), tint["sat"].as_f64().unwrap_or(0.0));
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            ui.label(widgets::dim("Color"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (r, resp) = ui.allocate_exact_size(egui::vec2(28.0, 18.0), Sense::click());
                let resp = resp.on_hover_text("Tint the masked area with a colour");
                if ts > 0.0 {
                    ui.painter().rect_filled(r, CornerRadius::same(4), hsl(th, 30.0 + ts * 0.6, 55.0));
                } else {
                    ui.painter().rect_filled(r, CornerRadius::same(4), widgets::PANEL2);
                    ui.painter().with_clip_rect(r).line_segment([r.left_bottom(), r.right_top()], Stroke::new(2.5, theme::BAD));
                }
                ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, LINE2), egui::StrokeKind::Inside);
                if resp.clicked() {
                    self.mk.tint_open = !self.mk.tint_open;
                }
            });
        });
        if self.mk.tint_open {
            egui::Frame::new().fill(widgets::PANEL2).corner_radius(CornerRadius::same(R)).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(c) = panels::slider(ui, "gMaskTintHue", "Hue", th, 0.0, 359.0, 0.0, 1.0, 0, false, true) {
                    let v = c.value;
                    self.edit_mask(id, move |m| {
                        let sat = m["tint"]["sat"].as_f64().unwrap_or(25.0);
                        m["tint"] = json!({ "sat": sat, "hue": v });
                    }, c.done);
                }
                if let Some(c) = panels::slider(ui, "mask-tint-sat", "Saturation", ts, 0.0, 100.0, 0.0, 1.0, 0, false, true) {
                    let v = c.value;
                    self.edit_mask(id, move |m| {
                        let hue = m["tint"]["hue"].as_f64().unwrap_or(0.0);
                        m["tint"] = json!({ "hue": hue, "sat": v });
                    }, c.done);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::btn(ui, None, "No colour", widgets::Kind::Ghost, true).clicked() {
                        self.edit_mask(id, |m| m["tint"] = Value::Null, true);
                        self.mk.tint_open = false;
                    }
                });
            });
        }
    }

    fn point_sec(&mut self, ui: &mut Ui, m: &Value, id: &str) {
        let point = m["point"].as_object().cloned();
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            if icon_sm(ui, "dropper", "Sample a colour from the photo", self.mk.sampling).clicked() {
                self.mk.sampling = !self.mk.sampling;
                self.picking = false;
                self.dirty = true;
            }
            match &point {
                Some(p) => {
                    let g = |k: &str| p.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let (h, s, v) = (g("h"), g("s"), g("v"));
                    let l = (v * (1.0 - s / 2.0) * 100.0).clamp(8.0, 92.0).round();
                    let (r, _) = ui.allocate_exact_size(egui::vec2(28.0, 18.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(4), hsl(h, (s * 100.0).round(), l));
                    ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, LINE2), egui::StrokeKind::Inside);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::btn(ui, None, "Clear", widgets::Kind::Ghost, true).clicked() {
                            self.edit_mask(id, |m| m["point"] = Value::Null, true);
                        }
                    });
                }
                None => {
                    ui.label(widgets::faint("Pick a colour in the photo to change it"));
                }
            }
        });
        if let Some(p) = point {
            for (k, label, min, max, d) in POINT_SLIDERS {
                let v = p.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
                let sid = if k == "hue" { "mask-hue-shift".to_string() } else { format!("point-{k}") };
                if let Some(c) = panels::slider(ui, &sid, label, v, min, max, d, 1.0, 0, false, true) {
                    let val = c.value;
                    self.edit_mask(id, move |m| m["point"][k] = json!(val), c.done);
                }
            }
            let mut vis = self.mk.opts.visualize;
            if widgets::check(ui, &mut vis, "Visualize Range").changed() {
                self.mk.opts.visualize = vis;
                keep("mask-options.json", &self.mk.opts);
                self.dirty = true;
            }
        }
    }

    fn curve_sec(&mut self, ui: &mut Ui, m: &Value, id: &str) {
        let mut tab = self.mk.curve_tab.clone();
        if widgets::seg_small(ui, &mut tab, &CURVE_TABS.map(|(k, l)| (k.to_string(), l))) {
            self.mk.curve_tab = tab.clone();
        }
        let ch = CURVE_TABS.iter().position(|x| x.0 == tab).unwrap_or(0);
        let pts: Vec<[f64; 2]> = m["curve"][tab.as_str()]
            .as_array()
            .map(|a| a.iter().map(|p| [p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)]).collect())
            .filter(|v: &Vec<[f64; 2]>| v.len() >= 2)
            .unwrap_or_else(|| LINEAR_CURVE.to_vec());
        let Some(s) = self.open.as_ref().map(|o| o.s.clone()) else { return };
        if let Some((v, done)) = self.curve_edit(ui, ch, pts, &s, false, false, "mask-curve") {
            let v = flightroom_engine::params::clean_curve(&v);
            let key = tab.clone();
            self.edit_mask(id, move |m| {
                if !m["curve"].is_object() {
                    m["curve"] = json!({});
                    for (k, _) in CURVE_TABS {
                        m["curve"][k] = json!(LINEAR_CURVE.to_vec());
                    }
                }
                m["curve"][key.as_str()] = json!(v);
            }, done);
        }
        if let Some(c) = panels::slider(ui, "mask-refine", "Refine Saturation", m["refineSat"].as_f64().unwrap_or(100.0), 0.0, 100.0, 100.0, 1.0, 0, false, true) {
            self.edit_mask(id, move |m| m["refineSat"] = json!(c.value), c.done);
        }
    }

    /// The selected part's type.
    pub(super) fn sel_part_type(&self) -> Option<String> {
        let (_, pid) = self.mk.sel.as_ref()?;
        let m = self.sel_mask()?;
        m["parts"].as_array()?.iter().find(|p| p["id"].as_str() == Some(pid))?["type"].as_str().map(str::to_string)
    }

    /// Point Color sampled (3.x pickPoint): the colour's hue, saturation and brightness.
    pub(super) fn pick_point(&mut self, rgb: [f64; 3]) {
        let Some(id) = self.mk.sel.as_ref().map(|s| s.0.clone()) else { return };
        let mx = rgb[0].max(rgb[1]).max(rgb[2]);
        let mn = rgb[0].min(rgb[1]).min(rgb[2]);
        let d = mx - mn;
        let mut h = 0.0;
        if d > 1e-5 {
            h = if mx == rgb[0] {
                ((rgb[1] - rgb[2]) / d + 6.0) % 6.0
            } else if mx == rgb[1] {
                (rgb[2] - rgb[0]) / d + 2.0
            } else {
                (rgb[0] - rgb[1]) / d + 4.0
            };
        }
        let (h, s, v) = (h * 60.0, if mx > 0.0 { d / mx } else { 0.0 }, mx);
        self.edit_mask(&id, move |m| {
            let mut p = json!({ "hue": 0, "sat": 0, "lum": 0, "range": 50, "variance": 50 });
            if let Some(o) = m["point"].as_object() {
                for (k, x) in o {
                    p[k] = x.clone();
                }
            }
            p["h"] = json!(h);
            p["s"] = json!(s);
            p["v"] = json!(v);
            m["point"] = p;
        }, true);
    }
}
