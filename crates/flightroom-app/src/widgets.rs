//! 3.x's interface pieces, drawn to the same sizes as its stylesheet
//! (src/styles.css): sidebar items, buttons (.btn, .btn-sm, .btn-primary,
//! .btn-ghost), icon buttons (.icon-btn), segmented switches (.seg), dropdowns
//! (ui.jsx Dropdown, .dd), check boxes, right-click menus (menu.jsx, .cm),
//! panel handles (ui.jsx PanelHandle), keycaps, the star row and the toast.

use crate::theme::{self, *};
use egui::{Align2, Color32, CornerRadius, FontId, Response, Sense, Stroke, Ui, Vec2};

/// --panel-2: rgba(255,255,255,.06).
pub const PANEL2: Color32 = white(15);
/// --panel: rgba(255,255,255,.035).
pub const PANEL: Color32 = white(9);

/// A sidebar entry (3.x .nav-item): icon, label, a count or "New" at the right; the current one lit.
pub fn nav_item(ui: &mut Ui, icon: &str, label: &str, active: bool, enabled: bool, hint: Option<&str>) -> Response {
    nav_item_ex(ui, NavIcon::Icon(icon), label, active, enabled, hint, false)
}

pub enum NavIcon<'a> {
    Icon(&'a str),
    Dot(Color32),
}

/// `rail`: Develop's and the Library's slim sidebar (.app.rail): 40 x 36, icon only, the label as its tooltip.
pub fn nav_item_ex(ui: &mut Ui, icon: NavIcon, label: &str, active: bool, enabled: bool, hint: Option<&str>, rail: bool) -> Response {
    let size = if rail { egui::vec2(40.0, 36.0) } else { egui::vec2(ui.available_width(), 34.0) };
    let (rect, resp) = if rail {
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), Sense::hover());
        let rect = egui::Rect::from_center_size(r.center(), size);
        (rect, ui.interact(rect, ui.scope_id().with(("nav", label)), if enabled { Sense::click() } else { Sense::hover() }))
    } else {
        ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() })
    };
    let hovered = resp.hovered() && enabled;
    if active {
        ui.painter().rect(rect, CornerRadius::same(R2), SEL, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    } else if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(R2), PANEL2);
    }
    let color = if !enabled {
        FAINT
    } else if active || hovered {
        TEXT
    } else {
        TEXT2
    };
    let cx = if rail { rect.center().x } else { rect.left() + 19.0 };
    let ir = egui::Rect::from_center_size(egui::pos2(cx, rect.center().y), egui::vec2(18.0, 18.0));
    match icon {
        NavIcon::Icon(i) => theme::icon(i, 18.0, color).paint_at(ui, ir),
        NavIcon::Dot(c) => {
            ui.painter().circle_filled(ir.center(), 4.0, c);
        }
    }
    if !rail {
        ui.painter().text(egui::pos2(rect.left() + 38.0, rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.0), color);
        if let Some(h) = hint {
            if h == "New" {
                let g = ui.painter().layout_no_wrap("New".into(), FontId::proportional(12.0), MUTED);
                let x = rect.right() - 10.0 - g.size().x;
                ui.painter().circle_filled(egui::pos2(x - 9.0, rect.center().y), 3.0, ACCENT);
                ui.painter().galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, MUTED);
            } else {
                ui.painter().text(egui::pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, h, FontId::monospace(12.0), MUTED);
            }
        }
    }
    let resp = if rail { resp.on_hover_text(label) } else { resp };
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// A square button with an icon (3.x .icon-btn, 32 px).
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> Response {
    icon_btn(ui, icon, tip, false, 32.0, 18.0)
}

pub fn icon_toggle(ui: &mut Ui, icon: &str, tip: &str, on: bool) -> Response {
    icon_btn(ui, icon, tip, on, 32.0, 18.0)
}

/// .icon-btn at any size: 32 (icon 18), .sm 26 (icon 14-15), .tiny 20 (icon 14). Muted until hovered or on.
pub fn icon_btn(ui: &mut Ui, icon: &str, tip: &str, on: bool, size: f32, icon_size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), Sense::click());
    paint_icon_btn(ui, rect, &resp, icon, on, icon_size, ui.is_enabled());
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(crate::native::t(tip))
    }
}

