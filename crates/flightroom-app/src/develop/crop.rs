//! 3.x's Crop & Straighten (develop.jsx inside, fitInside, cropTools,
//! CropOverlay, CropPanel): while cropping the whole photo shows, turned by the
//! straighten angle, with the crop frame on top; the tool sits at the top of the
//! right panel.

use super::rpanel::{dd, dev_line};
use super::*;
use egui::{Pos2, Rect};
use flightroom_engine::params::Crop;
use flightroom_engine::render::{constrained_crop, Frame, Geometry};

/// Value, label and ratio (width / height; None: the photo's own, 0: free).
pub const CROP_ASPECTS: [(&str, &str, Option<f64>); 10] = [
    ("orig", "Original", None),
    ("free", "Custom", Some(0.0)),
    ("1:1", "1 x 1", Some(1.0)),
    ("4:5", "4 x 5 / 8 x 10", Some(4.0 / 5.0)),
    ("8.5:11", "8.5 x 11", Some(8.5 / 11.0)),
    ("5:7", "5 x 7", Some(5.0 / 7.0)),
    ("2:3", "2 x 3 / 4 x 6", Some(2.0 / 3.0)),
    ("4:3", "4 x 3", Some(3.0 / 4.0)),
    ("16:9", "16 x 9", Some(9.0 / 16.0)),
    ("16:10", "16 x 10", Some(10.0 / 16.0)),
];
const OVERLAYS: [(&str, &str); 3] = [("always", "Always"), ("auto", "Auto"), ("never", "Never")];
const HANDLES: [&str; 8] = ["tl", "t", "tr", "r", "br", "b", "bl", "l"];

/// Is a crop frame (oriented px) inside the photo?
pub fn inside(geo: &Geometry, f: &Frame) -> bool {
    let a = f.angle.to_radians();
    let (c, s) = (a.cos(), a.sin());
    [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].iter().all(|&(u, v)| {
        let x = f.cx + c * u * f.hw - s * v * f.hh;
        let y = f.cy + s * u * f.hw + c * v * f.hh;
        x >= -0.5 && y >= -0.5 && x <= geo.ow + 0.5 && y <= geo.oh + 0.5
    })
}

/// Shrinks a frame around its centre until it fits.
pub fn fit_inside(geo: &Geometry, f: Frame) -> Frame {
    let mut g = f;
    for _ in 0..40 {
        if inside(geo, &g) {
            break;
        }
        g.hw *= 0.97;
        g.hh *= 0.97;
    }
    if !inside(geo, &g) {
        g.cx = geo.ow / 2.0;
        g.cy = geo.oh / 2.0;
    }
    for _ in 0..60 {
        if inside(geo, &g) {
            break;
        }
        g.hw *= 0.97;
        g.hh *= 0.97;
    }
    g
}

/// The stage while cropping: the whole photo, turned by the crop's angle.
pub fn whole_view(geo: &Geometry, crop: Option<&Crop>) -> Frame {
    let angle = crop.map_or(0.0, |c| c.angle);
    let a = angle.to_radians();
    let (c, si) = (a.cos().abs(), a.sin().abs());
    Frame { cx: geo.ow / 2.0, cy: geo.oh / 2.0, hw: geo.ow / 2.0 * c + geo.oh / 2.0 * si, hh: geo.ow / 2.0 * si + geo.oh / 2.0 * c, angle }
}

fn aspect_of(crop: Option<&Crop>) -> Option<f64> {
    crop.and_then(|c| c.aspect)
}

/// A new straighten angle, the crop kept inside the photo.
pub fn with_angle(geo: &Geometry, crop: Option<&Crop>, angle: f64) -> Crop {
    let f = geo.frame(crop);
    geo.to_crop(&fit_inside(geo, Frame { angle, ..f }), aspect_of(crop))
}

