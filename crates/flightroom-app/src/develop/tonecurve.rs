//! The Tone curve and Color grading sections as 3.x draws them (develop.jsx
//! IconTabs, ToneCurve, ColorGrading, Wheel; curve.jsx CurveEditor).

use super::panels::SECTIONS;
use super::rpanel::{dd, dev_line};
use super::*;
use egui::epaint::{CubicBezierShape, PathStroke};
use egui::{Color32, Pos2, Rect};
use flightroom_engine::luts;

/// Lightroom's point curve presets (3.x CURVE_PRESETS).
const CURVE_PRESETS: [(&str, &[[f64; 2]]); 3] = [
    ("Linear", &[[0.0, 0.0], [255.0, 255.0]]),
    ("Medium Contrast", &[[0.0, 0.0], [32.0, 22.0], [64.0, 56.0], [128.0, 128.0], [192.0, 196.0], [255.0, 255.0]]),
    ("Strong Contrast", &[[0.0, 0.0], [32.0, 16.0], [64.0, 50.0], [128.0, 128.0], [192.0, 202.0], [255.0, 255.0]]),
];
const PARAMETRIC: [(&str, f64); 7] =
    [("pShadows", 0.0), ("pDarks", 0.0), ("pLights", 0.0), ("pHighlights", 0.0), ("pSplitS", 25.0), ("pSplitM", 50.0), ("pSplitH", 75.0)];

#[derive(Clone, Copy)]
pub(super) enum Ico {
    Parametric,
    Point,
    Red,
    Green,
    Blue,
    ThreeWay,
    Shadows,
    Midtones,
    Highlights,
    Global,
}

/// Tabs: (key, icon, title); None = a divider.
type Tab<'a> = Option<(&'a str, Ico, &'a str)>;

const CURVE_MODES: [Tab; 6] = [
    Some(("parametric", Ico::Parametric, "Parametric curve")),
    Some(("curve", Ico::Point, "Point curve")),
    None,
    Some(("curveR", Ico::Red, "Red channel")),
    Some(("curveG", Ico::Green, "Green channel")),
    Some(("curveB", Ico::Blue, "Blue channel")),
];
const GRADE_VIEWS: [Tab; 7] = [
    Some(("3way", Ico::ThreeWay, "3-Way")),
    None,
    Some(("gShadow", Ico::Shadows, "Shadows")),
    Some(("gMid", Ico::Midtones, "Midtones")),
    Some(("gHigh", Ico::Highlights, "Highlights")),
    None,
    Some(("gGlobal", Ico::Global, "Global")),
];
const WHEELS: [(&str, &str); 4] = [("gMid", "Midtones"), ("gShadow", "Shadows"), ("gHigh", "Highlights"), ("gGlobal", "Global")];

const LIGHT: Color32 = Color32::from_rgb(0xeb, 0xeb, 0xeb);