pub fn paint_icon_btn(ui: &Ui, rect: egui::Rect, resp: &Response, icon: &str, on: bool, icon_size: f32, enabled: bool) {
    let r = CornerRadius::same(if rect.width() >= 30.0 { R2 } else if rect.width() >= 24.0 { R } else { 4 });
    if on {
        ui.painter().rect_filled(rect, r, SEL);
    } else if resp.hovered() && enabled {
        ui.painter().rect_filled(rect, r, PANEL2);
    }
    let c = if !enabled {
        FAINT
    } else if resp.hovered() || on {
        TEXT
    } else {
        MUTED
    };
    theme::icon(icon, icon_size, c).paint_at(ui, egui::Rect::from_center_size(rect.center(), egui::vec2(icon_size, icon_size)));
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Normal,
    Primary,
    Ghost,
    Danger,
}

/// 3.x .btn: 36 px (`small`: .btn-sm, 28 px), an optional icon before the label.
pub fn btn(ui: &mut Ui, icon: Option<&str>, label: &str, kind: Kind, small: bool) -> Response {
    btn_h(ui, icon, label, kind, if small { 28.0 } else { 36.0 })
}

/// A button of a given height (the bars' buttons are 30 px, Develop's panel 26 px).
pub fn btn_h(ui: &mut Ui, icon: Option<&str>, label: &str, kind: Kind, h: f32) -> Response {
    let small = h < 32.0;
    let font = FontId::proportional(if small { 13.0 } else { 14.0 });
    let pad = if small { 10.0 } else { 14.0 };
    let gap = if small { 6.0 } else { 8.0 };
    let isz = if small { 14.0 } else { 16.0 };
    let g = ui.painter().layout_no_wrap(label.to_string(), font.clone(), TEXT);
    let w = pad * 2.0 + g.size().x + if icon.is_some() { isz + if label.is_empty() { 0.0 } else { gap } } else { 0.0 };
    let enabled = ui.is_enabled();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
    paint_btn(ui, rect, &resp, icon, label, kind, small, enabled);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// A button spread to a given width (.btn.full).
pub fn btn_full(ui: &mut Ui, icon: Option<&str>, label: &str, kind: Kind, small: bool) -> Response {
    let h = if small { 28.0 } else { 36.0 };
    let enabled = ui.is_enabled();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::click());
    paint_btn(ui, rect, &resp, icon, label, kind, small, enabled);
    resp
}

#[allow(clippy::too_many_arguments)]
pub fn paint_btn(ui: &Ui, rect: egui::Rect, resp: &Response, icon: Option<&str>, label: &str, kind: Kind, small: bool, enabled: bool) {
    let font = FontId::proportional(if small { 13.0 } else { 14.0 });
    let gap = if small { 6.0 } else { 8.0 };
    let isz = if small { 14.0 } else { 16.0 };
    let r = CornerRadius::same(if small { R } else { R2 });
    let hov = resp.hovered() && enabled;
    let pressed = resp.is_pointer_button_down_on() && enabled;
    let rect = if pressed { rect.shrink(rect.width() * 0.01) } else { rect };
    let a = if enabled { 1.0 } else { 0.45 };
    let (fill, stroke, ink) = match kind {
        Kind::Primary => (if hov { Color32::WHITE } else { ACCENT }, Color32::TRANSPARENT, ACCENT_INK),
        Kind::Ghost => (if hov { PANEL2 } else { Color32::TRANSPARENT }, Color32::TRANSPARENT, TEXT),
        Kind::Danger => (
            if hov { Color32::from_rgba_unmultiplied(229, 96, 110, 41) } else { Color32::from_rgba_unmultiplied(229, 96, 110, 20) },
            Color32::from_rgba_unmultiplied(229, 96, 110, 77),
            Color32::from_rgb(0xf0, 0xa3, 0xab),
        ),
        Kind::Normal => (if hov { SEL } else { PANEL2 }, LINE2, TEXT),
    };
    let p = ui.painter();
    p.rect(rect, r, fill.gamma_multiply(a), Stroke::new(1.0, stroke.gamma_multiply(a)), egui::StrokeKind::Inside);
    let g = p.layout_no_wrap(label.to_string(), font, ink.gamma_multiply(a));
    let total = g.size().x + if icon.is_some() { isz + if label.is_empty() { 0.0 } else { gap } } else { 0.0 };
    let mut x = rect.center().x - total / 2.0;
    if let Some(i) = icon {
        theme::icon(i, isz, ink.gamma_multiply(a)).paint_at(ui, egui::Rect::from_min_size(egui::pos2(x, rect.center().y - isz / 2.0), egui::vec2(isz, isz)));
        x += isz + gap;
    }
    p.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, ink);
}

