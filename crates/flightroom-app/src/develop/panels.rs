//! The right panel's sections, in Lightroom's order (3.x src/develop/params.js
//! SECTIONS), and the slider they're made of.

use crate::theme::*;
use egui::{Align2, CornerRadius, FontId, Sense, Stroke, Ui};
use flightroom_engine::params::{sliders, Slider};

pub struct Sl {
    pub key: &'static str,
    pub label: &'static str,
    pub step: f64,
    pub decimals: usize,
}

const fn sl(key: &'static str, label: &'static str) -> Sl {
    Sl { key, label, step: 1.0, decimals: 0 }
}
const fn sd(key: &'static str, label: &'static str, step: f64, decimals: usize) -> Sl {
    Sl { key, label, step, decimals }
}

pub struct Group {
    pub title: &'static str,
    /// Only shown with this tone mapper.
    pub tm: Option<&'static str>,
    pub sliders: &'static [Sl],
}

const fn g(title: &'static str, sliders: &'static [Sl]) -> Group {
    Group { title, tm: None, sliders }
}

pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
    pub groups: &'static [Group],
}

pub const SECTIONS: &[Section] = &[
    Section {
        id: "basic",
        title: "Basic",
        groups: &[
            g("Tone", &[sd("exposure", "Exposure", 0.05, 2), sl("contrast", "Contrast"), sl("highlights", "Highlights"), sl("shadows", "Shadows"), sl("whites", "Whites"), sl("blacks", "Blacks")]),
            Group { title: "Tone mapping", tm: Some("sigmoid"), sliders: &[sd("sigmoidContrast", "Contrast", 0.05, 2), sd("sigmoidSkew", "Skew", 0.02, 2), sl("sigmoidHue", "Preserve Hue")] },
            Group { title: "Tone mapping", tm: Some("agx"), sliders: &[sd("agxContrast", "Contrast", 0.05, 2), sd("agxSat", "Saturation", 0.05, 2), sl("agxDesat", "Highlight Roll-off")] },
            Group { title: "Tone mapping", tm: Some("filmic"), sliders: &[sd("filmicWhiteEv", "White EV", 0.1, 1), sd("filmicBlackEv", "Black EV", 0.1, 1), sd("filmicContrast", "Contrast", 0.05, 2), sl("filmicHue", "Preserve Hue")] },
            g("Presence", &[sl("texture", "Texture"), sl("clarity", "Clarity"), sl("dehaze", "Dehaze"), sl("vibrance", "Vibrance"), sl("saturation", "Saturation")]),
        ],
    },
    Section {
        id: "curve",
        title: "Tone curve",
        groups: &[
            g("Regions", &[sl("pHighlights", "Highlights"), sl("pLights", "Lights"), sl("pDarks", "Darks"), sl("pShadows", "Shadows")]),
            g("Splits", &[sl("pSplitS", "Shadows"), sl("pSplitM", "Midtones"), sl("pSplitH", "Highlights")]),
            g("Refine", &[sl("refineSat", "Saturation")]),
        ],
    },
    Section { id: "color", title: "Color mixer", groups: &[] },
    Section {
        id: "grading",
        title: "Color grading",
        groups: &[
            g("Shadows", &[sl("gShadowHue", "Hue"), sl("gShadowSat", "Saturation"), sl("gShadowLum", "Luminance")]),
            g("Midtones", &[sl("gMidHue", "Hue"), sl("gMidSat", "Saturation"), sl("gMidLum", "Luminance")]),
            g("Highlights", &[sl("gHighHue", "Hue"), sl("gHighSat", "Saturation"), sl("gHighLum", "Luminance")]),
            g("Global", &[sl("gGlobalHue", "Hue"), sl("gGlobalSat", "Saturation"), sl("gGlobalLum", "Luminance")]),
            g("Balance", &[sl("gBlending", "Blending"), sl("gBalance", "Balance")]),
        ],
    },
    Section {
        id: "detail",
        title: "Detail",
        groups: &[
            g("Sharpening", &[sl("sharpen", "Amount"), sd("sharpenRadius", "Radius", 0.1, 1), sl("sharpenDetail", "Detail"), sl("sharpenMasking", "Masking")]),
            g("Noise reduction", &[sl("nrLuminance", "Luminance"), sl("nrLumDetail", "Detail"), sl("nrLumContrast", "Contrast"), sl("nrColor", "Color"), sl("nrColorDetail", "Detail"), sl("nrColorSmooth", "Smoothness")]),
        ],
    },
    Section {
        id: "lens",
        title: "Lens corrections",
        groups: &[
            g("Distortion", &[sl("distortion", "Amount")]),
            g("Defringe", &[sl("defringePurple", "Purple"), sl("defringeGreen", "Green")]),
            g("Vignetting", &[sl("lensVignette", "Amount"), sl("lensVignetteMid", "Midpoint")]),
        ],
    },
    Section {
        id: "transform",
        title: "Transform",
        groups: &[g(
            "Transform",
            &[sl("perspVertical", "Vertical"), sl("perspHorizontal", "Horizontal"), sd("perspRotate", "Rotate", 0.1, 1), sl("perspAspect", "Aspect"), sl("perspScale", "Scale"), sd("perspX", "X Offset", 0.1, 1), sd("perspY", "Y Offset", 0.1, 1)],
        )],
    },
    Section {
        id: "effects",
        title: "Effects",
        groups: &[
            g("Post-crop vignetting", &[sl("vignette", "Amount"), sl("vignetteMidpoint", "Midpoint"), sl("vignetteRoundness", "Roundness"), sl("vignetteFeather", "Feather"), sl("vignetteHighlights", "Highlights")]),
            g("Grain", &[sl("grain", "Amount"), sl("grainSize", "Size"), sl("grainRough", "Roughness")]),
            g("Glow", &[sl("glow", "Amount"), sl("glowRange", "Range"), sl("glowSpread", "Spread"), sl("glowWarmth", "Warmth"), sl("glowDirection", "Direction"), sl("glowSoftness", "Softness")]),
        ],
    },
    Section {
        id: "calibration",
        title: "Calibration",
        groups: &[
            g("Shadows", &[sl("shadowTint", "Tint")]),
            g("Red primary", &[sl("redHue", "Hue"), sl("redSat", "Saturation")]),
            g("Green primary", &[sl("greenHue", "Hue"), sl("greenSat", "Saturation")]),
            g("Blue primary", &[sl("blueHue", "Hue"), sl("blueSat", "Saturation")]),
        ],
    },
];

