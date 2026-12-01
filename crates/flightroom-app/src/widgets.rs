//! Small pieces of 3.x's interface: sidebar items, icon buttons, segmented
//! switches, the star row and the toast.

use crate::theme::{self, *};
use egui::{Align2, Color32, CornerRadius, FontId, Response, Sense, Stroke, Ui, Vec2};

/// A sidebar entry (3.x .nav-item): icon, label, the current one lit.
pub fn nav_item(ui: &mut Ui, icon: &str, label: &str, active: bool, enabled: bool, hint: Option<&str>) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), if enabled { Sense::click() } else { Sense::hover() });
    let hovered = resp.hovered() && enabled;
    if active {
        ui.painter().rect(rect, CornerRadius::same(R), SEL, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    } else if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(R), HOVER);
    }
    let color = if !enabled {
        FAINT
    } else if active || hovered {
        TEXT
    } else {
        TEXT2
    };
    let ir = egui::Rect::from_center_size(egui::pos2(rect.left() + 19.0, rect.center().y), egui::vec2(18.0, 18.0));
    theme::icon(icon, 18.0, color).paint_at(ui, ir);
    ui.painter().text(egui::pos2(rect.left() + 38.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.0), color);
    if let Some(h) = hint {
        ui.painter().text(egui::pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, h, FontId::proportional(12.0), FAINT);
    }
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// A square button with an icon (3.x .icon-btn).
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> Response {
    icon_toggle(ui, icon, tip, false)
}

pub fn icon_toggle(ui: &mut Ui, icon: &str, tip: &str, on: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), Sense::click());
    if on {
        ui.painter().rect_filled(rect, CornerRadius::same(R), SEL);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(R), HOVER);
    }
    let c = if resp.hovered() || on { TEXT } else { TEXT2 };
    theme::icon(icon, 18.0, c).paint_at(ui, egui::Rect::from_center_size(rect.center(), egui::vec2(18.0, 18.0)));
    resp.on_hover_text(tip)
}

/// The one bright button of a view (3.x .btn.primary): off-white with dark ink.
pub fn primary(ui: &mut Ui, label: &str) -> Response {
    let b = egui::Button::new(egui::RichText::new(label).color(ACCENT_INK)).fill(ACCENT).stroke(Stroke::NONE).corner_radius(CornerRadius::same(R)).min_size(egui::vec2(0.0, 32.0));
    ui.add(b)
}

pub fn button(ui: &mut Ui, label: &str) -> Response {
    ui.add(egui::Button::new(label).min_size(egui::vec2(0.0, 32.0)))
}

/// A row of choices, one lit (3.x .seg).
pub fn segmented<T: PartialEq + Clone>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    let font = FontId::proportional(13.0);
    let widths: Vec<f32> = options.iter().map(|(_, l)| ui.fonts_mut(|f| f.layout_no_wrap(l.to_string(), font.clone(), TEXT).size().x) + 20.0).collect();
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(total, 32.0), Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(R), WELL, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    let mut x = rect.left() + 2.0;
    for ((v, label), w) in options.iter().zip(widths) {
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 2.0), egui::vec2(w, rect.height() - 4.0));
        let resp = ui.interact(r, ui.scope_id().with(("seg", label)), Sense::click());
        let on = *value == *v;
        if on {
            ui.painter().rect_filled(r, CornerRadius::same(R - 2), RAISED);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(R - 2), HOVER);
        }
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *label, font.clone(), if on { TEXT } else { MUTED });
        if resp.clicked() && !on {
            *value = v.clone();
            changed = true;
        }
        x += w;
    }
    changed
}

/// Five stars; answers the star clicked (clicking the photo's own rating clears it, as 3.x).
pub fn stars(ui: &mut Ui, rating: i32, size: f32, interactive: bool) -> Option<i32> {
    let gap = size * 0.25;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(5.0 * size + 4.0 * gap, size), if interactive { Sense::click() } else { Sense::hover() });
    let hover_n = resp.hover_pos().filter(|_| interactive).map(|p| (((p.x - rect.left()) / (size + gap)).floor() as i32 + 1).clamp(1, 5));
    let shown = hover_n.unwrap_or(rating);
    for i in 0..5 {
        let r = egui::Rect::from_min_size(egui::pos2(rect.left() + i as f32 * (size + gap), rect.top()), Vec2::splat(size));
        let lit = (i + 1) <= shown;
        let c = if lit {
            if hover_n.is_some() && (i + 1) > rating {
                STAR.gamma_multiply(0.6)
            } else {
                STAR
            }
        } else {
            white(40)
        };
        theme::icon("star", size, c).paint_at(ui, r);
    }
    if resp.clicked() {
        let n = hover_n.unwrap_or(0);
        return Some(if n == rating { 0 } else { n });
    }
    None
}

/// A short message at the bottom of `rect` (3.x .toast).
pub fn toast(ui: &Ui, rect: egui::Rect, text: &str, alpha: f32) {
    let font = FontId::proportional(14.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, TEXT.gamma_multiply(alpha));
    let size = galley.size() + egui::vec2(32.0, 20.0);
    let r = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.bottom() - 28.0 - size.y / 2.0), size);
    let p = ui.painter();
    p.rect(r, CornerRadius::same(R2), RAISED.gamma_multiply(alpha), Stroke::new(1.0, LINE2.gamma_multiply(alpha)), egui::StrokeKind::Inside);
    p.galley(r.min + egui::vec2(16.0, 10.0), galley, TEXT);
}

/// A small grey label over a group of controls (3.x .nav-label: not uppercase).
pub fn section_label(ui: &mut Ui, text: &str) {
    ui.add_space(12.0);
    ui.label(egui::RichText::new(text).size(12.0).color(MUTED));
    ui.add_space(2.0);
}

pub fn dim(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(MUTED)
}

pub fn faint(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(FAINT).size(12.0)
}

/// "3 min ago", "yesterday"...
pub fn ago(ms: u64) -> String {
    let now = flightroom_core::catalog::now();
    let s = now.saturating_sub(ms) / 1000;
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86399 => format!("{} h ago", s / 3600),
        86400..=172799 => "yesterday".into(),
        _ => format!("{} days ago", s / 86400),
    }
}

/// A plain coloured bar (progress).
pub fn bar(ui: &mut Ui, frac: f32, width: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 4.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(2), LINE2);
    let mut f = rect;
    f.set_width(rect.width() * frac.clamp(0.0, 1.0));
    ui.painter().rect_filled(f, CornerRadius::same(2), ACCENT);
}

pub fn shutter(t: f64) -> String {
    if t >= 1.0 {
        let v = (t * 10.0).round() / 10.0;
        format!("{v}s")
    } else {
        format!("1/{}", (1.0 / t).round())
    }
}

pub const NONE: Color32 = Color32::TRANSPARENT;