/// One of the tab icons (TAB_ICONS), drawn in a 20 x 20 box scaled into `r`; `a` = opacity.
fn paint_icon(p: &egui::Painter, r: Rect, ico: Ico, a: f32) {
    let k = r.width() / 20.0;
    let at = |x: f32, y: f32| egui::pos2(r.left() + x * k, r.top() + y * k);
    let c = |c: Color32| c.gamma_multiply(a);
    let curve = |pts: [Pos2; 4], w: f32, col: Color32| {
        p.add(CubicBezierShape::from_points_stroke(pts, false, Color32::TRANSPARENT, PathStroke::new(w * k, col)));
    };
    match ico {
        Ico::Parametric => {
            curve([at(3.0, 16.0), at(7.0, 16.0), at(7.0, 4.0), at(10.0, 4.0)], 1.8, c(LIGHT));
            curve([at(10.0, 4.0), at(13.0, 4.0), at(13.0, 10.0), at(17.0, 10.0)], 1.8, c(LIGHT));
            curve([at(3.0, 12.0), at(7.0, 12.0), at(8.0, 6.0), at(11.0, 6.0)], 1.2, c(LIGHT.gamma_multiply(0.55)));
            curve([at(11.0, 6.0), at(14.0, 6.0), at(14.0, 9.0), at(17.0, 9.0)], 1.2, c(LIGHT.gamma_multiply(0.55)));
        }
        Ico::Point => {
            p.circle_filled(at(10.0, 10.0), 6.5 * k, c(LIGHT));
        }
        Ico::Red | Ico::Green | Ico::Blue => {
            let col = match ico {
                Ico::Red => Color32::from_rgb(0xff, 0x5f, 0x5f),
                Ico::Green => Color32::from_rgb(0x4f, 0xd4, 0x6e),
                _ => Color32::from_rgb(0x5c, 0x95, 0xff),
            };
            p.circle_stroke(at(10.0, 10.0), 6.0 * k, Stroke::new(2.0 * k, c(col)));
        }
        Ico::ThreeWay => {
            for (x, y) in [(10.0, 5.5), (5.5, 13.5), (14.5, 13.5)] {
                p.circle_filled(at(x, y), 3.4 * k, c(LIGHT));
            }
        }
        Ico::Shadows | Ico::Midtones | Ico::Highlights => {
            let fill = match ico {
                Ico::Shadows => Color32::from_rgb(0x2a, 0x2a, 0x2a),
                Ico::Midtones => Color32::from_rgb(0x70, 0x70, 0x70),
                _ => LIGHT,
            };
            p.circle(at(10.0, 10.0), 6.5 * k, c(fill), Stroke::new(1.6 * k, c(LIGHT)));
        }
        Ico::Global => {
            p.circle_stroke(at(10.0, 10.0), 6.5 * k, Stroke::new(1.6 * k, c(LIGHT)));
            let half: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let t = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 16.0;
                    at(10.0 + 6.5 * t.cos(), 10.0 + 6.5 * t.sin())
                })
                .collect();
            p.add(egui::Shape::convex_polygon(half, c(LIGHT), Stroke::NONE));
        }
    }
}

/// Lightroom's "Adjust:" row of icon tabs (.dev-icontabs). True when one was picked.
fn icon_tabs(ui: &mut Ui, tabs: &[Tab], value: &mut String) -> bool {
    let label = ui.painter().layout_no_wrap("Adjust".into(), FontId::proportional(12.0), MUTED);
    let w: f32 = label.size().x + 6.0 + tabs.iter().map(|t| if t.is_some() { 30.0 } else { 9.0 }).sum::<f32>();
    let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), Sense::hover());
    let mut x = row.center().x - w / 2.0;
    let cy = row.top() + 2.0 + 14.0;
    ui.painter().galley(egui::pos2(x, cy - label.size().y / 2.0), label.clone(), MUTED);
    x += label.size().x + 6.0;
    let mut picked = false;
    for (i, t) in tabs.iter().enumerate() {
        let Some((key, ico, title)) = t else {
            ui.painter().vline(x + 4.5, (cy - 8.0)..=(cy + 8.0), Stroke::new(1.0, LINE));
            x += 9.0;
            continue;
        };
        let r = Rect::from_min_size(egui::pos2(x + 1.0, cy - 14.0), egui::vec2(28.0, 28.0));
        x += 30.0;
        let resp = ui.interact(r, ui.scope_id().with(("icontab", i, *key)), Sense::click()).on_hover_text(*title);
        let on = value == key;
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(R), crate::widgets::PANEL2);
        }
        paint_icon(ui.painter(), Rect::from_center_size(r.center(), egui::vec2(19.0, 19.0)), *ico, if on || resp.hovered() { 1.0 } else { 0.6 });
        if on {
            ui.painter().circle_filled(egui::pos2(r.center().x, r.bottom() + 1.0), 2.0, LIGHT);
        }
        if resp.clicked() && !on {
            *value = key.to_string();
            picked = true;
        }
    }
    picked
}

fn curve_name(c: &[[f64; 2]]) -> &'static str {
    CURVE_PRESETS.iter().find(|p| p.1 == c).map_or("Custom", |p| p.0)
}