pub fn slider_def(key: &str) -> Option<&'static Slider> {
    sliders().iter().find(|s| s.key == key)
}

/// The value as Lightroom shows it: "+0.35", "-20", "5600".
pub fn format_value(key: &str, v: f64, decimals: usize, min: f64) -> String {
    if key == "temp" {
        return format!("{}", v.round() as i64);
    }
    let sign = if v > 0.0 && min < 0.0 { "+" } else { "" };
    if decimals > 0 {
        format!("{sign}{v:.decimals$}")
    } else {
        format!("{sign}{}", v.round() as i64)
    }
}

pub struct Change {
    pub value: f64,
    /// The drag ended (or a click, a reset): one step to undo.
    pub done: bool,
}

/// A slider's track colours (3.x styles.css .dev-track.grad-*), by key.
fn gradient(key: &str) -> Option<&'static [(f32, [u8; 3])]> {
    const TEMP: &[(f32, [u8; 3])] = &[(0.0, [0x3a, 0x7b, 0xff]), (0.4, [0xdd, 0xdd, 0xdd]), (1.0, [0xff, 0xc2, 0x47])];
    const TINT: &[(f32, [u8; 3])] = &[(0.0, [0x3d, 0xdc, 0x6a]), (0.5, [0xdd, 0xdd, 0xdd]), (1.0, [0xe0, 0x5c, 0xff])];
    const HUE_RED: &[(f32, [u8; 3])] = &[(0.0, [0xff, 0x3d, 0x8b]), (0.5, [0xff, 0x40, 0x40]), (1.0, [0xff, 0x9a, 0x3d])];
    const HUE_GREEN: &[(f32, [u8; 3])] = &[(0.0, [0xb8, 0xe0, 0x3d]), (0.5, [0x3d, 0xdc, 0x6a]), (1.0, [0x3d, 0xdc, 0xc0])];
    const HUE_BLUE: &[(f32, [u8; 3])] = &[(0.0, [0x3d, 0xd0, 0xff]), (0.5, [0x3d, 0x6b, 0xff]), (1.0, [0x9a, 0x3d, 0xff])];
    const SAT_RED: &[(f32, [u8; 3])] = &[(0.0, [0x8a, 0x7a, 0x7a]), (1.0, [0xff, 0x30, 0x30])];
    const SAT_GREEN: &[(f32, [u8; 3])] = &[(0.0, [0x7a, 0x8a, 0x7d]), (1.0, [0x30, 0xe0, 0x60])];
    const SAT_BLUE: &[(f32, [u8; 3])] = &[(0.0, [0x7a, 0x7f, 0x8a]), (1.0, [0x30, 0x60, 0xff])];
    const HUE: &[(f32, [u8; 3])] = &[(0.0, [0xff, 0x3d, 0x8b]), (0.2, [0xff, 0x9a, 0x3d]), (0.4, [0xff, 0xe1, 0x4d]), (0.6, [0x3d, 0xdc, 0x6a]), (0.8, [0x3d, 0xb8, 0xff]), (1.0, [0x8b, 0x7b, 0xff])];
    const SPECTRUM: &[(f32, [u8; 3])] = &[(0.0, [255, 0, 0]), (0.17, [255, 255, 0]), (0.33, [0, 255, 0]), (0.5, [0, 255, 255]), (0.67, [0, 0, 255]), (0.83, [255, 0, 255]), (1.0, [255, 0, 0])];
    Some(match key {
        "temp" | "glowWarmth" | "mask-temp" => TEMP,
        "tint" | "shadowTint" | "mask-tint" => TINT,
        "redHue" => HUE_RED,
        "greenHue" => HUE_GREEN,
        "blueHue" => HUE_BLUE,
        "redSat" => SAT_RED,
        "greenSat" => SAT_GREEN,
        "blueSat" => SAT_BLUE,
        "hue" | "mask-hue" => HUE,
        k if k.ends_with("Hue") && k.starts_with('g') => SPECTRUM,
        _ => return None,
    })
}

