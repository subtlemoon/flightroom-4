//! Retouch's menu bar, its filters (3.x filters.js) and the Layer Style and
//! filter dialogs (3.x rtmenus.jsx). Dialogs float over the photo, so every
//! change shows live; Cancel puts the layer back as it was.

use super::panels;
use super::retouch::ADJUSTMENTS;
use super::Develop;
use crate::theme::*;
use crate::widgets;
use egui::Ui;
use flightroom_engine::retouch as rx;
use serde_json::{json, Value};

pub enum Param {
    /// key, label, min, max, default, step, unit
    Num(&'static str, &'static str, f64, f64, f64, f64, &'static str),
    /// key, label, [value, label], default
    Choice(&'static str, &'static str, &'static [(&'static str, &'static str)], &'static str),
    Bool(&'static str, &'static str),
}
use Param::*;

/// [menu, type, label, settings]; a label ending in "…" opens a dialog first.
pub const FILTERS: &[(&str, &str, &str, &[Param])] = &[
    ("Blur", "blur", "Blur", &[]),
    ("Blur", "blurMore", "Blur More", &[]),
    ("Blur", "box", "Box Blur…", &[Num("radius", "Radius", 1.0, 2000.0, 5.0, 1.0, "px")]),
    ("Blur", "gaussian", "Gaussian Blur…", &[Num("radius", "Radius", 0.1, 1000.0, 4.0, 0.1, "px")]),
    ("Blur", "motion", "Motion Blur…", &[Num("angle", "Angle", -90.0, 90.0, 0.0, 1.0, "°"), Num("distance", "Distance", 1.0, 2000.0, 20.0, 1.0, "px")]),
    ("Blur", "radial", "Radial Blur…", &[Num("amount", "Amount", 1.0, 100.0, 10.0, 1.0, ""), Choice("method", "Blur Method", &[("spin", "Spin"), ("zoom", "Zoom")], "spin")]),
    ("Blur", "surface", "Surface Blur…", &[Num("radius", "Radius", 1.0, 100.0, 5.0, 1.0, "px"), Num("threshold", "Threshold", 2.0, 255.0, 15.0, 1.0, "levels")]),
    (
        "Blur Gallery",
        "tiltshift",
        "Tilt-Shift…",
        &[
            Num("blur", "Blur", 0.0, 500.0, 15.0, 1.0, "px"),
            Num("pos", "Position", 0.0, 100.0, 50.0, 1.0, "%"),
            Num("focus", "Focus Width", 0.0, 100.0, 15.0, 1.0, "%"),
            Num("trans", "Transition", 1.0, 100.0, 20.0, 1.0, "%"),
            Num("angle", "Angle", -90.0, 90.0, 0.0, 1.0, "°"),
        ],
    ),
    (
        "Blur Gallery",
        "iris",
        "Iris Blur…",
        &[
            Num("blur", "Blur", 0.0, 500.0, 15.0, 1.0, "px"),
            Num("x", "Centre X", 0.0, 100.0, 50.0, 1.0, "%"),
            Num("y", "Centre Y", 0.0, 100.0, 50.0, 1.0, "%"),
            Num("size", "Size", 1.0, 100.0, 25.0, 1.0, "%"),
            Num("trans", "Transition", 1.0, 100.0, 25.0, 1.0, "%"),
        ],
    ),
    ("Blur Gallery", "field", "Field Blur…", &[Num("blur", "Blur", 0.0, 500.0, 15.0, 1.0, "px")]),
    ("Distort", "pinch", "Pinch…", &[Num("amount", "Amount", -100.0, 100.0, 50.0, 1.0, "%")]),
    ("Distort", "ripple", "Ripple…", &[Num("amount", "Amount", -999.0, 999.0, 100.0, 1.0, "%"), Choice("size", "Size", &[("1", "Small"), ("2", "Medium"), ("3", "Large")], "2")]),
    ("Distort", "spherize", "Spherize…", &[Num("amount", "Amount", -100.0, 100.0, 100.0, 1.0, "%")]),
    ("Distort", "twirl", "Twirl…", &[Num("angle", "Angle", -999.0, 999.0, 50.0, 1.0, "°")]),
    ("Distort", "wave", "Wave…", &[Num("length", "Wavelength", 1.0, 999.0, 120.0, 1.0, "px"), Num("amp", "Amplitude", 1.0, 999.0, 10.0, 1.0, "px"), Num("angle", "Angle", -90.0, 90.0, 0.0, 1.0, "°")]),
    (
        "Noise",
        "noise",
        "Add Noise…",
        &[Num("amount", "Amount", 0.1, 400.0, 12.5, 0.1, "%"), Choice("dist", "Distribution", &[("uniform", "Uniform"), ("gaussian", "Gaussian")], "gaussian"), Bool("mono", "Monochromatic")],
    ),
    ("Noise", "despeckle", "Despeckle", &[]),
    ("Noise", "dust", "Dust & Scratches…", &[Num("radius", "Radius", 1.0, 50.0, 1.0, 1.0, "px"), Num("threshold", "Threshold", 0.0, 255.0, 0.0, 1.0, "levels")]),
    ("Noise", "median", "Median…", &[Num("radius", "Radius", 1.0, 50.0, 1.0, 1.0, "px")]),
    ("Noise", "reduce", "Reduce Noise…", &[Num("strength", "Strength", 0.0, 10.0, 6.0, 1.0, ""), Num("detail", "Preserve Details", 0.0, 100.0, 60.0, 1.0, "%")]),
    ("Pixelate", "halftone", "Color Halftone…", &[Num("radius", "Max. Radius", 4.0, 127.0, 8.0, 1.0, "px")]),
    ("Pixelate", "crystallize", "Crystallize…", &[Num("cell", "Cell Size", 3.0, 300.0, 10.0, 1.0, "px")]),
    ("Pixelate", "mosaic", "Mosaic…", &[Num("cell", "Cell Size", 2.0, 200.0, 8.0, 1.0, "px")]),
    ("Render", "clouds", "Clouds", &[Num("scale", "Scale", 10.0, 2000.0, 300.0, 1.0, "px")]),
    ("Render", "flare", "Lens Flare…", &[Num("bright", "Brightness", 10.0, 300.0, 100.0, 1.0, "%"), Num("x", "Centre X", 0.0, 100.0, 30.0, 1.0, "%"), Num("y", "Centre Y", 0.0, 100.0, 30.0, 1.0, "%")]),
    ("Sharpen", "sharpen", "Sharpen", &[]),
    ("Sharpen", "sharpenMore", "Sharpen More", &[]),
    ("Sharpen", "smart", "Smart Sharpen…", &[Num("amount", "Amount", 1.0, 500.0, 200.0, 1.0, "%"), Num("radius", "Radius", 0.1, 64.0, 1.0, 0.1, "px"), Num("noise", "Reduce Noise", 0.0, 100.0, 10.0, 1.0, "%")]),
    ("Sharpen", "unsharp", "Unsharp Mask…", &[Num("amount", "Amount", 1.0, 500.0, 100.0, 1.0, "%"), Num("radius", "Radius", 0.1, 1000.0, 1.0, 0.1, "px"), Num("threshold", "Threshold", 0.0, 255.0, 0.0, 1.0, "levels")]),
    ("Stylize", "diffuse", "Diffuse", &[]),
    ("Stylize", "emboss", "Emboss…", &[Num("angle", "Angle", -180.0, 180.0, 135.0, 1.0, "°"), Num("height", "Height", 1.0, 100.0, 3.0, 1.0, "px"), Num("amount", "Amount", 1.0, 500.0, 100.0, 1.0, "%")]),
    ("Stylize", "edges", "Find Edges", &[]),
    ("Stylize", "oil", "Oil Paint…", &[Num("radius", "Stylization", 1.0, 10.0, 4.0, 0.1, "")]),
    ("Stylize", "solarize", "Solarize", &[]),
    ("Other", "highpass", "High Pass…", &[Num("radius", "Radius", 0.1, 1000.0, 10.0, 0.1, "px")]),
    ("Other", "maximum", "Maximum…", &[Num("radius", "Radius", 1.0, 500.0, 1.0, 1.0, "px")]),
    ("Other", "minimum", "Minimum…", &[Num("radius", "Radius", 1.0, 500.0, 1.0, 1.0, "px")]),
];

fn filter_def(t: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static [Param])> {
    FILTERS.iter().find(|f| f.1 == t)
}

pub fn filter_name(t: &str) -> String {
    filter_def(t).map_or(t.to_string(), |f| f.2.trim_end_matches('…').to_string())
}

fn new_filter(t: &str) -> Value {
    let mut f = json!({ "type": t, "on": true });
    for p in filter_def(t).map_or(&[][..], |d| d.3) {
        match p {
            Num(k, _, _, _, d, _, _) => f[*k] = json!(d),
            Choice(k, _, _, d) => f[*k] = json!(d),
            Bool(k, _) => f[*k] = json!(false),
        }
    }
    f
}

pub const STYLE_TABS: &[(&str, &str)] = &[
    ("blend", "Blending Options"),
    ("bevel", "Bevel & Emboss"),
    ("stroke", "Stroke"),
    ("innerShadow", "Inner Shadow"),
    ("innerGlow", "Inner Glow"),
    ("satin", "Satin"),
    ("overlay", "Color Overlay"),
    ("gradient", "Gradient Overlay"),
    ("glow", "Outer Glow"),
    ("shadow", "Drop Shadow"),
];

fn style_default(fx: &str) -> Value {
    match fx {
        "shadow" => json!({ "on": true, "color": [0, 0, 0], "opacity": 75, "angle": 120, "distance": 0.004, "size": 0.004, "spread": 0, "blend": "multiply" }),
        "innerShadow" => json!({ "on": true, "color": [0, 0, 0], "opacity": 75, "angle": 120, "distance": 0.003, "size": 0.004, "choke": 0 }),
        "innerGlow" => json!({ "on": true, "color": [1, 1, 0.75], "opacity": 75, "size": 0.005, "choke": 0 }),
        "gradient" => json!({ "on": true, "c0": [0, 0, 0], "c1": [1, 1, 1], "opacity": 100, "angle": 90, "style": "linear", "reverse": false }),
        "glow" => json!({ "on": true, "color": [1, 1, 0.75], "opacity": 75, "size": 0.006, "spread": 0, "blend": "screen" }),
        "stroke" => json!({ "on": true, "color": [1, 0, 0], "opacity": 100, "size": 0.002 }),
        "overlay" => json!({ "on": true, "color": [1, 0, 0], "opacity": 100 }),
        "bevel" => json!({ "on": true, "style": "inner", "depth": 100, "down": false, "size": 0.005, "soften": 0, "angle": 120, "altitude": 30, "hiColor": [1, 1, 1], "hiOpacity": 75, "hiBlend": "screen", "loColor": [0, 0, 0], "loOpacity": 75, "loBlend": "multiply" }),
        "satin" => json!({ "on": true, "color": [0, 0, 0], "opacity": 50, "angle": 19, "distance": 0.005, "size": 0.007, "invert": true, "blend": "multiply" }),
        _ => json!({}),
    }
}

pub enum Dialog {
    /// Layer Style: the layer, the tab, and the layer's look before (for Cancel).
    Style { id: String, tab: &'static str, orig: Value },
    /// A filter's settings: the layer, the filter, and the filter before (None: it's new).
    Filter { layer: String, fid: String, orig: Option<Value> },
}

fn color_row(ui: &mut Ui, label: &str, c: &Value) -> Option<Value> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.label(widgets::dim(label));
        let mut v = [0, 1, 2].map(|i| c[i].as_f64().unwrap_or(0.0) as f32);
        if egui::color_picker::color_edit_button_rgb(ui, &mut v).changed() {
            out = Some(json!(v.map(|x| x as f64)));
        }
    });
    out
}