/// The one bright button of a view (3.x .btn.btn-primary): off-white with dark ink.
pub fn primary(ui: &mut Ui, label: &str) -> Response {
    btn(ui, None, label, Kind::Primary, false)
}

pub fn button(ui: &mut Ui, label: &str) -> Response {
    btn(ui, None, label, Kind::Normal, false)
}

/// .btn-sm.
pub fn button_sm(ui: &mut Ui, label: &str) -> Response {
    btn(ui, None, label, Kind::Normal, true)
}

/// A row of choices, one lit (3.x .seg, 36 px; `seg_small`: .seg.small, 30 px).
pub fn segmented<T: PartialEq + Clone>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    seg_ex(ui, value, options, 30.0, 14.0, 12.0)
}

pub fn seg_small<T: PartialEq + Clone>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    seg_ex(ui, value, options, 24.0, 13.0, 10.0)
}

/// `inner`: a choice's height (the switch is 4 px taller); `pad`: either side of its label.
pub fn seg_ex<T: PartialEq + Clone>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], inner: f32, size: f32, pad: f32) -> bool {
    let mut changed = false;
    let font = FontId::proportional(size);
    let widths: Vec<f32> = options.iter().map(|(_, l)| ui.fonts_mut(|f| f.layout_no_wrap(l.to_string(), font.clone(), TEXT).size().x) + pad * 2.0).collect();
    let total: f32 = widths.iter().sum::<f32>() + 6.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(total, inner + 6.0), Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(R2), PANEL2, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    let mut x = rect.left() + 3.0;
    for ((v, label), w) in options.iter().zip(widths) {
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 3.0), egui::vec2(w, inner));
        let resp = ui.interact(r, ui.scope_id().with(("seg", label)), Sense::click());
        let on = *value == *v;
        if on {
            ui.painter().rect_filled(r, CornerRadius::same(R), SEL);
        }
        let c = if on || resp.hovered() { TEXT } else { MUTED };
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *label, font.clone(), c);
        if resp.clicked() && !on {
            *value = v.clone();
            changed = true;
        }
        x += w;
    }
    changed
}

/// A check box as 3.x's (the system's, with Flightroom's off-white accent): `ui.checkbox` with 3.x's look.
pub fn check(ui: &mut Ui, on: &mut bool, label: impl Into<egui::WidgetText>) -> Response {
    let label: egui::WidgetText = label.into();
    let font = FontId::proportional(14.0);
    let g = label.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::FontSelection::FontId(font));
    let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(13.0 + 8.0 + g.size().x, g.size().y.max(20.0)), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let b = egui::Rect::from_center_size(egui::pos2(rect.left() + 6.5, rect.center().y), egui::vec2(13.0, 13.0));
    paint_check(ui, b, *on, resp.hovered());
    let c = if ui.is_enabled() { TEXT } else { FAINT };
    ui.painter().galley(egui::pos2(rect.left() + 21.0, rect.center().y - g.size().y / 2.0), g, c);
    resp
}

pub fn paint_check(ui: &Ui, b: egui::Rect, on: bool, hot: bool) {
    let p = ui.painter();
    if on {
        p.rect_filled(b, CornerRadius::same(3), if hot { Color32::WHITE } else { ACCENT });
        let pts = [b.left_top() + egui::vec2(3.0, 6.8), b.left_top() + egui::vec2(5.4, 9.2), b.left_top() + egui::vec2(10.0, 4.0)];
        p.line(pts.to_vec(), Stroke::new(1.6, ACCENT_INK));
    } else {
        p.rect(b, CornerRadius::same(3), WELL, Stroke::new(1.0, if hot { white(120) } else { white(80) }), egui::StrokeKind::Inside);
    }
}

/// 3.x's Dropdown (ui.jsx, .dd): a button with the choice and a small chevron; the
/// list drops below it (above near the bottom), styled as the app's own menus.
/// Same use as egui's ComboBox: `Dd::from_id_salt(..).selected_text(..).show_ui(ui, |ui| ui.selectable_value(..))`.
pub struct Dd {
    id: egui::Id,
    text: egui::WidgetText,
    width: Option<f32>,
    height: f32,
    list_h: f32,
    font: f32,
    radius: u8,
    on: bool,
    ghost: bool,
    tip: Option<String>,
}