/// Maths typed into a number box (3.x develop/expr.js): "1920/2", "(30+15)*2", "2^3", "-0.5*pi"; units at the end are ignored.
pub fn eval_number(text: &str) -> Option<f64> {
    let t = text.to_lowercase().replace(',', ".");
    let t = t.trim();
    let t = ["px", "%", "°", "ev", "k"].iter().fold(t.to_string(), |t, u| t.strip_suffix(u).map(|x| x.to_string()).unwrap_or(t));
    let s: Vec<char> = t.chars().filter(|c| !c.is_whitespace()).collect();
    if s.is_empty() {
        return None;
    }
    struct P<'a> {
        s: &'a [char],
        i: usize,
    }
    impl P<'_> {
        fn peek(&self) -> Option<char> {
            self.s.get(self.i).copied()
        }
        fn starts(&self, w: &str) -> bool {
            w.chars().enumerate().all(|(k, c)| self.s.get(self.i + k) == Some(&c))
        }
        fn num(&mut self) -> Option<f64> {
            if self.starts("pi") {
                self.i += 2;
                return Some(std::f64::consts::PI);
            }
            if self.starts("tau") {
                self.i += 3;
                return Some(std::f64::consts::TAU);
            }
            let st = self.i;
            while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                self.i += 1;
            }
            if self.peek() == Some('e') && self.s.get(self.i + 1).is_some_and(|c| c.is_ascii_digit() || *c == '-' || *c == '+') {
                self.i += 2;
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.i += 1;
                }
            }
            self.s[st..self.i].iter().collect::<String>().parse().ok()
        }
        fn atom(&mut self) -> Option<f64> {
            match self.peek()? {
                '(' => {
                    self.i += 1;
                    let v = self.sum()?;
                    (self.peek() == Some(')')).then(|| self.i += 1)?;
                    Some(v)
                }
                '-' => {
                    self.i += 1;
                    Some(-self.atom()?)
                }
                '+' => {
                    self.i += 1;
                    self.atom()
                }
                _ => self.num(),
            }
        }
        fn pow(&mut self) -> Option<f64> {
            let b = self.atom()?;
            if self.peek() == Some('^') || self.starts("**") {
                self.i += if self.peek() == Some('^') { 1 } else { 2 };
                return Some(b.powf(self.pow()?));
            }
            Some(b)
        }
        fn product(&mut self) -> Option<f64> {
            let mut v = self.pow()?;
            while let Some(c @ ('*' | '/' | '%')) = self.peek() {
                if self.starts("**") {
                    break;
                }
                self.i += 1;
                let r = self.pow()?;
                if c != '*' && r == 0.0 {
                    return None;
                }
                v = match c {
                    '*' => v * r,
                    '/' => v / r,
                    _ => v % r,
                };
            }
            Some(v)
        }
        fn sum(&mut self) -> Option<f64> {
            let mut v = self.product()?;
            while let Some(c @ ('+' | '-')) = self.peek() {
                self.i += 1;
                let r = self.product()?;
                v = if c == '+' { v + r } else { v - r };
            }
            Some(v)
        }
    }
    let mut p = P { s: &s, i: 0 };
    let v = p.sum()?;
    (p.i == s.len() && v.is_finite()).then_some(v)
}