fn blend_combo(ui: &mut Ui, id: &str, label: &str, cur: &str) -> Option<String> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.label(widgets::dim(label));
        crate::widgets::Dd::from_id_salt(id).selected_text(rx::BLEND_MODES.iter().find(|b| b.0 == cur).map_or("Normal", |b| b.1)).show_ui(ui, |ui| {
            for (k, n) in rx::BLEND_MODES.iter() {
                if ui.selectable_label(cur == *k, *n).clicked() {
                    out = Some(k.to_string());
                }
            }
        });
    });
    out
}

/// A filter's settings as sliders, menus and boxes; returns a change (key, value, done).
pub fn filter_params(ui: &mut Ui, f: &Value) -> Option<(&'static str, Value, bool)> {
    let mut out = None;
    let t = f["type"].as_str().unwrap_or("");
    for p in filter_def(t).map_or(&[][..], |d| d.3) {
        match p {
            Num(k, label, mn, mx, def, step, unit) => {
                let v = rx::num(f, k, *def);
                let log = *mn > 0.0 && mx / mn.max(0.1) > 200.0;
                let dec = if *step < 1.0 { 1 } else { 0 };
                let label = if unit.is_empty() { label.to_string() } else { format!("{label} ({unit})") };
                if let Some(c) = panels::slider(ui, k, &label, v, *mn, *mx, *def, *step, dec, log, true) {
                    out = Some((*k, json!((c.value / step).round() * step), c.done));
                }
            }
            Choice(k, label, opts, def) => {
                let cur = f[*k].as_str().unwrap_or(def);
                ui.horizontal(|ui| {
                    ui.label(widgets::dim(*label));
                    for (v, n) in opts.iter() {
                        if ui.selectable_label(cur == *v, *n).clicked() {
                            out = Some((*k, json!(v), true));
                        }
                    }
                });
            }
            Bool(k, label) => {
                let mut v = rx::truthy(f, k);
                if crate::widgets::check(ui, &mut v, *label).changed() {
                    out = Some((*k, json!(v), true));
                }
            }
        }
    }
    out
}