impl Dd {
    pub fn from_id_salt(salt: impl std::hash::Hash + std::fmt::Debug) -> Self {
        Dd { id: egui::Id::unique(("dd", salt)), text: "Choose…".into(), width: None, height: 36.0, list_h: 360.0, font: 14.0, radius: R2, on: false, ghost: false, tip: None }
    }
    pub fn selected_text(mut self, t: impl Into<egui::WidgetText>) -> Self {
        self.text = t.into();
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }
    /// The list's height before it scrolls (ComboBox's `height`).
    pub fn height(mut self, h: f32) -> Self {
        self.list_h = h;
        self
    }
    /// The button's height and text size: .dd 36/14, the bars' 30/13, Develop's panel 26/12.
    pub fn size(mut self, h: f32, font: f32) -> Self {
        self.height = h;
        self.font = font;
        self.radius = if h <= 28.0 { R } else { R2 };
        self
    }
    /// Lit, as a filter that's in use (.dd.on).
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn tip(mut self, t: impl Into<String>) -> Self {
        self.tip = Some(t.into());
        self
    }
    /// No fill or edge until hovered (the Vectorscope's space menu).
    pub fn ghost(mut self) -> Self {
        self.ghost = true;
        self
    }

    pub fn show_ui<R>(self, ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        let font = FontId::proportional(self.font);
        let muted_text = self.font <= 13.0 && !self.on;
        let g = self.text.into_galley(ui, Some(egui::TextWrapMode::Truncate), self.width.map_or(400.0, |w| w - 34.0), egui::FontSelection::FontId(font));
        let w = self.width.unwrap_or(g.size().x + 42.0);
        let enabled = ui.is_enabled();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, self.height), Sense::click());
        let popup_id = self.id.with("popup");
        let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        let border = if open {
            white(140)
        } else if self.on || resp.hovered() {
            white(56)
        } else {
            LINE2
        };
        let fill = if self.on { SEL } else if self.ghost { egui::Color32::TRANSPARENT } else { BG2 };
        let border = if self.ghost && !open && !resp.hovered() { egui::Color32::TRANSPARENT } else { border };
        let a = if enabled { 1.0 } else { 0.5 };
        let p = ui.painter();
        p.rect(rect, CornerRadius::same(self.radius), fill.gamma_multiply(a), Stroke::new(1.0, border.gamma_multiply(a)), egui::StrokeKind::Inside);
        let tc = if muted_text { MUTED } else { TEXT };
        p.galley(egui::pos2(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, tc.gamma_multiply(a));
        theme::icon("chevD", 12.0, MUTED).paint_at(ui, egui::Rect::from_center_size(egui::pos2(rect.right() - 16.0, rect.center().y), egui::vec2(12.0, 12.0)));
        let resp = match &self.tip {
            Some(t) => resp.on_hover_text(t.as_str()),
            None => resp,
        };
        let inner = egui::Popup::menu(&resp)
            .id(popup_id)
            .width(rect.width().max(180.0))
            .gap(4.0)
            .frame(menu_frame())
            .show(|ui| {
                menu_style(ui);
                ui.set_min_width(rect.width());
                egui::ScrollArea::vertical()
                    .max_height(self.list_h)
                    .show(ui, |ui| ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), content).inner)
                    .inner
            });
        egui::InnerResponse::new(inner.map(|r| r.inner), resp)
    }
}

/// The frame of 3.x's menus and dropdown lists (.cm, .dd-menu): --raised, a light edge, 4 px in.
pub fn menu_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(RAISED)
        .stroke(Stroke::new(1.0, LINE2))
        .corner_radius(CornerRadius::same(R2))
        .inner_margin(egui::Margin::same(4))
        .shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(102) })
}

/// Items in a menu look like 3.x's: 13 px, 28 px tall, lit on hover, no box around the chosen one.
pub fn menu_style(ui: &mut Ui) {
    let s = ui.style_mut();
    s.spacing.item_spacing = egui::vec2(8.0, 0.0);
    s.spacing.button_padding = egui::vec2(10.0, 6.0);
    s.spacing.interact_size.y = 28.0;
    s.override_font_id = Some(FontId::proportional(13.0));
    let v = &mut s.visuals;
    v.selection.bg_fill = Color32::TRANSPARENT;
    v.selection.stroke = Stroke::new(1.0, TEXT);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(4);
        w.bg_stroke = Stroke::NONE;
        w.expansion = 0.0;
    }
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT2);
    v.widgets.hovered.weak_bg_fill = SEL;
    v.widgets.hovered.bg_fill = SEL;
    v.widgets.active.weak_bg_fill = SEL;
    v.widgets.active.bg_fill = SEL;
    v.widgets.open.weak_bg_fill = SEL;
}