impl Develop {
    /// Tone curve: Adjust tabs (Parametric, Point, Red, Green, Blue), the curve, the
    /// Point curve presets (point mode), then the groups (Regions and Splits only in Parametric).
    pub(super) fn tone_curve(&mut self, ui: &mut Ui) {
        if icon_tabs(ui, &CURVE_MODES, &mut self.curve_mode) {
            self.curve_mode_changed = true;
        }
        let parametric = self.curve_mode == "parametric";
        let ch = match self.curve_mode.as_str() {
            "curveR" => 1,
            "curveG" => 2,
            "curveB" => 3,
            _ => 0,
        };
        self.curve_editor(ui, ch, parametric);
        if self.curve_mode == "curve" {
            let Some(o) = &self.open else { return };
            let name = curve_name(&o.s.curves[0]);
            let mut pick = None;
            dev_line(ui, "Point curve", |ui| {
                dd("dev-point-curve", name).show_ui(ui, |ui| {
                    for (n, pts) in CURVE_PRESETS {
                        if crate::widgets::Item::new(n).checked(name == n).show(ui) {
                            pick = Some(pts.to_vec());
                        }
                    }
                    if name == "Custom" {
                        crate::widgets::Item::new("Custom").checked(true).enabled(false).show(ui);
                    }
                });
            });
            if let Some(v) = pick {
                self.change(move |s| s.curves[0] = v, true);
            }
        }
        let sec = SECTIONS.iter().find(|s| s.id == "curve").unwrap();
        if parametric {
            self.groups(ui, sec, &[]);
        } else {
            self.groups(ui, sec, &["Refine"]);
        }
    }

    /// The curve (3.x CurveEditor): the histogram of what goes into it behind,
    /// drag points, click adds, double-click (or the menu) removes; read-only in Parametric.
    fn curve_editor(&mut self, ui: &mut Ui, ch: usize, read_only: bool) {
        let Some(o) = &self.open else { return };
        let s = o.s.clone();
        let pts = s.curves[ch].clone();
        if let Some((v, done)) = self.curve_edit(ui, ch, pts, &s, read_only, true, "dev-curve") {
            self.change(move |s| s.curves[ch] = flightroom_engine::params::clean_curve(&v), done);
        }
    }

