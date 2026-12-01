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

/// A slider row (3.x .slider): name, value, a thin track with its thumb. Double-click puts it back.
#[allow(clippy::too_many_arguments)]
pub fn slider(ui: &mut Ui, id: &str, label: &str, value: f64, min: f64, max: f64, def: f64, step: f64, decimals: usize, log: bool, enabled: bool) -> Option<Change> {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 36.0), if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let p = ui.painter();
    let text = if enabled { TEXT2 } else { FAINT };
    p.text(egui::pos2(rect.left(), rect.top() + 9.0), Align2::LEFT_CENTER, label, FontId::proportional(13.0), text);
    let changed_from_def = (value - def).abs() > 1e-9;
    p.text(egui::pos2(rect.right(), rect.top() + 9.0), Align2::RIGHT_CENTER, format_value(id, value, decimals, min), FontId::proportional(13.0), if changed_from_def { TEXT } else { MUTED });
    let track = egui::Rect::from_min_max(egui::pos2(rect.left() + 6.0, rect.top() + 24.0), egui::pos2(rect.right() - 6.0, rect.top() + 28.0));
    let to_t = |v: f64| if log { (v / min).ln() / (max / min).ln() } else { (v - min) / (max - min) };
    let from_t = |t: f64| if log { min * (max / min).powf(t) } else { min + t * (max - min) };
    p.rect_filled(track, CornerRadius::same(2), WELL);
    // The part between the default and the value, lit.
    let (a, b) = (to_t(def).clamp(0.0, 1.0) as f32, to_t(value).clamp(0.0, 1.0) as f32);
    let x = |t: f32| track.left() + t * track.width();
    if changed_from_def {
        p.rect_filled(egui::Rect::from_min_max(egui::pos2(x(a.min(b)), track.top()), egui::pos2(x(a.max(b)), track.bottom())), CornerRadius::same(2), white(60));
    }
    let thumb = egui::pos2(x(b), track.center().y);
    let hot = resp.hovered() || resp.dragged();
    p.circle(thumb, if hot { 7.0 } else { 6.0 }, if enabled { ACCENT } else { FAINT }, Stroke::new(1.0, egui::Color32::from_black_alpha(80)));
    if !enabled {
        return None;
    }
    if resp.double_clicked() {
        return Some(Change { value: def, done: true });
    }
    if resp.dragged() || resp.drag_started() || (resp.clicked() && !resp.double_clicked()) {
        if let Some(pos) = resp.interact_pointer_pos() {
            let fine = ui.input(|i| i.modifiers.shift);
            let t = if fine && resp.dragged() {
                to_t(value) + (resp.drag_delta().x / track.width() / 10.0) as f64
            } else {
                ((pos.x - track.left()) / track.width()) as f64
            };
            let mut v = from_t(t.clamp(0.0, 1.0));
            v = if log { (v / 50.0).round() * 50.0 } else { (v / step).round() * step };
            v = v.clamp(min, max);
            let done = resp.drag_stopped() || (resp.clicked() && !resp.dragged());
            if (v - value).abs() > 1e-9 || done {
                return Some(Change { value: v, done });
            }
        }
    }
    if resp.drag_stopped() {
        return Some(Change { value, done: true });
    }
    // Arrow keys step it while hovered (as 3.x's sliders).
    if resp.hovered() {
        let (up, down) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown)));
        if up || down {
            let s = if log { 50.0 } else { step };
            let v = (value + if up { s } else { -s }).clamp(min, max);
            return Some(Change { value: v, done: true });
        }
    }
    None
}

/// A section's title bar: open or closed, and a reset when it's changed.
pub fn header(ui: &mut Ui, title: &str, open: bool, edited: bool) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::ZERO, HOVER);
    }
    crate::theme::icon(if open { "chevD" } else { "chevR" }, 14.0, MUTED).paint_at(ui, egui::Rect::from_center_size(egui::pos2(rect.left() + 18.0, rect.center().y), egui::vec2(14.0, 14.0)));
    ui.painter().text(egui::pos2(rect.left() + 34.0, rect.center().y), Align2::LEFT_CENTER, title, crate::theme::semibold(14.0), TEXT);
    let mut reset = false;
    if edited {
        let r = egui::Rect::from_center_size(egui::pos2(rect.right() - 20.0, rect.center().y), egui::vec2(24.0, 24.0));
        let rr = ui.interact(r, ui.scope_id().with(("reset", title)), Sense::click()).on_hover_text("Reset this section");
        crate::theme::icon("refresh", 14.0, if rr.hovered() { TEXT } else { MUTED }).paint_at(ui, egui::Rect::from_center_size(r.center(), egui::vec2(14.0, 14.0)));
        reset = rr.clicked();
    }
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, LINE));
    (resp.clicked() && !reset, reset)
}