/// One entry of a right-click menu (menu.jsx .cm-item): tick column, icon column, label, hint (a key) at the right.
pub struct Item<'a> {
    pub label: &'a str,
    pub icon: Option<&'a str>,
    pub hint: Option<&'a str>,
    pub checked: Option<bool>,
    pub enabled: bool,
    pub danger: bool,
}

impl<'a> Item<'a> {
    pub fn new(label: &'a str) -> Self {
        Item { label, icon: None, hint: None, checked: None, enabled: true, danger: false }
    }
    pub fn icon(mut self, i: &'a str) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn hint(mut self, h: &'a str) -> Self {
        self.hint = Some(h);
        self
    }
    pub fn checked(mut self, c: bool) -> Self {
        self.checked = Some(c);
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    /// Clicked (the menu then closes, as 3.x's).
    pub fn show(self, ui: &mut Ui) -> bool {
        let font = FontId::proportional(13.0);
        let hint = self.hint.map(crate::native::t);
        let g = ui.painter().layout_no_wrap(self.label.to_string(), font.clone(), TEXT);
        let hint_w = hint.as_ref().map_or(0.0, |h| ui.painter().layout_no_wrap(h.to_string(), FontId::proportional(12.0), MUTED).size().x + 16.0);
        let w = (8.0 + 14.0 + 8.0 + 14.0 + 8.0 + g.size().x + hint_w + 8.0).max(196.0 - 8.0).max(ui.available_width());
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 28.0), if self.enabled { Sense::click() } else { Sense::hover() });
        let hl = resp.hovered() && self.enabled;
        let p = ui.painter();
        if hl {
            p.rect_filled(rect, CornerRadius::same(4), SEL);
        }
        let ink = if !self.enabled {
            FAINT
        } else if self.danger && hl {
            BAD
        } else if hl {
            TEXT
        } else {
            TEXT2
        };
        let mut x = rect.left() + 8.0;
        if let Some(c) = self.checked {
            if c {
                theme::icon("check", 13.0, TEXT).paint_at(ui, egui::Rect::from_center_size(egui::pos2(x + 7.0, rect.center().y), egui::vec2(13.0, 13.0)));
            }
            x += 14.0 + 8.0;
        }
        if let Some(i) = self.icon {
            let c = if !self.enabled { FAINT } else if hl { TEXT } else { MUTED };
            theme::icon(i, 14.0, c).paint_at(ui, egui::Rect::from_center_size(egui::pos2(x + 7.0, rect.center().y), egui::vec2(14.0, 14.0)));
            x += 14.0 + 8.0;
        } else if self.checked.is_none() {
            x += 14.0 + 8.0;
        }
        p.text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, self.label, font, ink);
        if let Some(h) = hint {
            p.text(egui::pos2(rect.right() - 8.0, rect.center().y), Align2::RIGHT_CENTER, h, FontId::proportional(12.0), MUTED);
        }
        if resp.clicked() {
            ui.close();
            return true;
        }
        false
    }
}

/// A menu's title line (.cm-head) and its dividers (.cm-sep).
pub fn menu_head(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(188.0), 26.0), Sense::hover());
    ui.painter().text(egui::pos2(rect.left() + 8.0, rect.center().y + 1.0), Align2::LEFT_CENTER, text, FontId::proportional(12.0), MUTED);
}

pub fn menu_sep(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(rect.x_range().shrink(4.0), rect.center().y, Stroke::new(1.0, LINE));
}

/// Opens a right-click menu on `resp` in 3.x's style.
pub fn context_menu(resp: &Response, content: impl FnOnce(&mut Ui)) {
    egui::Popup::context_menu(resp).frame(menu_frame()).show(|ui| {
        menu_style(ui);
        ui.set_min_width(196.0);
        content(ui)
    });
}

/// A menu dropped under a button (a "⋯" button's menu), right edges lined up.
pub fn button_menu(resp: &Response, content: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(resp)
        .frame(menu_frame())
        .align(egui::RectAlign::BOTTOM_END)
        .gap(4.0)
        .show(|ui| {
            menu_style(ui);
            ui.set_min_width(196.0);
            content(ui)
        });
}