/// A new aspect (None: the photo's own, Some(0): free), about the crop's centre.
pub fn with_aspect(geo: &Geometry, crop: Option<&Crop>, ratio: Option<f64>) -> Crop {
    let f = geo.frame(crop);
    match ratio {
        None => geo.to_crop(&fit_inside(geo, Frame { hh: f.hw / (geo.ow / geo.oh), ..f }), None),
        Some(r) if r == 0.0 => geo.to_crop(&f, Some(0.0)),
        Some(r) => {
            let r = if f.hw >= f.hh { r.max(1.0 / r) } else { r.min(1.0 / r) };
            geo.to_crop(&fit_inside(geo, Frame { hh: f.hw / r, ..f }), Some(r))
        }
    }
}

/// X: landscape <-> portrait about the centre, kept inside the photo (a free crop turns as it is).
pub fn flipped(geo: &Geometry, crop: Option<&Crop>) -> Crop {
    let f = geo.frame(crop);
    let aspect = aspect_of(crop);
    let r = match aspect {
        Some(a) if a == 0.0 => f.hh / f.hw,
        Some(a) => 1.0 / a,
        None => 1.0 / (geo.ow / geo.oh),
    };
    let area = f.hw * f.hh;
    let hw = (area * r).sqrt();
    let hh = hw / r;
    geo.to_crop(&fit_inside(geo, Frame { hw, hh, ..f }), Some(if aspect == Some(0.0) { 0.0 } else { r }))
}

/// A drag of the crop frame or one of its handles (3.x CropOverlay's drag).
#[derive(Clone)]
pub struct Drag {
    mode: &'static str,
    at: Pos2,
    bx: Rect,
    /// The ratio the drag starts from (the photo's own unless set; 0 = free).
    ratio: f64,
    aspect: Option<f64>,
    flipped: Option<f64>,
    moved: bool,
}

fn cursor(mode: &str) -> egui::CursorIcon {
    use egui::CursorIcon::*;
    match mode {
        "tl" | "br" => ResizeNwSe,
        "tr" | "bl" => ResizeNeSw,
        "t" | "b" => ResizeVertical,
        "l" | "r" => ResizeHorizontal,
        _ => Move,
    }
}

impl Develop {
    /// R: in and out of Crop & straighten. Cropping shows the panel and puts masks away.
    pub(super) fn toggle_crop(&mut self, sh: &mut Shared) {
        if self.open.is_none() || self.rt.on {
            return;
        }
        self.crop_mode = !self.crop_mode;
        self.crop_drag = None;
        if self.crop_mode {
            self.mk.sel = None;
            self.zoom = None;
            if !sh.cfg.panel {
                sh.cfg.panel = true;
                sh.cfg.save();
            }
        }
        self.dirty = true;
    }

    pub(super) fn geometry(&self) -> Option<Geometry> {
        let o = self.open.as_ref()?;
        Some(Geometry::new(o.sensor[0], o.sensor[1], o.orientation, o.lens.clone()))
    }

    /// Sets the crop (one undo step).
    pub(super) fn set_crop(&mut self, c: Option<Crop>) {
        self.change(move |s| s.crop = c, true);
    }