    /// 3.x CurveEditor on any curve (Develop's or a mask's): the new points when changed, and
    /// whether that's the end of the change. `regions`: the Parametric sliders are shown with it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn curve_edit(&mut self, ui: &mut Ui, ch: usize, pts: Vec<[f64; 2]>, s: &flightroom_engine::params::Settings, read_only: bool, with_regions: bool, salt: &str) -> Option<(Vec<[f64; 2]>, bool)> {
        let side = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), Sense::hover());
        // The handlers sit on a padded box so the corner points can be grabbed past the edge.
        let resp = ui.interact(rect.expand(6.0), ui.scope_id().with(salt), if read_only { Sense::hover() } else { Sense::click_and_drag() });
        let p = ui.painter();
        p.rect(rect, CornerRadius::same(R), WELL, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
        let n = side;
        let to = |x: f64, y: f64| egui::pos2(rect.left() + (x / 255.0) as f32 * n, rect.bottom() - (y / 255.0) as f32 * n);
        let from = |q: Pos2| {
            (
                (((q.x - rect.left()) / n) * 255.0).clamp(0.0, 255.0).round() as f64,
                ((1.0 - (q.y - rect.top()) / n) * 255.0).clamp(0.0, 255.0).round() as f64,
            )
        };
        let grid = Color32::from_white_alpha(18);
        for i in 1..4 {
            let t = i as f32 * n / 4.0;
            p.vline(rect.left() + t, rect.y_range(), Stroke::new(1.0, grid));
            p.hline(rect.x_range(), rect.top() + t, Stroke::new(1.0, grid));
        }
        // The histogram behind (all three channels averaged, or the channel's own).
        let bins = &self.hist_pre;
        let v = |i: usize| -> f32 {
            if ch == 0 {
                (bins[0][i] + bins[1][i] + bins[2][i]) as f32 / 3.0
            } else {
                bins[ch - 1][i] as f32
            }
        };
        let max = (2..254).map(v).fold(1.0f32, f32::max);
        if bins.iter().any(|b| b.iter().any(|&c| c > 0)) {
            let fill = match ch {
                1 => Color32::from_rgba_unmultiplied(255, 106, 106, 36),
                2 => Color32::from_rgba_unmultiplied(93, 220, 122, 31),
                3 => Color32::from_rgba_unmultiplied(106, 160, 255, 36),
                _ => Color32::from_rgba_unmultiplied(238, 241, 246, 26),
            };
            let mut mesh = egui::Mesh::default();
            for i in 0..256 {
                let x = rect.left() + i as f32 / 255.0 * n;
                let y = rect.bottom() - (v(i) / max).min(1.0) * n * 0.9;
                mesh.colored_vertex(egui::pos2(x, rect.bottom()), fill);
                mesh.colored_vertex(egui::pos2(x, y), fill);
                if i > 0 {
                    let b = (i as u32) * 2;
                    mesh.add_triangle(b - 2, b - 1, b);
                    mesh.add_triangle(b - 1, b + 1, b);
                }
            }
            p.add(mesh);
        }
        p.extend(egui::Shape::dashed_line(&[rect.left_bottom(), rect.right_top()], Stroke::new(1.0, Color32::from_white_alpha(31)), 3.0, 4.0));
        let curve = luts::point_curve(&pts.iter().map(|[x, y]| [x / 255.0, y / 255.0]).collect::<Vec<_>>());
        let regions = with_regions && ch == 0 && PARAMETRIC.iter().any(|(k, d)| s.or(k, *d) != *d);
        let line = |f: &dyn Fn(f64) -> f64| -> Vec<Pos2> {
            (0..=118)
                .map(|i| {
                    let x = i as f64 / 118.0;
                    to(x * 255.0, f(x).clamp(0.0, 1.0) * 255.0)
                })
                .collect()
        };
        let both = |x: f64| curve.eval(luts::parametric(s, x));
        let plain = |x: f64| curve.eval(x);
        let color = match ch {
            1 => Color32::from_rgb(0xff, 0x6a, 0x6a),
            2 => Color32::from_rgb(0x5d, 0xdc, 0x7a),
            3 => Color32::from_rgb(0x6a, 0xa0, 0xff),
            _ => Color32::from_rgb(0xee, 0xee, 0xee),
        };
        let clip = p.with_clip_rect(rect.expand(8.0));
        if !read_only && regions {
            clip.extend(egui::Shape::dashed_line(&line(&both), Stroke::new(1.2, Color32::from_rgba_unmultiplied(238, 241, 246, 89)), 4.0, 3.0));
        }
        clip.add(egui::Shape::line(line(if read_only && regions { &both } else { &plain }), Stroke::new(1.6, color)));
        if !read_only {
            for [x, y] in &pts {
                clip.circle(to(*x, *y), 5.0, BG, Stroke::new(1.6, Color32::from_rgb(0xee, 0xee, 0xee)));
            }
        }

        // Pointer: 3.x down / move / end / double-click.
        let near = |x: f64, y: f64| pts.iter().position(|q| (q[0] - x).hypot(q[1] - y) < 10.0);
        let out_at = |x: f64| ((if read_only && regions { both(x / 255.0) } else { plain(x / 255.0) }).clamp(0.0, 1.0) * 255.0).round();
        let mut read = None;
        let mut new_pts: Option<(Vec<[f64; 2]>, bool)> = None;
        if !read_only {
            if resp.double_clicked() {
                if let Some((x, y)) = resp.interact_pointer_pos().map(from) {
                    if let Some(i) = near(x, y).filter(|&i| i > 0 && i + 1 < pts.len()) {
                        let mut v = pts.clone();
                        v.remove(i);
                        new_pts = Some((v, true));
                    }
                }
            } else if resp.is_pointer_button_down_on() && self.curve_drag.is_none() && ui.input(|i| i.pointer.primary_pressed()) {
                if let Some((x, y)) = resp.interact_pointer_pos().map(from) {
                    let mut v = pts.clone();
                    let i = near(x, y).unwrap_or_else(|| {
                        // A click straight above or below a point moves that point.
                        if let Some(i) = v.iter().position(|q| q[0] == x) {
                            v[i] = [x, y];
                            i
                        } else {
                            v.push([x, y]);
                            v.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
                            v.iter().position(|q| q[0] == x).unwrap_or(0)
                        }
                    });
                    if v != pts {
                        new_pts = Some((v, false));
                    }
                    self.curve_drag = Some(i);
                    read = Some((x, y));
                }
            } else if let (Some(i), true) = (self.curve_drag, resp.dragged()) {
                if let Some((mut x, y)) = resp.interact_pointer_pos().map(from) {
                    let v = &pts;
                    if i < v.len() {
                        let lo = if i > 0 { v[i - 1][0] + 1.0 } else { 0.0 };
                        let hi = if i + 1 < v.len() { v[i + 1][0] - 1.0 } else { 255.0 };
                        if i == 0 {
                            x = x.min(hi);
                        } else if i + 1 == v.len() {
                            x = x.max(lo);
                        } else {
                            x = x.clamp(lo, hi);
                        }
                        let mut v = v.clone();
                        v[i] = [x, y];
                        new_pts = Some((v, false));
                        read = Some((x, y));
                    }
                }
            }
            if self.curve_drag.is_some() && !ui.input(|i| i.pointer.primary_down()) {
                self.curve_drag = None;
                new_pts = Some((new_pts.map(|n| n.0).unwrap_or_else(|| pts.clone()), true));
            }
            if read.is_none() && resp.hovered() {
                if let Some((x, _)) = resp.hover_pos().map(from) {
                    read = Some((x, out_at(x)));
                }
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            let mut reset = false;
            crate::widgets::context_menu(&resp, |ui| {
                reset |= crate::widgets::Item::new("Reset to linear").icon("reset").show(ui);
            });
            if reset {
                new_pts = Some((LINEAR_CURVE.to_vec(), true));
            }
        }

        // The foot: the reading (or a hint) and the reset button.
        ui.add_space(4.0);
        let (foot, _) = ui.allocate_exact_size(egui::vec2(side, 28.0), Sense::hover());
        let text = match read {
            Some((x, y)) => format!("In {x}  ·  Out {y}"),
            None if read_only => "Drag the sliders below".into(),
            None => "Click adds, double-click removes".into(),
        };
        ui.painter().text(foot.left_center(), Align2::LEFT_CENTER, text, FontId::proportional(12.0), MUTED);
        if !read_only {
            let b = Rect::from_center_size(egui::pos2(foot.right() - 13.0, foot.center().y), egui::vec2(26.0, 26.0));
            let r = ui.interact(b, ui.scope_id().with((salt, "reset")), Sense::click()).on_hover_text("Reset to linear");
            crate::widgets::paint_icon_btn(ui, b, &r, "reset", false, 13.0, true);
            if r.clicked() {
                new_pts = Some((LINEAR_CURVE.to_vec(), true));
            }
        }
        new_pts
    }

    /// Color grading: the view tabs, the wheels (3-Way: Midtones above Shadows and
    /// Highlights; one view: that wheel, larger, with its Hue and Saturation), then Balance.
    pub(super) fn color_grading(&mut self, ui: &mut Ui) {
        icon_tabs(ui, &GRADE_VIEWS, &mut self.grade_view);
        let three = self.grade_view == "3way";
        let w = ui.available_width();
        if three {
            // .wheel-mid spans both columns at 60%, centred; the others share a row.
            let mid = w * 0.6;
            ui.horizontal(|ui| {
                ui.add_space((w - mid) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(mid);
                    self.wheel(ui, "gMid", "Midtones", false);
                });
            });
            ui.add_space(8.0);
            let col = (w - 10.0) / 2.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (k, t) in [("gShadow", "Shadows"), ("gHigh", "Highlights")] {
                    ui.vertical(|ui| {
                        ui.set_width(col);
                        self.wheel(ui, k, t, false);
                    });
                }
            });
        } else if let Some((k, t)) = WHEELS.iter().find(|(k, _)| *k == self.grade_view) {
            let ww = if *k == "gMid" { w * 0.8 } else { w };
            ui.horizontal(|ui| {
                ui.add_space((w - ww) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(ww);
                    self.wheel(ui, k, t, true);
                });
            });
        }
        let sec = SECTIONS.iter().find(|s| s.id == "grading").unwrap();
        self.groups(ui, sec, &["Balance"]);
    }

    /// One wheel (3.x Wheel): hue counter-clockwise from red at the right, saturation
    /// out from the grey centre; the ring is the puck, the dot outside drags the hue
    /// alone; Shift-drag changes only saturation; double-click resets; the eye hides it while held.
    fn wheel(&mut self, ui: &mut Ui, k: &str, title: &str, big: bool) {
        let Some(o) = &self.open else { return };
        let (hk, sk, lk) = (format!("{k}Hue"), format!("{k}Sat"), format!("{k}Lum"));
        let (hue, sat) = (o.s.g(&hk), o.s.g(&sk));
        let hidden = self.grade_hidden.contains(k);
        let w = ui.available_width();
        let (tr, _) = ui.allocate_exact_size(egui::vec2(w, 14.0), Sense::hover());
        ui.painter().text(tr.center(), Align2::CENTER_CENTER, title, FontId::proportional(11.0), MUTED);
        let d = w - 36.0;
        let (area, _) = ui.allocate_exact_size(egui::vec2(w, d + 6.0), Sense::hover());
        let disc = Rect::from_center_size(egui::pos2(area.center().x, area.top() + 2.0 + d / 2.0), egui::vec2(d, d));
        let c = disc.center();
        let rad = d / 2.0;
        let alpha = if hidden { 0.45 } else { 1.0 };
        // conic-gradient(from 90deg, red, magenta, blue, cyan, green, yellow) under a grey radial fade.
        let stops = [[0x7e, 0, 0], [0x6e, 0, 0x6e], [0, 0, 0x7e], [0, 0x6e, 0x6e], [0, 0x7e, 0], [0x6e, 0x6e, 0], [0x7e, 0, 0]];
        let hue_at = |deg: f32| -> [f32; 3] {
            // CSS angle clockwise from the right (screen), as the gradient runs.
            let t = (deg.rem_euclid(360.0)) / 60.0;
            let i = (t.floor() as usize).min(5);
            let f = t - i as f32;
            std::array::from_fn(|j| stops[i][j] as f32 * (1.0 - f) + stops[i + 1][j] as f32 * f)
        };
        let mut mesh = egui::Mesh::default();
        let (segs, rings) = (72usize, 6usize);
        for ri in 0..=rings {
            let rr = ri as f32 / rings as f32;
            // radial-gradient: #7e7e7e at the centre to rgba(126,126,126,.2) at the edge, over the hues.
            let ga = 1.0 - 0.8 * rr;
            for si in 0..=segs {
                let deg = si as f32 * 360.0 / segs as f32;
                let a = deg.to_radians();
                let h = hue_at(deg);
                let col: [u8; 3] = std::array::from_fn(|j| (126.0 * ga + h[j] * (1.0 - ga)).round() as u8);
                mesh.colored_vertex(egui::pos2(c.x + a.cos() * rad * rr, c.y + a.sin() * rad * rr), Color32::from_rgb(col[0], col[1], col[2]).gamma_multiply(alpha));
            }
        }
        let row = segs as u32 + 1;
        for ri in 0..rings as u32 {
            for si in 0..segs as u32 {
                let a = ri * row + si;
                mesh.add_triangle(a, a + 1, a + row);
                mesh.add_triangle(a + 1, a + row + 1, a + row);
            }
        }
        let p = ui.painter();
        p.add(mesh);
        p.circle_filled(c, 2.0, Color32::from_rgb(0x4b, 0x4b, 0x4b));
        let (ca, sa) = ((hue as f32).to_radians().cos(), (hue as f32).to_radians().sin());
        let r = sat as f32 / 100.0;
        let knob = egui::pos2(c.x + ca * r * rad, c.y - sa * r * rad);
        p.circle_stroke(knob, 9.0 - 1.25, Stroke::new(2.5, Color32::from_rgba_unmultiplied(60, 58, 55, 217)));
        let dot = egui::pos2(c.x + ca * (rad + 11.0), c.y - sa * (rad + 11.0));
        let dot_col = if sat > 0.0 {
            let rgb = hsl(hue as f32, 1.0, 0.25);
            Color32::from_rgb(rgb[0], rgb[1], rgb[2])
        } else {
            Color32::from_rgb(0x35, 0x35, 0x35)
        };
        p.circle_filled(dot, 6.0, dot_col);

        // Dragging: the disc sets hue and saturation (Shift: saturation only), the dot the hue alone.
        let id = ui.scope_id().with(("wheel", k));
        let dot_resp = ui.interact(Rect::from_center_size(dot, egui::vec2(14.0, 14.0)), id.with("hue"), Sense::click_and_drag());
        let disc_resp = ui
            .interact(disc, id.with("disc"), Sense::click_and_drag())
            .on_hover_text(format!("Hue {hue}, saturation {sat}. Drag to tint (Shift: saturation only), double-click to reset"));
        let dot_resp = dot_resp.on_hover_text(format!("Hue {hue}: drag to change the hue only"));
        if disc_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        } else if dot_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let at = |q: Pos2| {
            let x = (q.x - disc.left()) / disc.width() * 2.0 - 1.0;
            let y = (q.y - disc.top()) / disc.height() * 2.0 - 1.0;
            let mut h = (-y).atan2(x).to_degrees().round();
            if h < 0.0 {
                h += 360.0;
            }
            ((h as i32 % 360) as f64, (x.hypot(y) * 100.0).round().min(100.0) as f64)
        };
        let shift = ui.input(|i| i.modifiers.shift);
        let mut set: Option<(Option<f64>, Option<f64>, bool)> = None;
        if disc_resp.double_clicked() {
            set = Some((Some(0.0), Some(0.0), true));
        } else if let Some(q) = dot_resp.interact_pointer_pos().filter(|_| dot_resp.is_pointer_button_down_on() || dot_resp.drag_stopped()) {
            let (h, _) = at(q);
            set = Some((Some(h), None, dot_resp.drag_stopped()));
        } else if let Some(q) = disc_resp.interact_pointer_pos().filter(|_| disc_resp.is_pointer_button_down_on() || disc_resp.drag_stopped()) {
            let (h, s) = at(q);
            set = Some((if shift { None } else { Some(h) }, Some(s), disc_resp.drag_stopped() || disc_resp.clicked()));
        }
        if let Some((h, s, done)) = set {
            let (hk2, sk2) = (hk.clone(), sk.clone());
            let changed = self.open.as_ref().is_some_and(|o| h.is_some_and(|h| o.s.g(&hk2) != h) || s.is_some_and(|s| o.s.g(&sk2) != s));
            if changed || done {
                self.change(
                    move |st| {
                        if let Some(h) = h {
                            st.set(&hk2, h);
                        }
                        if let Some(s) = s {
                            st.set(&sk2, s);
                        }
                    },
                    done,
                );
            }
        }
        if big {
            self.slider_row(ui, &hk, "Hue", 1.0, 0, true);
            self.slider_row(ui, &sk, "Saturation", 1.0, 0, true);
        }
        // The eye: hold to hide this grade (the view only).
        let (er, _) = ui.allocate_exact_size(egui::vec2(w, 14.0), Sense::hover());
        let eye = Rect::from_min_size(egui::pos2(er.right() - 22.0, er.top() - 2.0), egui::vec2(18.0, 14.0));
        let eresp = ui.interact(eye, id.with("eye"), Sense::drag()).on_hover_text(format!("Hold to hide this {} grade", title.to_lowercase()));
        let held = eresp.is_pointer_button_down_on();
        let ec = if held || eresp.hovered() { TEXT } else { MUTED.gamma_multiply(0.7) };
        theme::icon(if hidden { "eyeOff" } else { "eye" }, 13.0, ec).paint_at(ui, Rect::from_center_size(eye.center(), egui::vec2(13.0, 13.0)));
        if held != hidden {
            if held {
                self.grade_hidden.insert(k.to_string());
            } else {
                self.grade_hidden.remove(k);
            }
            self.dirty = true;
        }
        self.slider_row_c(ui, &lk, "", None);
    }
}

/// CSS hsl() to RGB bytes.
fn hsl(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r, g, b].map(|v| ((v + m) * 255.0).round() as u8)
}