/// Which edge a panel is on, for its handle (ui.jsx PanelHandle).
#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Left,
    Right,
    Bottom,
}

/// The thin strip on a panel's edge that hides or shows it: 14 x 48 (48 x 14 at the bottom),
/// centred on `edge` (the x of a side panel's edge, or the y of the filmstrip's top).
pub fn panel_handle(ui: &Ui, side: Side, open: bool, edge: f32, span: egui::Rangef, tip: &str) -> bool {
    let rect = match side {
        Side::Left => egui::Rect::from_min_size(egui::pos2(edge, span.center() - 24.0), egui::vec2(14.0, 48.0)),
        Side::Right => egui::Rect::from_min_size(egui::pos2(edge - 14.0, span.center() - 24.0), egui::vec2(14.0, 48.0)),
        Side::Bottom => egui::Rect::from_min_size(egui::pos2(span.center() - 24.0, edge - 14.0), egui::vec2(48.0, 14.0)),
    };
    let id = egui::Id::unique(("panel-handle", side as u8));
    let icon = match (side, open) {
        (Side::Left, true) | (Side::Right, false) => "chevL",
        (Side::Left, false) | (Side::Right, true) => "chevR",
        (Side::Bottom, true) => "chevD",
        (Side::Bottom, false) => "chevU",
    };
    let cr = match side {
        Side::Left => CornerRadius { nw: 0, sw: 0, ne: R2, se: R2 },
        Side::Right => CornerRadius { nw: R2, sw: R2, ne: 0, se: 0 },
        Side::Bottom => CornerRadius { nw: R2, ne: R2, sw: 0, se: 0 },
    };
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ui.ctx(), |ui| {
            let (r, resp) = ui.allocate_exact_size(rect.size(), Sense::click());
            let hot = resp.hovered();
            let a = if hot { 1.0 } else { 0.6 };
            ui.painter().rect(r, cr, BG2.gamma_multiply(a), Stroke::new(1.0, LINE.gamma_multiply(a)), egui::StrokeKind::Inside);
            theme::icon(icon, 12.0, if hot { TEXT } else { MUTED }).paint_at(ui, egui::Rect::from_center_size(r.center(), egui::vec2(12.0, 12.0)));
            resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
        })
        .inner
}

/// A key as 3.x shows it in text (kbd): small mono letters in a little raised box.
pub fn kbd(ui: &mut Ui, key: &str) {
    let font = FontId::monospace(11.0);
    let g = ui.painter().layout_no_wrap(key.to_string(), font, MUTED);
    let (rect, _) = ui.allocate_exact_size(g.size() + egui::vec2(8.0, 4.0), Sense::hover());
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(4), BG2, Stroke::new(1.0, LINE2), egui::StrokeKind::Inside);
    p.hline(rect.x_range().shrink(1.0), rect.bottom() - 0.5, Stroke::new(1.0, LINE2));
    p.galley(rect.min + egui::vec2(4.0, 2.0), g, MUTED);
}

/// Five stars; answers the star clicked (clicking the photo's own rating clears it, as 3.x).
pub fn stars(ui: &mut Ui, rating: i32, size: f32, interactive: bool) -> Option<i32> {
    let gap = size * 0.25;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(5.0 * size + 4.0 * gap, size), if interactive { Sense::click() } else { Sense::hover() });
    let hover_n = resp.hover_pos().filter(|_| interactive).map(|p| (((p.x - rect.left()) / (size + gap)).floor() as i32 + 1).clamp(1, 5));
    for i in 0..5 {
        let r = egui::Rect::from_min_size(egui::pos2(rect.left() + i as f32 * (size + gap), rect.top()), Vec2::splat(size));
        let lit = (i + 1) <= rating;
        let hov = hover_n == Some(i + 1);
        let c = if lit {
            STAR
        } else if hov {
            Color32::from_rgba_unmultiplied(255, 194, 71, 153)
        } else {
            white(56)
        };
        theme::icon("star", size, c).paint_at(ui, r);
    }
    if resp.clicked() {
        let n = hover_n.unwrap_or(0);
        return Some(if n == rating { 0 } else { n });
    }
    None
}