    /// The crop frame on the stage: the shade outside it, the frame with its
    /// thirds and its eight handles. `k`: screen points per oriented pixel of the
    /// view `v` (the whole photo turned), centred on `rect`. True while in use.
    pub(super) fn crop_overlay(&mut self, ui: &Ui, rect: Rect, geo: &Geometry, v: &Frame, k: f64, overlay: &str) -> bool {
        let Some(o) = &self.open else { return false };
        let crop = o.s.crop;
        let f = geo.frame(crop.as_ref());
        let a = v.angle.to_radians();
        let (c, s) = (a.cos(), a.sin());
        let (w2, h2) = (rect.center().x as f64, rect.center().y as f64);
        let to_screen = |x: f64, y: f64| {
            let (dx, dy) = (x - v.cx, y - v.cy);
            Pos2::new(((c * dx + s * dy) * k + w2) as f32, ((-s * dx + c * dy) * k + h2) as f32)
        };
        let from_screen = |p: Pos2| {
            let (dx, dy) = ((p.x as f64 - w2) / k, (p.y as f64 - h2) / k);
            (v.cx + c * dx - s * dy, v.cy + s * dx + c * dy)
        };
        let ctr = to_screen(f.cx, f.cy);
        let bx = Rect::from_center_size(ctr, egui::vec2((2.0 * f.hw * k) as f32, (2.0 * f.hh * k) as f32));

        // The frame moves; its handles size it (the handles on top).
        let id = ui.scope_id().with("crop");
        let body = ui.interact(bx, id.with("box"), Sense::drag());
        let mut used: Option<(&'static str, egui::Response)> = None;
        if body.hovered() || body.dragged() || body.drag_started() || body.drag_stopped() {
            used = Some(("move", body.clone()));
        }
        let corner_at = |h: &str| -> Pos2 {
            let x = if h.contains('l') { bx.left() } else if h.contains('r') { bx.right() } else { bx.center().x };
            let y = if h.contains('t') { bx.top() } else if h.contains('b') { bx.bottom() } else { bx.center().y };
            Pos2::new(x, y)
        };
        for h in HANDLES {
            let r = ui.interact(Rect::from_center_size(corner_at(h), egui::vec2(16.0, 16.0)), id.with(h), Sense::drag());
            if r.hovered() || r.dragged() || r.drag_started() || r.drag_stopped() {
                used = Some((h, r));
            }
        }
        if let Some(d) = &self.crop_drag {
            ui.ctx().set_cursor_icon(cursor(d.mode));
        } else if let Some((m, _)) = &used {
            ui.ctx().set_cursor_icon(cursor(m));
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        if let Some((mode, r)) = &used {
            if r.drag_started() {
                let aspect = crop.and_then(|c| c.aspect);
                let ratio = match aspect {
                    Some(a) => a,
                    None => geo.ow / geo.oh,
                };
                let at = ui.input(|i| i.pointer.press_origin()).or(pointer).unwrap_or(bx.center());
                self.crop_drag = Some(Drag { mode, at, bx, ratio, aspect, flipped: None, moved: false });
            }
        }
        let released = used.as_ref().is_some_and(|(_, r)| r.drag_stopped()) || (self.crop_drag.is_some() && !ui.input(|i| i.pointer.any_down()));
        if let (Some(d), Some(p)) = (self.crop_drag.as_mut(), pointer) {
            let (dx, dy) = (p.x - d.at.x, p.y - d.at.y);
            let (mut left, mut top, mut width, mut height) = (d.bx.left(), d.bx.top(), d.bx.width(), d.bx.height());
            let mut ok = true;
            if d.mode == "move" {
                left += dx;
                top += dy;
            } else {
                if d.mode.contains('l') {
                    left += dx;
                    width -= dx;
                }
                if d.mode.contains('r') {
                    width += dx;
                }
                if d.mode.contains('t') {
                    top += dy;
                    height -= dy;
                }
                if d.mode.contains('b') {
                    height += dy;
                }
                if width < 24.0 || height < 24.0 {
                    ok = false;
                }
                let mut ratio = d.ratio as f32;
                let corner = d.mode.len() == 2;
                // Like Lightroom: a corner pulled past the diagonal turns a locked
                // ratio between landscape and portrait.
                if ratio != 0.0 && corner && (ratio - 1.0).abs() > 1e-3 && (height > width) != (ratio < 1.0) {
                    ratio = 1.0 / ratio;
                }
                if ratio != 0.0 {
                    // Keep the ratio from the side the pointer leads, anchored on the opposite side.
                    if d.mode == "t" || d.mode == "b" || (corner && ratio < 1.0) {
                        width = height * ratio;
                    } else {
                        height = width / ratio;
                    }
                    if d.mode.contains('l') {
                        left = d.bx.left() + d.bx.width() - width;
                    }
                    if d.mode.contains('t') {
                        top = d.bx.top() + d.bx.height() - height;
                    }
                }
                d.flipped = if (ratio as f64 - d.ratio).abs() > 1e-9 { Some(ratio as f64) } else { None };
            }
            if ok && (dx != 0.0 || dy != 0.0) {
                let (ncx, ncy) = from_screen(Pos2::new(left + width / 2.0, top + height / 2.0));
                let next = Frame { cx: ncx, cy: ncy, hw: width as f64 / 2.0 / k, hh: height as f64 / 2.0 / k, angle: f.angle };
                if inside(geo, &next) {
                    let c = geo.to_crop(&next, d.flipped.or(d.aspect));
                    d.moved = true;
                    self.change(move |s| s.crop = Some(c), false);
                }
            }
        }
        if released {
            if self.crop_drag.take().is_some_and(|d| d.moved) {
                self.change(|_| {}, true);
            }
        }

        used.is_some() || self.crop_drag.is_some()
    }

    /// The crop frame drawn over the photo, from the settings as they are now.
    pub(super) fn crop_paint(&self, ui: &Ui, rect: Rect, geo: &Geometry, v: &Frame, k: f64, overlay: &str) {
        let Some(o) = &self.open else { return };
        let f = geo.frame(o.s.crop.as_ref());
        let a = v.angle.to_radians();
        let (c, s) = (a.cos(), a.sin());
        let (w2, h2) = (rect.center().x as f64, rect.center().y as f64);
        let (dx, dy) = (f.cx - v.cx, f.cy - v.cy);
        let ctr = Pos2::new(((c * dx + s * dy) * k + w2) as f32, ((-s * dx + c * dy) * k + h2) as f32);
        let bx = Rect::from_center_size(ctr, egui::vec2((2.0 * f.hw * k) as f32, (2.0 * f.hh * k) as f32));
        let p = ui.painter_at(rect);
        let shade = egui::Color32::from_black_alpha(140);
        p.rect_filled(Rect::from_min_max(rect.min, Pos2::new(rect.right(), bx.top())), 0.0, shade);
        p.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), bx.bottom()), rect.max), 0.0, shade);
        p.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), bx.top()), Pos2::new(bx.left(), bx.bottom())), 0.0, shade);
        p.rect_filled(Rect::from_min_max(Pos2::new(bx.right(), bx.top()), Pos2::new(rect.right(), bx.bottom())), 0.0, shade);
        if overlay == "always" || (overlay == "auto" && self.crop_drag.is_some()) {
            let line = Stroke::new(1.0, egui::Color32::from_white_alpha(89));
            for t in [1.0 / 3.0, 2.0 / 3.0] {
                p.vline(bx.left() + bx.width() * t, bx.y_range(), line);
                p.hline(bx.x_range(), bx.top() + bx.height() * t, line);
            }
        }
        p.rect_stroke(bx, 0.0, Stroke::new(1.0, egui::Color32::from_black_alpha(102)), egui::StrokeKind::Outside);
        p.rect_stroke(bx.shrink(1.0).expand(1.0), 0.0, Stroke::new(1.0, egui::Color32::from_white_alpha(230)), egui::StrokeKind::Inside);
        for h in HANDLES {
            let x = if h.contains('l') { bx.left() } else if h.contains('r') { bx.right() } else { bx.center().x };
            let y = if h.contains('t') { bx.top() } else if h.contains('b') { bx.bottom() } else { bx.center().y };
            let r = Rect::from_center_size(Pos2::new(x, y), egui::vec2(16.0, 16.0));
            p.rect(r, CornerRadius::same(3), egui::Color32::from_black_alpha(89), Stroke::new(2.0, egui::Color32::WHITE), egui::StrokeKind::Inside);
        }
    }

    /// CropPanel: Lightroom's Crop & Straighten, at the top of the panel while cropping.
    pub(super) fn crop_panel(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let (Some(o), Some(geo)) = (self.open.as_ref(), self.geometry()) else { return };
        let crop = o.s.crop;
        let constrain = o.s.constrain_crop;
        let f = geo.frame(crop.as_ref());
        let aspect = crop.and_then(|c| c.aspect);
        let both = |r: f64| r.max(1.0 / r);
        let current = match aspect {
            None => "orig",
            Some(a) if a == 0.0 => "free",
            Some(a) => CROP_ASPECTS.iter().find(|x| x.2.is_some_and(|r| r != 0.0 && (both(r) - both(a)).abs() < 1e-3)).map_or("free", |x| x.0),
        };
        let locked = aspect != Some(0.0);
        let mut overlay = sh.cfg.crop_overlay.clone();
        let mut next: Option<Option<Crop>> = None;
        let mut constrain_to: Option<bool> = None;
        let mut close = false;
        egui::Frame::new()
            .fill(egui::Color32::from_white_alpha(9))
            .stroke(Stroke::new(1.0, LINE2))
            .corner_radius(CornerRadius::same(R))
            .inner_margin(egui::Margin { left: 10, right: 10, top: 0, bottom: 8 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                let (hr, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::hover());
                ui.painter().text(egui::pos2(hr.left() + 2.0, hr.center().y), Align2::LEFT_CENTER, "Crop & straighten", theme::semibold(13.0), TEXT);
                dev_line(ui, "Aspect", |ui| {
                    let tip = if locked { "Aspect locked: click to crop freely" } else { "Lock the aspect" };
                    if widgets::icon_btn(ui, if locked { "lock" } else { "unlock" }, tip, locked, 26.0, 14.0).clicked() {
                        next = Some(Some(geo.to_crop(&f, if locked { Some(0.0) } else { Some(f.hw / f.hh) })));
                    }
                    let label = CROP_ASPECTS.iter().find(|x| x.0 == current).map_or("Custom", |x| x.1);
                    dd("crop-aspect", label).show_ui(ui, |ui| {
                        for (k, l, r) in CROP_ASPECTS {
                            if widgets::Item::new(l).checked(k == current).show(ui) {
                                next = Some(Some(with_aspect(&geo, crop.as_ref(), r)));
                            }
                        }
                    });
                });
                if let Some(Change { value, done }) = panels::slider(ui, "crop-angle", "Angle", f.angle, -45.0, 45.0, 0.0, 0.01, 2, false, true) {
                    let c = with_angle(&geo, crop.as_ref(), value);
                    self.change(move |s| s.crop = Some(c), done);
                }
                let mut on = constrain;
                if widgets::check(ui, &mut on, "Constrain to image").changed() || on != constrain {
                    constrain_to = Some(on);
                }
                dev_line(ui, "Tool overlay", |ui| {
                    let label = OVERLAYS.iter().find(|x| x.0 == overlay).map_or("Always", |x| x.1);
                    dd("crop-overlay", label).show_ui(ui, |ui| {
                        for (k, l) in OVERLAYS {
                            if widgets::Item::new(l).checked(k == overlay).show(ui) {
                                overlay = k.to_string();
                            }
                        }
                    });
                });
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if widgets::btn(ui, None, "Close", widgets::Kind::Normal, true).on_hover_text("Enter").clicked() {
                        close = true;
                    }
                    if ui.add_enabled_ui(crop.is_some(), |ui| widgets::btn(ui, None, "Reset", widgets::Kind::Ghost, true)).inner.clicked() {
                        next = Some(None);
                    }
                });
            });
        ui.add_space(6.0);
        if overlay != sh.cfg.crop_overlay {
            sh.cfg.crop_overlay = overlay;
            sh.cfg.save();
        }
        if let Some(c) = next {
            self.set_crop(c);
        }
        if let Some(on) = constrain_to {
            self.set_constrain(on);
        }
        if close {
            self.crop_mode = false;
            self.dirty = true;
        }
    }

    /// Constrain crop (to image): the crop follows Transform so no empty corners show.
    pub(super) fn set_constrain(&mut self, on: bool) {
        let Some(geo) = self.geometry() else { return };
        self.change(
            move |s| {
                s.constrain_crop = on;
                if on {
                    s.crop = constrained_crop(&geo, s);
                }
            },
            true,
        );
    }

    /// After a Transform change: the crop kept inside when Constrain crop is on (3.x set()).
    pub(super) fn keep_constrained(s: &mut Settings, geo: &Geometry, key: &str) {
        const TRANSFORM_KEYS: [&str; 9] = ["perspVertical", "perspHorizontal", "perspRotate", "perspAspect", "perspScale", "perspX", "perspY", "distortion", "lensProfile"];
        if s.constrain_crop && TRANSFORM_KEYS.contains(&key) {
            s.crop = constrained_crop(geo, s);
        }
    }
}