/// A slider row (3.x slider.jsx, .dev-slider): name, track, value, 22 px tall.
/// Drag or click the track; double-click the row to put it back; click the
/// value to type one (maths works too); right-click for Reset and Copy value.
#[allow(clippy::too_many_arguments)]
pub fn slider(ui: &mut Ui, id: &str, label: &str, value: f64, min: f64, max: f64, def: f64, step: f64, decimals: usize, log: bool, enabled: bool) -> Option<Change> {
    slider_ex(ui, id, label, value, min, max, def, step, decimals, log, enabled, None)
}

/// With a solid track colour (the Color Mixer's: 3.x Slider `color`).
#[allow(clippy::too_many_arguments)]
pub fn slider_ex(ui: &mut Ui, id: &str, label: &str, value: f64, min: f64, max: f64, def: f64, step: f64, decimals: usize, log: bool, enabled: bool, color: Option<egui::Color32>) -> Option<Change> {
    let w = ui.available_width();
    let label_w = if label.is_empty() { 0.0 } else { 76.0 };
    let (rect, row) = ui.allocate_exact_size(egui::vec2(w, 22.0), if enabled { Sense::click() } else { Sense::hover() });
    let rid = ui.make_persistent_id(("slider", id));
    let val_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - 44.0, rect.center().y - 10.0), egui::vec2(44.0, 20.0));
    let track = egui::Rect::from_min_max(egui::pos2(rect.left() + label_w + if label.is_empty() { 0.0 } else { 6.0 }, rect.center().y - 9.0), egui::pos2(val_rect.left() - 6.0, rect.center().y + 9.0));
    let tr = ui.interact(track, rid.with("track"), if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let vr = ui.interact(val_rect, rid.with("value"), if enabled { Sense::click() } else { Sense::hover() });
    let hot = row.hovered() || tr.hovered() || vr.hovered() || tr.dragged();
    let p = ui.painter().clone();
    let a = if enabled { 1.0 } else { 0.45 };
    if !label.is_empty() {
        let lc = if hot && enabled { TEXT } else { egui::Color32::from_rgb(0xb4, 0xb4, 0xb4) };
        // One line, cut with an ellipsis (3.x .dev-slider-label).
        let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), FontId::proportional(12.0), lc.gamma_multiply(a));
        job.wrap = egui::text::TextWrapping { max_width: label_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let g = p.fonts_mut(|f| f.layout_job(job));
        p.galley(egui::pos2(rect.left(), rect.center().y - g.size().y / 2.0), g, lc);
    }
    let lmin = min.max(1e-9);
    let to_t = |v: f64| if log { (v.max(lmin) / lmin).ln() / (max / lmin).ln() } else { (v - min) / (max - min) };
    let from_t = |t: f64| if log { lmin * (max / lmin).powf(t) } else { min + t * (max - min) };
    let snap = |v: f64| ((v / step).round() * step).clamp(min, max);
    // The thumb travels the track inset by its radius, as a range input's does.
    let inset = 6.5;
    let x = |t: f32| track.left() + inset + t * (track.width() - 2.0 * inset);
    let line = egui::Rect::from_min_max(egui::pos2(track.left(), track.center().y - 1.5), egui::pos2(track.right(), track.center().y + 1.5));
    match (gradient(id), color) {
        (_, Some(c)) => {
            p.rect_filled(line, CornerRadius::same(2), c.gamma_multiply(a));
        }
        (Some(stops), None) => {
            let mut mesh = egui::Mesh::default();
            for (i, (t, c)) in stops.iter().enumerate() {
                let xx = line.left() + t * line.width();
                let col = egui::Color32::from_rgb(c[0], c[1], c[2]).gamma_multiply(a);
                mesh.colored_vertex(egui::pos2(xx, line.top()), col);
                mesh.colored_vertex(egui::pos2(xx, line.bottom()), col);
                if i > 0 {
                    let k = (i as u32) * 2;
                    mesh.add_triangle(k - 2, k - 1, k);
                    mesh.add_triangle(k - 1, k, k + 1);
                }
            }
            p.add(mesh);
        }
        (None, None) => {
            p.rect_filled(line, CornerRadius::same(2), white(36).gamma_multiply(a));
            // Lit from zero (or the start) to the value.
            let zero = if log || min >= 0.0 || max <= 0.0 { 0.0 } else { to_t(0.0) as f32 };
            let pos = to_t(value).clamp(0.0, 1.0) as f32;
            let (l, r) = (zero.min(pos), zero.max(pos));
            if r - l > 0.0 {
                let fx = |t: f32| line.left() + t * line.width();
                p.rect_filled(egui::Rect::from_min_max(egui::pos2(fx(l), line.top()), egui::pos2(fx(r), line.bottom())), CornerRadius::same(2), white(107).gamma_multiply(a));
            }
        }
    }
    let thumb = egui::pos2(x(to_t(value).clamp(0.0, 1.0) as f32), track.center().y);
    p.circle_filled(thumb, 7.5, white(89).gamma_multiply(a));
    p.circle_filled(thumb, 6.5, egui::Color32::from_rgb(0x26, 0x26, 0x26));
    p.circle_filled(thumb, 4.5, egui::Color32::from_rgb(0xee, 0xee, 0xee).gamma_multiply(a));
    if tr.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    // The value: text you can click into and type.
    let edit_id = rid.with("edit");
    let mut editing: Option<String> = ui.ctx().data(|d| d.get_temp(edit_id));
    let shown = format_value(id, value, decimals, min);
    let mut out = None;
    if let Some(t) = editing.as_mut() {
        let te = egui::TextEdit::singleline(t)
            .font(FontId::proportional(12.0))
            .align(egui::Align2::RIGHT_CENTER)
            .margin(egui::Margin::symmetric(4, 2))
            .background_color(WELL)
            .desired_width(36.0);
        let r = ui.put(val_rect, te);
        if !r.has_focus() && !r.lost_focus() {
            r.request_focus();
        }
        let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if esc {
            editing = None;
        } else if r.lost_focus() || enter {
            if let Some(n) = eval_number(t) {
                out = Some(Change { value: n.clamp(min, max), done: true });
            }
            editing = None;
        }
        ui.ctx().data_mut(|d| match &editing {
            Some(t) => {
                d.insert_temp(edit_id, t.clone());
            }
            None => d.remove::<String>(edit_id),
        });
    } else {
        if vr.hovered() && enabled {
            p.rect(val_rect, CornerRadius::same(4), WELL, Stroke::new(1.0, LINE2), egui::StrokeKind::Inside);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        p.text(egui::pos2(val_rect.right() - 5.0, val_rect.center().y), Align2::RIGHT_CENTER, &shown, FontId::proportional(12.0), TEXT.gamma_multiply(a));
        if vr.clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(edit_id, shown.clone()));
        }
    }
    if !enabled {
        return None;
    }
    let row_any = |f: &dyn Fn(&egui::Response) -> bool| f(&row) || f(&tr);
    let row_dbl = row_any(&|r: &egui::Response| r.double_clicked());
    if row_dbl {
        return Some(Change { value: def, done: true });
    }
    let menu_on = |r: &egui::Response| {
        let mut res = None;
        crate::widgets::context_menu(r, |ui| {
            crate::widgets::menu_head(ui, &format!("{label}: {shown}"));
            let lbl = format!("Reset {label}");
            if crate::widgets::Item::new(&lbl).icon("reset").hint("Double-click").enabled((value - def).abs() > 1e-9).show(ui) {
                res = Some(Change { value: def, done: true });
            }
            if crate::widgets::Item::new("Copy value").icon("copy").show(ui) {
                ui.ctx().copy_text(shown.clone());
            }
        });
        res
    };
    if let Some(c) = menu_on(&row).or_else(|| menu_on(&tr)) {
        return Some(c);
    }
    if out.is_some() {
        return out;
    }
    if tr.is_pointer_button_down_on() || tr.drag_stopped() || tr.clicked() {
        if let Some(pos) = tr.interact_pointer_pos().or(ui.input(|i| i.pointer.interact_pos())) {
            let t = ((pos.x - track.left() - inset) / (track.width() - 2.0 * inset)) as f64;
            let v = snap(from_t(t.clamp(0.0, 1.0)));
            let done = tr.drag_stopped() || tr.clicked();
            if (v - value).abs() > 1e-9 || done {
                return Some(Change { value: v, done });
            }
        }
    }
    None
}