/// A short message (3.x .cull-toast): --raised, 13 px, near the top of `rect`.
pub fn toast(ui: &Ui, rect: egui::Rect, text: &str, alpha: f32) {
    let font = FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, TEXT.gamma_multiply(alpha));
    let size = galley.size() + egui::vec2(28.0, 16.0);
    let r = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 116.0 + size.y / 2.0), size);
    let p = ui.painter();
    p.add(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha((102.0 * alpha) as u8) }.as_shape(r, CornerRadius::same(R2)));
    p.rect(r, CornerRadius::same(R2), RAISED.gamma_multiply(alpha), Stroke::new(1.0, LINE2.gamma_multiply(alpha)), egui::StrokeKind::Inside);
    p.galley(r.min + egui::vec2(14.0, 8.0), galley, TEXT);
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

/// 12 px muted, as 3.x's `muted small`.
pub fn small(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(MUTED).size(12.0)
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
    ui.painter().rect_filled(rect, CornerRadius::same(2), white(26));
    let mut f = rect;
    f.set_width(rect.width() * frac.clamp(0.0, 1.0));
    ui.painter().rect_filled(f, CornerRadius::same(2), STAR);
}

pub fn shutter(t: f64) -> String {
    if t >= 1.0 {
        let v = (t * 10.0).round() / 10.0;
        format!("{v}s")
    } else {
        format!("1/{}", (1.0 / t).round())
    }
}

/// A card (3.x .card): --panel, a faint edge, 12 px corners, 20 px in.
pub fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(R3))
        .inner_margin(20)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
    ui.add_space(16.0);
}

/// A page's heading (3.x .view-head): a small grey line over the title.
pub fn view_head(ui: &mut Ui, eyebrow: &str, title: &str) {
    ui.label(egui::RichText::new(eyebrow).size(13.0).color(MUTED));
    ui.add_space(4.0);
    ui.label(egui::RichText::new(title).font(theme::semibold(24.0)).color(TEXT));
}

pub const NONE: Color32 = Color32::TRANSPARENT;

// ── Dialogs, fields and status pills (3.x Modal, .search, .field, .status) ──

/// 3.x Modal (ui.jsx): a dimmed backdrop, a --raised box with 16 px corners and
/// a head (18 px title, ×). Fill it with `modal_body` and `modal_foot`. Answers
/// false when it should close (×, Esc, a click outside).
pub fn modal<R>(ctx: &egui::Context, id: &str, title: &str, width: f32, content: impl FnOnce(&mut Ui) -> R) -> (bool, R) {
    let frame = egui::Frame::new()
        .fill(RAISED)
        .stroke(Stroke::new(1.0, LINE2))
        .corner_radius(CornerRadius::same(16))
        .shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(102) });
    let mut closed = false;
    let r = egui::Modal::new(egui::Id::new(("fr-modal", id)))
        .frame(frame)
        .backdrop_color(Color32::from_rgba_unmultiplied(12, 12, 12, 168))
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            egui::Frame::new().inner_margin(egui::Margin { left: 20, right: 14, top: 14, bottom: 6 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(title).font(theme::semibold(18.0)).color(TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_btn(ui, "x", "Close", false, 32.0, 18.0).clicked() {
                            closed = true;
                        }
                    });
                });
            });
            content(ui)
        });
    (!(closed || r.should_close()), r.inner)
}

/// The middle of a `modal` (.modal-body): 20 px either side, 12 px between rows.
pub fn modal_body<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .inner_margin(egui::Margin { left: 20, right: 20, top: 8, bottom: 20 })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            body(ui)
        })
        .inner
}

/// The bottom row of a `modal` (.modal-foot): a rule, then the buttons at the right
/// (add them last first: Save, then Cancel).
pub fn modal_foot<R>(ui: &mut Ui, foot: impl FnOnce(&mut Ui) -> R) -> R {
    let r = ui.max_rect();
    ui.painter().hline(r.x_range(), ui.cursor().top(), Stroke::new(1.0, LINE));
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(20, 12))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            // One button high: all the height left would keep a window from ever getting smaller.
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 36.0), egui::Layout::right_to_left(egui::Align::Center), foot).inner
        })
        .inner
}

/// A text box as 3.x's inputs (.field input): --bg-2, a light edge (brighter when typing in it).
pub fn input(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    input_h(ui, text, hint, width, 36.0)
}

