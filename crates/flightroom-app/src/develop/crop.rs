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
    inside_by(geo, f, 0.5)
}

fn inside_by(geo: &Geometry, f: &Frame, over: f64) -> bool {
    let a = f.angle.to_radians();
    let (c, s) = (a.cos(), a.sin());
    [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].iter().all(|&(u, v)| {
        let x = f.cx + c * u * f.hw - s * v * f.hh;
        let y = f.cy + s * u * f.hw + c * v * f.hh;
        x >= -over && y >= -over && x <= geo.ow + over && y <= geo.oh + over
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

/// How near a corner or an edge a press takes hold of it, in points.
const CORNER_REACH: f32 = 22.0;
const EDGE_REACH: f32 = 12.0;
/// The smallest crop, in points on the stage.
const MIN_SIDE: f64 = 24.0;
/// Rounding, in photo pixels.
const EXACT: f64 = 1e-3;

/// A drag of the photo behind the crop frame, or of one of the frame's handles.
#[derive(Clone)]
pub struct Drag {
    mode: &'static str,
    at: Pos2,
    /// The crop, and how far the photo was moved, at the start.
    from: Frame,
    off: [f64; 2],
    /// The ratio the drag starts from (the photo's own unless set; 0 = free).
    ratio: f64,
    aspect: Option<f64>,
    /// The ratio as it is now (a corner pulled past the diagonal turns it).
    now: f64,
    moved: bool,
}

/// Where the crop's centre is from the middle of the turned photo, in photo pixels on screen axes.
fn centre_in_view(geo: &Geometry, crop: Option<&Crop>) -> [f64; 2] {
    let f = geo.frame(crop);
    let (s, c) = f.angle.to_radians().sin_cos();
    let (dx, dy) = (f.cx - geo.ow / 2.0, f.cy - geo.oh / 2.0);
    [c * dx + s * dy, -s * dx + c * dy]
}

/// What a press here takes hold of: the nearest corner, an edge, or the photo inside the frame.
fn grab_at(bx: Rect, p: Pos2) -> Option<&'static str> {
    let corners = [("tl", bx.left_top()), ("tr", bx.right_top()), ("br", bx.right_bottom()), ("bl", bx.left_bottom())];
    let near = corners.iter().map(|(m, c)| (*m, c.distance(p))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    // A small crop keeps room in its middle for moving the photo; outside it the reach is full.
    let inner = (bx.width().min(bx.height()) / 4.0).max(4.0);
    let within = |reach: f32| if bx.contains(p) { reach.min(inner) } else { reach };
    if near.1 <= within(CORNER_REACH) {
        return Some(near.0);
    }
    let reach = within(EDGE_REACH);
    let (over_x, over_y) = (bx.x_range().contains(p.x), bx.y_range().contains(p.y));
    let edges = [("t", over_x, p.y - bx.top()), ("b", over_x, p.y - bx.bottom()), ("l", over_y, p.x - bx.left()), ("r", over_y, p.x - bx.right())];
    if let Some(e) = edges.iter().filter(|e| e.1 && e.2.abs() <= reach).min_by(|a, b| a.2.abs().total_cmp(&b.2.abs())) {
        return Some(e.0);
    }
    bx.contains(p).then_some("move")
}

/// The frame with its centre moved by (dx, dy) along its own axes, stopped at the photo's
/// edges but still sliding along them.
fn slid(geo: &Geometry, f: &Frame, dx: f64, dy: f64) -> Frame {
    let (s, c) = f.angle.to_radians().sin_cos();
    let ex = c.abs() * f.hw + s.abs() * f.hh;
    let ey = s.abs() * f.hw + c.abs() * f.hh;
    let keep = |x: f64, e: f64, size: f64| if e * 2.0 >= size { size / 2.0 } else { x.clamp(e, size - e) };
    Frame { cx: keep(f.cx + c * dx - s * dy, ex, geo.ow), cy: keep(f.cy + s * dx + c * dy, ey, geo.oh), ..*f }
}

/// A frame a drag can start from: right inside the photo (a crop from elsewhere can reach a little past it).
fn drag_from(geo: &Geometry, f: &Frame) -> Frame {
    let mut g = if inside(geo, f) { *f } else { fit_inside(geo, *f) };
    for _ in 0..100 {
        g = slid(geo, &g, 0.0, 0.0);
        if inside_by(geo, &g, EXACT) {
            break;
        }
        g.hw *= 0.9999;
        g.hh *= 0.9999;
    }
    g
}

/// A frame of this size whose side or corner opposite the handle stays where `f` has it.
fn anchored(f: &Frame, mode: &str, w: f64, h: f64) -> Frame {
    let (s, c) = f.angle.to_radians().sin_cos();
    let mx = (w / 2.0 - f.hw) * if mode.contains('l') { -1.0 } else { 1.0 };
    let my = (h / 2.0 - f.hh) * if mode.contains('t') { -1.0 } else { 1.0 };
    Frame { cx: f.cx + c * mx - s * my, cy: f.cy + s * mx + c * my, hw: w / 2.0, hh: h / 2.0, angle: f.angle }
}

/// The furthest a size can go from `a` (inside the photo) towards `b` and stay inside.
fn furthest(geo: &Geometry, f: &Frame, mode: &str, a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let at = |t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    let fits = |(w, h): (f64, f64)| inside_by(geo, &anchored(f, mode, w, h), EXACT);
    if fits(b) {
        return b;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..32 {
        let t = (lo + hi) / 2.0;
        if fits(at(t)) {
            lo = t;
        } else {
            hi = t;
        }
    }
    at(lo)
}

/// A handle dragged by `d` photo pixels along the frame's axes, from `f`. `cur`: the crop as
/// it is now; `ratio`: 0 when free; `now`: the locked ratio as turned so far. At the photo's
/// edge the frame stops there and goes on following the pointer along it.
#[allow(clippy::too_many_arguments)]
fn sized(geo: &Geometry, f: &Frame, cur: &Frame, mode: &str, d: [f64; 2], ratio: f64, now: &mut f64, min: f64) -> Frame {
    let (w0, h0) = (2.0 * f.hw, 2.0 * f.hh);
    let min = min.min(w0).min(h0);
    let w = w0 + if mode.contains('l') { -d[0] } else if mode.contains('r') { d[0] } else { 0.0 };
    let h = h0 + if mode.contains('t') { -d[1] } else if mode.contains('b') { d[1] } else { 0.0 };
    let (w, h) = (w.max(min), h.max(min));
    if ratio == 0.0 {
        let a = (2.0 * cur.hw, 2.0 * cur.hh);
        let a = if inside_by(geo, &anchored(f, mode, a.0, a.1), EXACT) { a } else { (min, min) };
        let (w, _) = furthest(geo, f, mode, a, (w, a.1));
        let (w, h) = furthest(geo, f, mode, (w, a.1), (w, h));
        return anchored(f, mode, w, h);
    }
    let corner = mode.len() == 2;
    // Like Lightroom: a corner pulled past the diagonal turns a locked ratio between landscape
    // and portrait. Well past it, so it doesn't flicker between the two on the way.
    if corner && (ratio - 1.0).abs() > 1e-3 && (if *now < 1.0 { w > h * 1.15 } else { h > w * 1.15 }) {
        *now = 1.0 / *now;
    }
    let r = *now;
    let w = match mode {
        "t" | "b" => h * r,
        "l" | "r" => w,
        // The size on the ratio nearest the pointer.
        _ => (w * r + h) / (r * r + 1.0) * r,
    };
    let least = min.max(min * r);
    let (w, h) = furthest(geo, f, mode, (least, least / r), (w.max(least), w.max(least) / r));
    anchored(f, mode, w, h)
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
        self.crop_off = [0.0; 2];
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

    /// Works the crop frame on the stage: a drag inside it moves the photo behind it (the
    /// frame stays put, as in Lightroom), a corner or an edge sizes it. `k`: screen points per
    /// photo pixel of the view `v` (the whole photo turned), centred on `rect` plus `crop_off`.
    /// True while in use.
    pub(super) fn crop_input(&mut self, ui: &Ui, rect: Rect, geo: &Geometry, v: &Frame, k: f64) -> bool {
        let Some(o) = &self.open else { return false };
        let crop = o.s.crop;
        let f = geo.frame(crop.as_ref());
        let at = centre_in_view(geo, crop.as_ref());
        let ctr = rect.center() + egui::vec2(((at[0] + self.crop_off[0]) * k) as f32, ((at[1] + self.crop_off[1]) * k) as f32);
        let bx = Rect::from_center_size(ctr, egui::vec2((2.0 * f.hw * k) as f32, (2.0 * f.hh * k) as f32));

        #[cfg(test)]
        {
            self.crop_box = Some(bx);
        }
        // One area for all of it: what a press takes hold of is decided once and held until
        // the button is let go, wherever the pointer and the frame go meanwhile.
        let r = ui.interact(rect, ui.scope_id().with("crop"), Sense::drag());
        let (down, origin, pointer) = ui.input(|i| (i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.interact_pos()));
        let hover = r.hover_pos().and_then(|p| grab_at(bx, p));
        if self.crop_drag.is_none() && r.drag_started_by(egui::PointerButton::Primary) {
            if let Some((mode, at)) = origin.and_then(|p| Some((grab_at(bx, p)?, p))) {
                let aspect = crop.and_then(|c| c.aspect);
                let ratio = aspect.unwrap_or(geo.ow / geo.oh);
                let from = drag_from(geo, &f);
                self.crop_drag = Some(Drag { mode, at, from, off: self.crop_off, ratio, aspect, now: ratio, moved: false });
            }
        }
        if let Some(m) = self.crop_drag.as_ref().map(|d| d.mode).or(hover) {
            ui.ctx().set_cursor_icon(cursor(m));
        }
        if let (Some(mut d), Some(p)) = (self.crop_drag.clone(), pointer) {
            let by = [(p.x - d.at.x) as f64 / k, (p.y - d.at.y) as f64 / k];
            if d.moved || by != [0.0, 0.0] {
                let next = if d.mode == "move" {
                    slid(geo, &d.from, -by[0], -by[1])
                } else {
                    sized(geo, &d.from, &f, d.mode, by, d.ratio, &mut d.now, MIN_SIDE / k)
                };
                let c = geo.to_crop(&next, if d.now != d.ratio { Some(d.now) } else { d.aspect });
                d.moved = true;
                // The picture on the stage is the whole photo: it needs no drawing again
                // until the drag is over, only to be put in another place.
                let dirty = self.dirty;
                self.change(move |s| s.crop = Some(c), false);
                self.dirty = dirty;
                if d.mode == "move" {
                    let (was, now) = (centre_in_view(geo, Some(&geo.to_crop(&d.from, None))), centre_in_view(geo, Some(&c)));
                    self.crop_off = [d.off[0] + was[0] - now[0], d.off[1] + was[1] - now[1]];
                }
                self.crop_drag = Some(d);
            }
        }
        if !down && self.crop_drag.take().is_some_and(|d| d.moved) {
            self.change(|_| {}, true);
        }
        // A frame that ends up past the stage's edge (sized there, a new ratio, a smaller
        // window) comes back into view, the photo with it.
        if !ui.input(|i| i.pointer.any_down()) {
            let crop = self.open.as_ref().and_then(|o| o.s.crop);
            let (f, at) = (geo.frame(crop.as_ref()), centre_in_view(geo, crop.as_ref()));
            let ease = 1.0 - (-14.0 * ui.input(|i| i.stable_dt).min(0.05) as f64).exp();
            for (i, (stage, whole, half)) in [(rect.width(), v.hw, f.hw), (rect.height(), v.hh, f.hh)].into_iter().enumerate() {
                let stage = stage as f64 / 2.0 / k;
                let reach = ((stage - 28.0 / k).max(whole.min(stage)) - half).max(0.0);
                let c = at[i] + self.crop_off[i];
                let left = c.clamp(-reach, reach) - c;
                if left.abs() * k > 0.5 {
                    self.crop_off[i] += left * ease;
                    ui.ctx().request_repaint();
                } else {
                    self.crop_off[i] += left;
                }
            }
        }
        hover.is_some() || self.crop_drag.is_some()
    }

    /// The crop frame drawn over the photo (its middle at `mid`), from the settings as they are now.
    pub(super) fn crop_paint(&self, ui: &Ui, rect: Rect, mid: Pos2, geo: &Geometry, v: &Frame, k: f64, overlay: &str) {
        let Some(o) = &self.open else { return };
        let f = geo.frame(o.s.crop.as_ref());
        let a = v.angle.to_radians();
        let (c, s) = (a.cos(), a.sin());
        let (w2, h2) = (mid.x as f64, mid.y as f64);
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
                    // The photo turns behind the frame, which stays where it is.
                    let (was, now) = (centre_in_view(&geo, crop.as_ref()), centre_in_view(&geo, Some(&c)));
                    self.crop_off = [self.crop_off[0] + was[0] - now[0], self.crop_off[1] + was[1] - now[1]];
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

#[cfg(test)]
mod tests {
    use super::*;

    fn geo() -> Geometry {
        Geometry::new(6000.0, 4000.0, 1, None)
    }
    fn frame(cx: f64, cy: f64, hw: f64, hh: f64, angle: f64) -> Frame {
        Frame { cx, cy, hw, hh, angle }
    }

    #[test]
    fn the_photo_stops_at_its_edge_and_slides_along_it() {
        let f = slid(&geo(), &frame(3000.0, 2000.0, 1000.0, 800.0, 0.0), 9000.0, 300.0);
        assert_eq!((f.cx, f.cy), (5000.0, 2300.0));
        let f = slid(&geo(), &frame(3000.0, 2000.0, 1000.0, 800.0, 12.0), -9000.0, 40.0);
        assert!(inside(&geo(), &f) && f.cx < 1500.0, "{f:?}");
    }

    #[test]
    fn a_free_corner_past_one_edge_still_follows_the_other_way() {
        let f = frame(4500.0, 2000.0, 1000.0, 1000.0, 0.0);
        let n = sized(&geo(), &f, &f, "br", [2000.0, 500.0], 0.0, &mut 0.0, 100.0);
        assert!((n.cx + n.hw - 6000.0).abs() < 1.0 && (n.cy + n.hh - 3500.0).abs() < 1.0, "{n:?}");
        // The opposite corner hasn't moved.
        assert!((n.cx - n.hw - 3500.0).abs() < 1e-6 && (n.cy - n.hh - 1000.0).abs() < 1e-6, "{n:?}");
    }

    #[test]
    fn a_locked_corner_keeps_its_ratio_up_to_the_edge() {
        for angle in [0.0, 7.0] {
            let f = frame(3000.0, 2000.0, 900.0, 600.0, angle);
            let n = sized(&geo(), &f, &f, "tr", [9000.0, -6000.0], 1.5, &mut 1.5, 100.0);
            assert!(inside_by(&geo(), &n, 0.01) && (n.hw / n.hh - 1.5).abs() < 1e-9 && n.hw > 1200.0, "{n:?}");
            // Up and down moves a corner too, not only sideways.
            let n = sized(&geo(), &f, &f, "br", [0.0, 100.0], 1.5, &mut 1.5, 100.0);
            assert!(n.hh > f.hh, "{n:?}");
        }
    }

    #[test]
    fn a_crop_from_elsewhere_can_be_sized() {
        // Over the edge by less than a pixel, as other apps round.
        for angle in [0.0, 3.0] {
            let f = geo().frame(Some(&with_angle(&geo(), None, angle)));
            let f = drag_from(&geo(), &Frame { cx: f.cx + 0.4, hw: f.hw + 0.3, ..f });
            let n = sized(&geo(), &f, &f, "br", [-600.0, -400.0], 1.5, &mut 1.5, 100.0);
            assert!((n.hw - f.hw + 300.0).abs() < 2.0, "{f:?} {n:?}");
        }
    }

    #[test]
    fn the_ratio_turns_once_not_back_and_forth() {
        let f = frame(3000.0, 2000.0, 900.0, 600.0, 0.0);
        let (mut now, mut turns) = (1.5, 0);
        for i in 0..400 {
            let was = now;
            // In from the right, trembling by a few pixels.
            let _ = sized(&geo(), &f, &f, "br", [-3.0 * i as f64 + (i % 3) as f64 * 8.0, 0.0], 1.5, &mut now, 100.0);
            turns += (was != now) as i32;
        }
        assert_eq!((turns, now), (1, 1.0 / 1.5));
    }

    #[test]
    fn a_press_near_a_corner_takes_the_corner() {
        let bx = Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(700.0, 500.0));
        assert_eq!(grab_at(bx, Pos2::new(88.0, 90.0)), Some("tl"));
        assert_eq!(grab_at(bx, Pos2::new(714.0, 512.0)), Some("br"));
        assert_eq!(grab_at(bx, Pos2::new(250.0, 95.0)), Some("t"));
        assert_eq!(grab_at(bx, Pos2::new(400.0, 300.0)), Some("move"));
        assert_eq!(grab_at(bx, Pos2::new(40.0, 300.0)), None);
        // A tiny crop can still be moved.
        let bx = Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(130.0, 130.0));
        assert_eq!(grab_at(bx, Pos2::new(115.0, 115.0)), Some("move"));
    }
}