impl Develop {
    fn change_filter(&mut self, layer: &str, fid: &str, key: &'static str, v: Value, done: bool) {
        let fid = fid.to_string();
        self.change_layer_pub(
            layer,
            move |l| {
                if let Some(f) = l["filters"].as_array_mut().and_then(|a| a.iter_mut().find(|f| f["id"].as_str() == Some(&fid))) {
                    f[key] = v;
                }
            },
            done,
        );
    }

    fn remove_filter(&mut self, layer: &str, fid: &str) {
        let fid = fid.to_string();
        self.change_layer_pub(layer, move |l| l["filters"].as_array_mut().map_or((), |a| a.retain(|f| f["id"].as_str() != Some(&fid))), true);
    }

    /// Adds a filter to the active layer (a copy of the photo when there's none), clipped to the selection.
    pub(super) fn apply_filter(&mut self, t: &str) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let cur = self.cur_layer_pub().filter(|l| rx::kind_of(l) != "group").cloned();
        let id = match cur {
            Some(l) => l["id"].as_str().unwrap_or("").to_string(),
            None => self.photo_copy_pub(),
        };
        let mut f = new_filter(t);
        let fid = self.mk.new_id();
        f["id"] = json!(fid);
        f["seed"] = json!(rand_seed());
        let l = ow.max(oh);
        let b = self.rt.selection.as_ref().and_then(|s| rx::selection_bounds(s, ow, oh));
        if let Some(sel) = &self.rt.selection {
            f["clip"] = sel.clone();
        }
        f["center"] = json!(b.map_or([0.5, 0.5], |b| [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]));
        f["rad"] = json!(b.map_or(0.5, |b| ((b[2] - b[0]) * ow).max((b[3] - b[1]) * oh) / 2.0 / l));
        if t == "clouds" {
            f["fg"] = json!(self.rt.fg);
            f["bg"] = json!(self.rt.bg);
        }
        self.change_layer_pub(
            &id,
            move |l| {
                if !l["filters"].is_array() {
                    l["filters"] = json!([]);
                }
                l["filters"].as_array_mut().unwrap().push(f);
            },
            true,
        );
        if filter_def(t).is_some_and(|d| d.2.ends_with('…')) {
            self.rt.dialog = Some(Dialog::Filter { layer: id, fid, orig: None });
        }
    }

    /// The active layer's live filters, in the Properties panel.
    pub(super) fn filters_props(&mut self, ui: &mut Ui, l: &Value) {
        let Some(fs) = l["filters"].as_array().filter(|a| !a.is_empty()).cloned() else { return };
        let id = l["id"].as_str().unwrap_or("").to_string();
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Smart Filters").size(12.0).color(MUTED));
        for f in fs {
            let fid = f["id"].as_str().unwrap_or("").to_string();
            let on = f["on"].as_bool() != Some(false);
            ui.horizontal(|ui| {
                if widgets::icon_toggle(ui, if on { "eye" } else { "eyeOff" }, if on { "Hide filter" } else { "Show filter" }, false).clicked() {
                    self.change_filter(&id, &fid, "on", json!(!on), true);
                }
                let mut name = filter_name(f["type"].as_str().unwrap_or(""));
                if f["clip"].is_object() {
                    name.push_str(" (selection)");
                }
                ui.label(egui::RichText::new(name).color(if on { TEXT } else { MUTED }));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_button(ui, "x", "Delete filter").clicked() {
                        self.remove_filter(&id, &fid);
                    }
                });
            });
            ui.push_id(&fid, |ui| {
                if let Some((k, v, done)) = filter_params(ui, &f) {
                    self.change_filter(&id, &fid, k, v, done);
                }
            });
        }
    }

    pub(super) fn open_style(&mut self, tab: &'static str) {
        let Some(l) = self.cur_layer_pub().filter(|l| rx::kind_of(l) != "group").cloned() else {
            self.rt.toast = Some("Pick a layer for its style".into());
            return;
        };
        let orig = json!({ "style": l["style"], "blend": l["blend"], "opacity": l["opacity"], "fill": l["fill"] });
        let id = l["id"].as_str().unwrap_or("").to_string();
        self.rt.dialog = Some(Dialog::Style { id: id.clone(), tab, orig });
        if tab != "blend" && !l["style"][tab]["on"].as_bool().unwrap_or(false) {
            self.set_fx(&id, tab, "on", json!(true), true);
        }
    }

    fn set_fx(&mut self, id: &str, fx: &'static str, key: &str, v: Value, done: bool) {
        let key = key.to_string();
        self.change_layer_pub(
            id,
            move |l| {
                if !l["style"].is_object() {
                    l["style"] = json!({});
                }
                if !l["style"][fx].is_object() {
                    let mut d = style_default(fx);
                    d["on"] = json!(false);
                    l["style"][fx] = d;
                }
                l["style"][fx][&key] = v;
            },
            done,
        );
    }

    /// The open dialog, floating over the photo.
    pub(super) fn rt_dialogs(&mut self, ctx: &egui::Context) {
        let Some(d) = self.rt.dialog.take() else { return };
        let mut keep = true;
        let mut cancel = false;
        let title = match &d {
            Dialog::Style { .. } => "Layer Style".to_string(),
            Dialog::Filter { layer, fid, .. } => self
                .layers_pub()
                .iter()
                .find(|l| l["id"].as_str() == Some(layer))
                .and_then(|l| l["filters"].as_array()?.iter().find(|f| f["id"].as_str() == Some(fid)))
                .map_or("Filter".into(), |f| filter_name(f["type"].as_str().unwrap_or(""))),
        };
        let mut d = d;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center() - egui::vec2(300.0, 260.0))
            .default_width(if matches!(d, Dialog::Style { .. }) { 520.0 } else { 300.0 })
            .show(ctx, |ui| {
                match &mut d {
                    Dialog::Filter { layer, fid, .. } => {
                        let f = self
                            .layers_pub()
                            .iter()
                            .find(|l| l["id"].as_str() == Some(layer))
                            .and_then(|l| l["filters"].as_array()?.iter().find(|f| f["id"].as_str() == Some(fid)).cloned());
                        let Some(f) = f else {
                            keep = false;
                            return;
                        };
                        if let Some((k, v, done)) = filter_params(ui, &f) {
                            let (layer, fid) = (layer.clone(), fid.clone());
                            self.change_filter(&layer, &fid, k, v, done);
                        }
                        ui.label(widgets::faint("The filter stays live: change it any time in Properties."));
                    }
                    Dialog::Style { id, tab, .. } => {
                        let id = id.clone();
                        self.style_body(ui, &id, tab);
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if widgets::primary(ui, "OK").clicked() {
                        keep = false;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
        if cancel {
            keep = false;
            match &d {
                Dialog::Filter { layer, fid, orig } => match orig {
                    Some(o) => {
                        let (fid2, o) = (fid.clone(), o.clone());
                        self.change_layer_pub(layer, move |l| {
                            if let Some(f) = l["filters"].as_array_mut().and_then(|a| a.iter_mut().find(|f| f["id"].as_str() == Some(&fid2))) {
                                *f = o;
                            }
                        }, true);
                    }
                    None => self.remove_filter(&layer.clone(), &fid.clone()),
                },
                Dialog::Style { id, orig, .. } => {
                    let o = orig.clone();
                    self.change_layer_pub(id, move |l| {
                        for k in ["style", "blend", "opacity", "fill"] {
                            if o[k].is_null() {
                                l.as_object_mut().map(|m| m.remove(k));
                            } else {
                                l[k] = o[k].clone();
                            }
                        }
                    }, true);
                }
            }
        }
        if keep {
            self.rt.dialog = Some(d);
        }
    }

    fn style_body(&mut self, ui: &mut Ui, id: &str, tab: &mut &'static str) {
        let Some(l) = self.layers_pub().iter().find(|l| l["id"].as_str() == Some(id)).cloned() else { return };
        let lg = self.rt.ow.max(self.rt.oh);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(170.0);
                for (k, label) in STYLE_TABS {
                    ui.horizontal(|ui| {
                        if *k != "blend" {
                            let mut on = l["style"][*k]["on"].as_bool().unwrap_or(false);
                            if crate::widgets::check(ui, &mut on, "").changed() {
                                self.set_fx(id, k, "on", json!(on), true);
                            }
                        }
                        if ui.selectable_label(*tab == *k, *label).clicked() {
                            *tab = k;
                        }
                    });
                }
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.set_width(300.0);
                let t: &'static str = tab;
                if t == "blend" {
                    if let Some(b) = blend_combo(ui, "st-blend", "Blend Mode", l["blend"].as_str().unwrap_or("normal")) {
                        self.change_layer_pub(id, move |l| l["blend"] = json!(b), true);
                    }
                    for (k, label) in [("opacity", "Opacity"), ("fill", "Fill Opacity")] {
                        if let Some(c) = panels::slider(ui, k, label, rx::num(&l, k, 100.0), 0.0, 100.0, 100.0, 1.0, 0, false, true) {
                            self.change_layer_pub(id, move |l| l[k] = json!(c.value.round()), c.done);
                        }
                    }
                    ui.label(widgets::faint("Fill Opacity fades the layer's own pixels but not its effects."));
                    return;
                }
                let def = style_default(t);
                let mut fx = def.clone();
                if let Some(o) = l["style"][t].as_object() {
                    for (k, v) in o {
                        fx[k] = v.clone();
                    }
                }
                let mut set = |me: &mut Self, k: &str, v: Value, done: bool| me.set_fx(id, t, k, v, done);
                let num = |me: &mut Self, ui: &mut Ui, set: &mut dyn FnMut(&mut Self, &str, Value, bool), k: &'static str, label: &str, mn: f64, mx: f64| {
                    if let Some(c) = panels::slider(ui, k, label, rx::num(&fx, k, 0.0), mn, mx, rx::num(&def, k, 0.0), 1.0, 0, false, true) {
                        set(me, k, json!(c.value.round()), c.done);
                    }
                };
                let px = |me: &mut Self, ui: &mut Ui, set: &mut dyn FnMut(&mut Self, &str, Value, bool), k: &'static str, label: &str, mx: f64| {
                    let v = (rx::n0(&fx, k) * lg).round();
                    if let Some(c) = panels::slider(ui, k, &format!("{label} (px)"), v, 0.0, mx, (rx::n0(&def, k) * lg).round(), 1.0, 0, false, true) {
                        set(me, k, json!(c.value.round() / lg), c.done);
                    }
                };
                if matches!(t, "shadow" | "glow" | "satin") {
                    if let Some(b) = blend_combo(ui, "st-fxblend", "Blend Mode", fx["blend"].as_str().unwrap_or("normal")) {
                        set(self, "blend", json!(b), true);
                    }
                }
                if t == "bevel" {
                    ui.horizontal(|ui| {
                        ui.label(widgets::dim("Style"));
                        for (v, n) in [("inner", "Inner Bevel"), ("outer", "Outer Bevel"), ("emboss", "Emboss"), ("pillow", "Pillow Emboss")] {
                            if ui.selectable_label(fx["style"].as_str() == Some(v), n).clicked() {
                                set(self, "style", json!(v), true);
                            }
                        }
                    });
                    num(self, ui, &mut set, "depth", "Depth (%)", 1.0, 1000.0);
                    let mut down = rx::truthy(&fx, "down");
                    if widgets::segmented(ui, &mut down, &[(false, "Up"), (true, "Down")]) {
                        set(self, "down", json!(down), true);
                    }
                    px(self, ui, &mut set, "size", "Size", 250.0);
                    px(self, ui, &mut set, "soften", "Soften", 16.0);
                    num(self, ui, &mut set, "angle", "Angle", -180.0, 180.0);
                    num(self, ui, &mut set, "altitude", "Altitude", 0.0, 90.0);
                    for (c, o, b, label) in [("hiColor", "hiOpacity", "hiBlend", "Highlight"), ("loColor", "loOpacity", "loBlend", "Shadow")] {
                        if let Some(v) = color_row(ui, label, &fx[c]) {
                            set(self, c, v, true);
                        }
                        if let Some(v) = blend_combo(ui, b, "Mode", fx[b].as_str().unwrap_or("normal")) {
                            set(self, b, json!(v), true);
                        }
                        num(self, ui, &mut set, o, &format!("{label} Opacity"), 0.0, 100.0);
                    }
                    return;
                }
                if t == "gradient" {
                    for (k, label) in [("c0", "From"), ("c1", "To")] {
                        if let Some(v) = color_row(ui, label, &fx[k]) {
                            set(self, k, v, true);
                        }
                    }
                    let mut st = fx["style"].as_str().unwrap_or("linear").to_string();
                    if widgets::segmented(ui, &mut st, &[("linear".to_string(), "Linear"), ("radial".to_string(), "Radial")]) {
                        set(self, "style", json!(st), true);
                    }
                    let mut r = rx::truthy(&fx, "reverse");
                    if crate::widgets::check(ui, &mut r, "Reverse").changed() {
                        set(self, "reverse", json!(r), true);
                    }
                } else if let Some(v) = color_row(ui, "Colour", &fx["color"]) {
                    set(self, "color", v, true);
                }
                num(self, ui, &mut set, "opacity", "Opacity", 0.0, 100.0);
                if matches!(t, "shadow" | "innerShadow" | "gradient" | "satin") {
                    num(self, ui, &mut set, "angle", "Angle", -180.0, 180.0);
                }
                if matches!(t, "shadow" | "innerShadow" | "satin") {
                    px(self, ui, &mut set, "distance", "Distance", 500.0);
                }
                if t == "satin" {
                    let mut v = fx["invert"].as_bool() != Some(false);
                    if crate::widgets::check(ui, &mut v, "Invert").changed() {
                        set(self, "invert", json!(v), true);
                    }
                }
                if matches!(t, "shadow" | "glow") {
                    num(self, ui, &mut set, "spread", "Spread", 0.0, 100.0);
                }
                if matches!(t, "innerShadow" | "innerGlow") {
                    num(self, ui, &mut set, "choke", "Choke", 0.0, 100.0);
                }
                if matches!(t, "shadow" | "glow" | "innerShadow" | "innerGlow" | "stroke" | "satin") {
                    px(self, ui, &mut set, "size", "Size", 250.0);
                }
            });
        });
    }

    /// Retouch's menu bar: Edit, Image, Layer, Select, Filter (3.x's menus, with their keys).
    pub(super) fn rt_menus(&mut self, ui: &mut Ui) {
        let has_layer = self.cur_layer_pub().is_some();
        let has_sel = self.rt.selection.is_some();
        let cur_id = self.rt.active.clone().unwrap_or_default();
        let is_doc = self.open.as_ref().is_some_and(|o| o.document);
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                use super::psdsave::FileCmd;
                if ui.button("New document…").clicked() {
                    self.docs.cmd = Some(FileCmd::New);
                }
                if ui.button("Open a picture or Photoshop file…").clicked() {
                    self.docs.cmd = Some(FileCmd::Open);
                }
                if ui.add_enabled(self.open.is_some(), egui::Button::new("Place Embedded…")).on_hover_text(crate::native::t("Adds pictures, RAW photos or Photoshop files as layers. You can also drag photos from the filmstrip, or files from Explorer, onto the picture.")).clicked() {
                    self.place_files(ui.ctx());
                }
                if ui.add_enabled(!is_doc && self.open.is_some(), egui::Button::new("Make a Retouch document of this photo")).on_hover_text("Retouch saves its work into a copy, as a Photoshop file. The original is never changed.").clicked() {
                    self.docs.cmd = Some(FileCmd::Copy);
                }
                ui.separator();
                if ui.add_enabled(self.open.is_some(), egui::Button::new(crate::native::t("Export JPEG…    Shift+Ctrl+E"))).clicked() {
                    self.open_export();
                }
                if ui.button("Your Retouch documents").clicked() {
                    self.docs.cmd = Some(FileCmd::Documents);
                }
            });
            ui.menu_button("Edit", |ui| {
                if ui.button(crate::native::t("Undo    Ctrl+Z")).clicked() {
                    self.step_undo(true);
                }
                if ui.button(crate::native::t("Redo    Shift+Ctrl+Z")).clicked() {
                    self.step_undo(false);
                }
                ui.separator();
                if ui.button(crate::native::t("Cut    Ctrl+X")).clicked() {
                    self.rt_copy(ui.ctx(), true);
                }
                if ui.button(crate::native::t("Copy    Ctrl+C")).clicked() {
                    self.rt_copy(ui.ctx(), false);
                }
                if ui.add_enabled(self.rt.clip.is_some(), egui::Button::new(crate::native::t("Paste    Ctrl+V"))).clicked() {
                    self.rt_paste();
                }
                ui.separator();
                if ui.button(crate::native::t("Fill with Foreground    Alt+Backspace")).clicked() {
                    self.fill_pub(true);
                }
                if ui.button(crate::native::t("Fill with Background    Ctrl+Backspace")).clicked() {
                    self.fill_pub(false);
                }
                ui.separator();
                if ui.add_enabled(has_layer || has_sel, egui::Button::new(crate::native::t("Free Transform    Ctrl+T"))).clicked() {
                    self.start_transform();
                }
                ui.menu_button("Transform", |ui| {
                    for (label, deg, sx, sy) in [("Rotate 180°", 180.0, 1.0, 1.0), ("Rotate 90° Clockwise", 90.0, 1.0, 1.0), ("Rotate 90° Counter Clockwise", -90.0, 1.0, 1.0), ("Flip Horizontal", 0.0, -1.0, 1.0), ("Flip Vertical", 0.0, 1.0, -1.0)] {
                        if ui.button(label).clicked() {
                            self.quick_transform(deg, sx, sy);
                        }
                    }
                });
            });
            ui.menu_button("Image", |ui| {
                ui.menu_button("Adjustments", |ui| {
                    for (t, label, _, _) in ADJUSTMENTS.iter() {
                        if ui.button(format!("{label}…")).clicked() {
                            self.add_adjustment_pub(t);
                        }
                    }
                });
            });
            ui.menu_button("Layer", |ui| {
                if ui.button(crate::native::t("New Layer    Shift+Ctrl+N")).clicked() {
                    self.add_pixel_layer();
                }
                if ui.button(crate::native::t("Layer Via Copy    Ctrl+J")).clicked() {
                    self.rt_key(egui::Key::J, egui::Modifiers::COMMAND);
                }
                ui.menu_button("New Adjustment Layer", |ui| {
                    for (t, label, _, _) in ADJUSTMENTS.iter() {
                        if ui.button(format!("{label}…")).clicked() {
                            self.add_adjustment_pub(t);
                        }
                    }
                });
                ui.separator();
                ui.add_enabled_ui(has_layer, |ui| {
                    ui.menu_button("Layer Style", |ui| {
                        for (k, label) in STYLE_TABS {
                            if ui.button(format!("{label}…")).clicked() {
                                self.open_style(k);
                            }
                        }
                        ui.separator();
                        if ui.button("Clear Layer Style").clicked() {
                            self.change_layer_pub(&cur_id, |l| {
                                l.as_object_mut().map(|o| o.remove("style"));
                            }, true);
                        }
                    });
                    if ui.button("Clear Smart Filters").clicked() {
                        self.change_layer_pub(&cur_id, |l| l["filters"] = json!([]), true);
                    }
                });
                ui.separator();
                ui.add_enabled_ui(has_layer, |ui| {
                    if ui.button(crate::native::t("Group Layers    Ctrl+G")).clicked() {
                        self.rt_key(egui::Key::G, egui::Modifiers::COMMAND);
                    }
                    if ui.button(crate::native::t("Bring Forward    Ctrl+]")).clicked() {
                        self.rt_key(egui::Key::CloseBracket, egui::Modifiers::COMMAND);
                    }
                    if ui.button(crate::native::t("Send Backward    Ctrl+[")).clicked() {
                        self.rt_key(egui::Key::OpenBracket, egui::Modifiers::COMMAND);
                    }
                });
            });
            ui.menu_button("Select", |ui| {
                if ui.button(crate::native::t("All    Ctrl+A")).clicked() {
                    self.rt_key(egui::Key::A, egui::Modifiers::COMMAND);
                }
                if ui.add_enabled(has_sel, egui::Button::new(crate::native::t("Deselect    Ctrl+D"))).clicked() {
                    self.rt_key(egui::Key::D, egui::Modifiers::COMMAND);
                }
                if ui.button(crate::native::t("Reselect    Shift+Ctrl+D")).clicked() {
                    self.rt_key(egui::Key::D, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
                }
                if ui.add_enabled(has_sel, egui::Button::new(crate::native::t("Inverse    Shift+Ctrl+I"))).clicked() {
                    self.rt_key(egui::Key::I, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
                }
                ui.separator();
                ui.menu_button("Color Range", |ui| {
                    for (k, label) in super::rtselect::COLOR_RANGES {
                        if ui.button(*label).clicked() {
                            self.select_range(k);
                        }
                    }
                });
                ui.add_enabled_ui(has_sel, |ui| {
                    ui.menu_button("Modify", |ui| {
                        ui.horizontal(|ui| {
                            ui.label(widgets::dim("Amount"));
                            ui.add(egui::DragValue::new(&mut self.rt.modify_px).range(1.0..=500.0).suffix(" px"));
                        });
                        for (k, label) in [("border", "Border"), ("smooth", "Smooth"), ("expand", "Expand"), ("contract", "Contract"), ("feather", "Feather")] {
                            if ui.button(label).clicked() {
                                self.modify_selection(k);
                            }
                        }
                    });
                    if ui.button("Grow").on_hover_text("Adds touching pixels of the same colours (Magic Wand's tolerance)").clicked() {
                        self.grow_selection(true);
                    }
                    if ui.button("Similar").on_hover_text("Adds pixels of the same colours anywhere").clicked() {
                        self.grow_selection(false);
                    }
                });
                ui.separator();
                if ui.add_enabled(has_sel, egui::Button::new("Transform Selection")).clicked() {
                    let a = self.rt.active.take();
                    self.start_transform();
                    self.rt.active = a;
                }
            });
            ui.menu_button("Filter", |ui| {
                for menu in ["Blur", "Blur Gallery", "Distort", "Noise", "Pixelate", "Render", "Sharpen", "Stylize", "Other"] {
                    ui.menu_button(menu, |ui| {
                        for (m, t, label, _) in FILTERS {
                            if *m == menu && ui.button(*label).clicked() {
                                self.apply_filter(t);
                            }
                        }
                    });
                }
            });
        });
    }
}

#[cfg(test)]
impl Develop {
    /// For the screenshots: a drop shadow and a filter on the active layer, with its dialog open.
    pub fn test_fx(&mut self) {
        self.open_style("shadow");
        let id = self.rt.active.clone().unwrap_or_default();
        self.set_fx(&id, "shadow", "distance", json!(0.01), true);
        self.set_fx(&id, "stroke", "on", json!(true), true);
        self.rt.dialog = None;
        self.apply_filter("motion");
    }

    pub fn test_style_dialog(&mut self) {
        self.open_style("shadow");
    }
}

fn rand_seed() -> f64 {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    (n % 100_000) as f64 / 1000.0
}