pub fn input_h(ui: &mut Ui, text: &mut String, hint: &str, width: f32, h: f32) -> Response {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, h), Sense::hover());
    let bg = ui.painter().add(egui::Shape::Noop);
    let inner = rect.shrink2(egui::vec2(10.0, 0.0));
    // The theme's least height would push the text of a small box down.
    let least = ui.spacing().interact_size.y;
    ui.spacing_mut().interact_size.y = least.min(h);
    let resp = ui.put(
        inner,
        egui::TextEdit::singleline(text)
            .hint_text(egui::RichText::new(hint).color(FAINT))
            .frame(egui::Frame::NONE)
            .vertical_align(egui::Align::Center)
            .desired_width(inner.width()),
    );
    ui.spacing_mut().interact_size.y = least;
    let border = if resp.has_focus() { white(140) } else if resp.hovered() { white(56) } else { LINE2 };
    ui.painter().set(bg, egui::epaint::RectShape::new(rect, CornerRadius::same(R2), BG2, Stroke::new(1.0, border), egui::StrokeKind::Inside));
    resp
}

/// 3.x .search: 36 px, --panel-2, a magnifier, the text box filling the rest.
pub fn search(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 36.0), Sense::hover());
    let bg = ui.painter().add(egui::Shape::Noop);
    theme::icon("search", 16.0, MUTED).paint_at(ui, egui::Rect::from_center_size(egui::pos2(rect.left() + 20.0, rect.center().y), egui::vec2(16.0, 16.0)));
    let inner = egui::Rect::from_min_max(egui::pos2(rect.left() + 36.0, rect.top()), egui::pos2(rect.right() - 10.0, rect.bottom()));
    let resp = ui.put(
        inner,
        egui::TextEdit::singleline(text)
            .hint_text(egui::RichText::new(hint).color(MUTED))
            .frame(egui::Frame::NONE)
            .vertical_align(egui::Align::Center)
            .desired_width(inner.width()),
    );
    let border = if resp.has_focus() { white(140) } else { LINE };
    ui.painter().set(bg, egui::epaint::RectShape::new(rect, CornerRadius::same(R2), PANEL2, Stroke::new(1.0, border), egui::StrokeKind::Inside));
    resp
}

/// A form field's label (.field > span): 12 px muted.
pub fn field_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(12.0).color(MUTED));
}

/// A level's pill (3.x Status): a round coloured dot with its mark, the text in the level's colour on a tint of it.
pub fn status_pill(ui: &mut Ui, color: Color32, mark: &str, text: &str, small: bool) -> Response {
    let (h, size, dot) = if small { (20.0, 12.0, 16.0) } else { (24.0, 13.0, 16.0) };
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(size), color);
    let w = if text.is_empty() { dot } else { (if small { 2.0 } else { 4.0 }) + dot + 6.0 + g.size().x + if small { 8.0 } else { 10.0 } };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::hover());
    let p = ui.painter();
    if !text.is_empty() {
        p.rect_filled(rect, CornerRadius::same((h / 2.0) as u8), color.gamma_multiply(0.12));
    }
    let c = egui::pos2(rect.left() + if text.is_empty() { dot / 2.0 } else { (if small { 2.0 } else { 4.0 }) + dot / 2.0 }, rect.center().y);
    p.circle_filled(c, dot / 2.0, color);
    p.text(c, Align2::CENTER_CENTER, mark, theme::semibold(10.0), ACCENT_INK);
    if !text.is_empty() {
        p.galley(egui::pos2(c.x + dot / 2.0 + 6.0, rect.center().y - g.size().y / 2.0), g, color);
    }
    resp
}

/// The square behind a gear item's icon (.gear-icon): --panel-2 with a faint inner edge.
pub fn icon_tile(ui: &Ui, rect: egui::Rect, icon: &str, icon_size: f32, radius: u8) {
    ui.painter().rect(rect, CornerRadius::same(radius), PANEL2, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    theme::icon(icon, icon_size, TEXT2).paint_at(ui, egui::Rect::from_center_size(rect.center(), egui::vec2(icon_size, icon_size)));
}

/// Text cut to a width with an ellipsis (CSS text-overflow: ellipsis).
pub fn ellipsize(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(1.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

/// A sideways strip scrolls with the mouse wheel too (3.x filmstrip onWheel): over `rect`,
/// an up/down wheel turns into left/right, for the horizontal ScrollArea drawn next.
pub fn wheel_sideways(ui: &Ui, rect: egui::Rect) {
    if !ui.rect_contains_pointer(rect) {
        return;
    }
    ui.ctx().input_mut(|i| {
        let d = i.smooth_scroll_delta;
        if d.y.abs() > d.x.abs() {
            i.smooth_scroll_delta = egui::vec2(d.y, 0.0);
        }
    });
}