/// A section's title bar: open or closed, and a reset when it's changed.
pub fn header(ui: &mut Ui, title: &str, open: bool, edited: bool) -> (bool, bool, egui::Response) {
    // 3.x .dev-section: a faint rule on top, then a 32 px head.
    let top = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), top, Stroke::new(1.0, egui::Color32::from_white_alpha(13)));
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::click());
    let hot = open || resp.hovered();
    let mut x = rect.left() + 2.0;
    if edited && !open {
        ui.painter().circle_filled(egui::pos2(x + 3.0, rect.center().y), 3.0, crate::theme::ACCENT);
        x += 14.0;
    }
    ui.painter().text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, title, crate::theme::semibold(13.0), if hot { TEXT } else { crate::theme::TEXT2 });
    ui.painter().text(egui::pos2(rect.right() - 6.0, rect.center().y), Align2::CENTER_CENTER, if open { "▾" } else { "▸" }, egui::FontId::proportional(11.0), MUTED);
    let mut reset = false;
    if edited {
        let r = egui::Rect::from_center_size(egui::pos2(rect.right() - 27.0, rect.center().y), egui::vec2(22.0, 22.0));
        let rr = ui.interact(r, ui.scope_id().with(("reset", title)), Sense::click()).on_hover_text(format!("Reset {title}"));
        if rr.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(crate::theme::R), crate::theme::SEL);
        }
        crate::theme::icon("reset", 13.0, if rr.hovered() { TEXT } else { MUTED }).paint_at(ui, egui::Rect::from_center_size(r.center(), egui::vec2(13.0, 13.0)));
        reset = rr.clicked();
    }
    (resp.clicked() && !reset, reset, resp)
}
