//! Lightroom's Vectorscope, under the histogram (3.x scope.js + scope.jsx): hue
//! round the ring, saturation out from the centre, with the skin tone line and
//! the six colour targets. Collapsible; space and zoom are remembered.

use std::f32::consts::PI;

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui};

use crate::theme::{LINE, SEL, TEXT, TEXT2, WELL};

#[derive(Clone, Copy)]
enum Trc {
    Srgb,
    Rec709,
    Gamma(f32),
}

/// Linear ProPhoto -> each space's linear RGB (rows), D50 -> D65 by Bradford for the D65 spaces.
const SPACES: [(&str, &str, [f32; 9], Trc); 5] = [
    ("srgb", "sRGB", [2.034076, -0.727334, -0.306742, -0.228813, 1.23173, -0.002917, -0.00857, -0.153287, 1.161856], Trc::Srgb),
    ("adobe", "Adobe RGB (1998)", [1.389437, -0.169247, -0.22019, -0.228813, 1.23173, -0.002917, -0.017636, -0.096277, 1.113912], Trc::Gamma(2.199_218_8)),
    ("p3", "Display P3", [1.632327, -0.379526, -0.252802, -0.153698, 1.1667, -0.013002, 0.010379, -0.062822, 1.052442], Trc::Srgb),
    ("rec2020", "Rec. 2020", [1.200472, -0.057384, -0.143088, -0.069951, 1.080627, -0.010676, 0.005528, -0.040797, 1.035268], Trc::Rec709),
    ("prophoto", "ProPhoto", [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], Trc::Gamma(1.8)),
];

const KR: f32 = 0.2126;
const KB: f32 = 0.0722;
const KG: f32 = 1.0 - KR - KB;
const GAIN: f32 = 1.55;
const SKIN: f32 = 123.0 * PI / 180.0;
/// The pixels are binned over a square a little past the ring, so colours outside the space still show.
const EXTENT: f32 = 1.2;
const ZOOMS: [u32; 3] = [1, 2, 4];
const N: usize = 240;

/// Rec. 709 chroma, scaled as Lightroom's (the space's pure colours sit on the ticks).
fn chroma(r: f32, g: f32, b: f32) -> [f32; 2] {
    let y = KR * r + KG * g + KB * b;
    [((b - y) / (2.0 - 2.0 * KB)) * GAIN, ((r - y) / (2.0 - 2.0 * KR)) * GAIN]
}

fn decode_s(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn encode(t: Trc, v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    match t {
        Trc::Srgb => {
            if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
        }
        Trc::Rec709 => {
            if v < 0.018 { v * 4.5 } else { 1.099 * v.powf(0.45) - 0.099 }
        }
        Trc::Gamma(g) => v.powf(1.0 / g),
    }
}

fn inv3(m: [f32; 9]) -> [f32; 9] {
    let [a, b, c, d, e, f, g, h, i] = m.map(|x| x as f64);
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    let r = [
        e * i - f * h, c * h - b * i, b * f - c * e,
        f * g - d * i, a * i - c * g, c * d - a * f,
        d * h - e * g, b * g - a * h, a * e - b * d,
    ];
    r.map(|x| (x / det) as f32)
}

fn mul3(a: [f32; 9], b: [f32; 9]) -> [f32; 9] {
    let mut o = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            o[r * 3 + c] = (0..3).map(|k| a[r * 3 + k] * b[k * 3 + c]).sum();
        }
    }
    o
}

/// Places pixels for one space. 4.0's preview is sRGB, so it goes linear sRGB -> ProPhoto -> the space.
struct Placer {
    m: [f32; 9],
    trc: Trc,
    lin: [f32; 256],
}

impl Placer {
    fn new(space: &str) -> Placer {
        let sp = SPACES.iter().find(|s| s.0 == space).unwrap_or(&SPACES[0]);
        let from_srgb = inv3(SPACES[0].2);
        let mut lin = [0.0; 256];
        for (i, l) in lin.iter_mut().enumerate() {
            *l = decode_s(i as f32 / 255.0);
        }
        Placer { m: mul3(sp.2, from_srgb), trc: sp.3, lin }
    }

    fn place(&self, r8: u8, g8: u8, b8: u8) -> [f32; 2] {
        let (r, g, b) = (self.lin[r8 as usize], self.lin[g8 as usize], self.lin[b8 as usize]);
        let m = &self.m;
        let t = self.trc;
        chroma(
            encode(t, m[0] * r + m[1] * g + m[2] * b),
            encode(t, m[3] * r + m[4] * g + m[5] * b),
            encode(t, m[6] * r + m[7] * g + m[8] * b),
        )
    }
}

/// The six colour targets: name, dot colour, angle, and the pure colour's distance (its tick).
fn targets() -> [(&'static str, Color32, f32, f32); 6] {
    let t = |name, dot: Color32, [r, g, b]: [f32; 3]| {
        let [x, y] = chroma(r, g, b);
        (name, dot, y.atan2(x), x.hypot(y))
    };
    [
        t("Red", Color32::from_rgb(0xe0, 0x48, 0x48), [1.0, 0.0, 0.0]),
        t("Magenta", Color32::from_rgb(0xd8, 0x4a, 0xd8), [1.0, 0.0, 1.0]),
        t("Blue", Color32::from_rgb(0x40, 0x40, 0xe0), [0.0, 0.0, 1.0]),
        t("Cyan", Color32::from_rgb(0x40, 0xd8, 0xd8), [0.0, 1.0, 1.0]),
        t("Green", Color32::from_rgb(0x40, 0xc8, 0x40), [0.0, 1.0, 0.0]),
        t("Yellow", Color32::from_rgb(0xde, 0xde, 0x40), [1.0, 1.0, 0.0]),
    ]
}

/// The ring's colours: each angle's hue at mid grey, a little muted, as Lightroom's ring is.
fn ring() -> Vec<(f32, Color32)> {
    (0..120)
        .map(|i| {
            let a = (i * 3) as f32 * PI / 180.0;
            let (cb, cr) = (a.cos() * 0.3, a.sin() * 0.3);
            let v = [0.5 + 1.5748 * cr, 0.5 - 0.1873 * cb - 0.4681 * cr, 0.5 + 1.8556 * cb];
            let hi = v.iter().cloned().fold(f32::MIN, f32::max);
            let lo = v.iter().cloned().fold(f32::MAX, f32::min);
            let d = if hi - lo == 0.0 { 1.0 } else { hi - lo };
            let c = v.map(|x| (62.0 + (0.12 + 0.88 * (x - lo) / d) * 104.0).round() as u8);
            (a, Color32::from_rgb(c[0], c[1], c[2]))
        })
        .collect()
}

/// The photo's small copy the scope reads (sRGB bytes), and what was last drawn from it.
#[derive(Default)]
pub struct Scope {
    px: Vec<u8>,
    w: usize,
    h: usize,
    gen: u64,
    drawn: Option<(u64, String, u32, egui::TextureHandle)>,
    /// The spot under the pointer on the photo: fractions of the frame (0..1, +y down).
    pub hover: Option<[f32; 2]>,
}

pub struct Cfg<'a> {
    pub open: &'a mut bool,
    pub space: &'a mut String,
    pub zoom: &'a mut u32,
}

impl Scope {
    /// A new preview: kept at about 100k pixels (the scope bins every one).
    pub fn set_pixels(&mut self, rgba: &[u8], w: usize, h: usize) {
        if w == 0 || h == 0 {
            return;
        }
        let step = (((w * h) as f64 / 100_000.0).sqrt().ceil() as usize).max(1);
        let (nw, nh) = (w.div_ceil(step), h.div_ceil(step));
        let mut px = Vec::with_capacity(nw * nh * 4);
        for y in (0..h).step_by(step) {
            for x in (0..w).step_by(step) {
                let i = (y * w + x) * 4;
                px.extend_from_slice(&rgba[i..i + 4]);
            }
        }
        self.px = px;
        self.w = nw;
        self.h = nh;
        self.gen += 1;
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.px.clear();
        self.w = 0;
        self.h = 0;
        self.gen += 1;
    }

    fn image(&self, space: &str, zoom: f32) -> egui::ColorImage {
        let pl = Placer::new(space);
        let mut count = vec![0f32; N * N];
        let mut col = vec![0f32; N * N * 3];
        let n = N as f32;
        for p in self.px.chunks_exact(4) {
            let [x, y] = pl.place(p[0], p[1], p[2]);
            let fx = (x * zoom * 0.5 + 0.5) * n - 0.5;
            let fy = (0.5 - y * zoom * 0.5) * n - 0.5;
            let (x0, y0) = (fx.floor(), fy.floor());
            if x0 < 0.0 || y0 < 0.0 || x0 + 1.0 >= n || y0 + 1.0 >= n {
                continue;
            }
            let (tx, ty) = (fx - x0, fy - y0);
            let s = [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0];
            for q in 0..4 {
                let cx = x0 as usize + (q & 1);
                let cy = y0 as usize + (q >> 1);
                let w = (if q & 1 == 1 { tx } else { 1.0 - tx }) * (if q >> 1 == 1 { ty } else { 1.0 - ty });
                let k = cy * N + cx;
                count[k] += w;
                for j in 0..3 {
                    col[k * 3 + j] += s[j] * w;
                }
            }
        }
        let max = count.iter().cloned().fold(0.0, f32::max);
        let lmax = max.ln_1p().max(1e-6);
        let mut img = egui::ColorImage::filled([N, N], Color32::TRANSPARENT);
        for k in 0..N * N {
            let m = count[k];
            if m < 0.05 {
                continue;
            }
            // Round, a little past the ring, so nothing ends on a straight edge.
            let (cx, cy) = ((k % N) as f32 + 0.5, (k / N) as f32 + 0.5);
            let rr = ((cx / n * 2.0 - 1.0).hypot(cy / n * 2.0 - 1.0)) * EXTENT;
            if rr > 1.14 {
                continue;
            }
            let t = (m.ln_1p() / lmax).max(0.0);
            let lift = 0.3 + 0.45 * t;
            let c: [u8; 3] = std::array::from_fn(|j| (((col[k * 3 + j] / m) * (1.0 - lift) + lift) * 255.0).round() as u8);
            let a = ((0.25 + 0.75 * t + m * 0.5).min(1.0) * 255.0).round() as u8;
            img.pixels[k] = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], a);
        }
        img
    }

    /// Where the spot under the pointer lands (3x3 averaged), if the pointer is on the photo.
    fn mark(&self, space: &str) -> Option<[f32; 2]> {
        let [fx, fy] = self.hover?;
        let (w, h) = (self.w as isize, self.h as isize);
        let cx = (fx * w as f32).floor() as isize;
        let cy = (fy * h as f32).floor() as isize;
        if cx < 0 || cy < 0 || cx >= w || cy >= h {
            return None;
        }
        let mut sum = [0u32; 3];
        let mut n = 0;
        for y in cy - 1..=cy + 1 {
            for x in cx - 1..=cx + 1 {
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let i = ((y * w + x) * 4) as usize;
                for j in 0..3 {
                    sum[j] += self.px[i + j] as u32;
                }
                n += 1;
            }
        }
        let a = sum.map(|v| ((v as f32) / n as f32).round() as u8);
        Some(Placer::new(space).place(a[0], a[1], a[2]))
    }

    /// The Vectorscope block: head (toggle, zoom, space), the scope, and the reading. True when the settings changed.
    pub fn ui(&mut self, ui: &mut Ui, cfg: Cfg) -> bool {
        let mut changed = false;
        let zoom = if ZOOMS.contains(cfg.zoom) { *cfg.zoom } else { 1 };
        let frame = egui::Frame::new()
            .fill(WELL)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(CornerRadius::same(crate::theme::R2));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            // Head: 28 px.
            let (head, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::hover());
            let tog = Rect::from_min_size(head.min + egui::vec2(2.0, 2.0), egui::vec2(100.0, 24.0));
            let tr = ui.interact(tog, ui.scope_id().with("scope-toggle"), Sense::click()).on_hover_text(if *cfg.open {
                "Hide the Vectorscope"
            } else {
                "Show the Vectorscope"
            });
            let tc = if tr.hovered() || *cfg.open { TEXT } else { TEXT2 };
            crate::theme::icon(if *cfg.open { "chevD" } else { "chevR" }, 11.0, tc)
                .paint_at(ui, Rect::from_center_size(egui::pos2(tog.left() + 10.0, tog.center().y), egui::vec2(11.0, 11.0)));
            ui.painter().text(egui::pos2(tog.left() + 19.0, tog.center().y), Align2::LEFT_CENTER, "Vectorscope", crate::theme::semibold(12.0), tc);
            if tr.clicked() {
                *cfg.open = !*cfg.open;
                changed = true;
            }
            if *cfg.open {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_max(egui::pos2(head.left() + 110.0, head.top()), egui::pos2(head.right() - 4.0, head.bottom())))
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                child.spacing_mut().item_spacing.x = 1.0;
                let label = SPACES.iter().find(|s| s.0 == cfg.space.as_str()).map(|s| s.1).unwrap_or("sRGB");
                crate::widgets::Dd::from_id_salt("scope-space")
                    .selected_text(label)
                    .size(22.0, 12.0)
                    .ghost()
                    .tip("Colour space the Vectorscope measures in")
                    .show_ui(&mut child, |ui| {
                        for (id, name, _, _) in SPACES {
                            if crate::widgets::Item::new(name).checked(cfg.space.as_str() == id).show(ui) {
                                *cfg.space = id.into();
                                changed = true;
                            }
                        }
                    });
                child.add_space(2.0);
                for z in ZOOMS.iter().rev() {
                    let (r, resp) = child.allocate_exact_size(egui::vec2(24.0, 20.0), Sense::click());
                    let on = *z == zoom;
                    if on {
                        child.painter().rect_filled(r, CornerRadius::same(crate::theme::R), SEL);
                    }
                    let c = if on { TEXT } else if resp.hovered() { TEXT2 } else { crate::theme::FAINT };
                    child.painter().text(r.center(), Align2::CENTER_CENTER, format!("{z}×"), FontId::proportional(11.0), c);
                    if resp.on_hover_text("Zoom in on low saturation, to read skin tones more closely (as DaVinci Resolve's 2x)").clicked() {
                        *cfg.zoom = *z;
                        changed = true;
                    }
                }
            }
            if !*cfg.open {
                return;
            }
            let w = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, w * 0.92), Sense::hover());
            let resp = ui.interact(rect, ui.scope_id().with("scope-canvas"), Sense::hover());
            resp.on_hover_text("Vectorscope: hue round the ring, saturation out from the centre. The line is the skin tone line; ticks mark the colour space's pure colours (its edge). Hover the photo to see where a spot sits.");
            let mark = if self.px.is_empty() { None } else { self.mark(cfg.space) };
            self.paint(ui, rect, cfg.space, zoom, mark);
            let read = match mark {
                Some(m) => skin_text(m),
                None => "Hover the photo to read a spot".into(),
            };
            let (rr, _) = ui.allocate_exact_size(egui::vec2(w, 24.0), Sense::hover());
            ui.painter().text(egui::pos2(rr.center().x, rr.top() + 9.0), Align2::CENTER_CENTER, read, FontId::proportional(11.0), TEXT2);
        });
        changed
    }

    fn paint(&mut self, ui: &Ui, rect: Rect, space: &str, zoom: u32, mark: Option<[f32; 2]>) {
        let p = ui.painter_at(rect);
        let (w, h) = (rect.width(), rect.height());
        let rad = (w * 0.4).min(h * 0.42);
        let c = egui::pos2(rect.left() + w / 2.0, rect.top() + h * 0.53);
        let at = |a: f32, r: f32| egui::pos2(c.x + a.cos() * r * rad, c.y - a.sin() * r * rad);
        let zf = zoom as f32;

        // Skin tone line: a soft wedge (about where most skin falls).
        let mut wedge = vec![c];
        for i in 0..=12 {
            wedge.push(at(SKIN - 0.17 + 0.34 * i as f32 / 12.0, 1.0));
        }
        p.add(Shape::convex_polygon(wedge, Color32::from_white_alpha(18), Stroke::NONE));

        let tg = targets();
        for t in &tg {
            p.extend(Shape::dashed_line(&[c, at(t.2, 1.0)], Stroke::new(1.2, Color32::from_white_alpha(82)), 5.0, 5.0));
        }
        for t in &tg {
            if t.3 * zf > 1.1 {
                continue;
            }
            let q = at(t.2, t.3 * zf);
            let n = egui::vec2(-t.2.sin() * 6.0, -t.2.cos() * 6.0);
            p.line_segment([q - n, q + n], Stroke::new(1.4, Color32::from_white_alpha(153)));
        }

        // The pixels.
        if !self.px.is_empty() {
            let key = (self.gen, space.to_string(), zoom);
            let fresh = self.drawn.as_ref().is_some_and(|d| d.0 == key.0 && d.1 == key.1 && d.2 == key.2);
            if !fresh {
                let img = self.image(space, zf / EXTENT);
                let tex = match self.drawn.take() {
                    Some((_, _, _, mut t)) => {
                        t.set(img, egui::TextureOptions::LINEAR);
                        t
                    }
                    None => ui.ctx().load_texture("vectorscope", img, egui::TextureOptions::LINEAR),
                };
                self.drawn = Some((key.0, key.1, key.2, tex));
            }
            if let Some((_, _, _, t)) = &self.drawn {
                let e = EXTENT * rad;
                p.image(t.id(), Rect::from_center_size(c, egui::vec2(2.0 * e, 2.0 * e)), Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
            }
        }

        // The skin line, with a little person at its end.
        p.line_segment([c, at(SKIN, 1.0)], Stroke::new(1.6, Color32::from_rgba_unmultiplied(235, 235, 235, 217)));
        let q = at(SKIN, 1.17);
        let pc = Color32::from_rgba_unmultiplied(200, 200, 200, 191);
        p.circle_filled(q - egui::vec2(0.0, 3.0), 3.4, pc);
        let dome: Vec<Pos2> = (0..=12)
            .map(|i| {
                let t = PI + PI * i as f32 / 12.0;
                egui::pos2(q.x + 6.0 * t.cos(), q.y + 5.0 + 3.6 * t.sin())
            })
            .collect();
        p.add(Shape::convex_polygon(dome, pc, Stroke::NONE));

        // The hue ring, then the colour dots on it.
        let segs = ring();
        for (i, (a, col)) in segs.iter().enumerate() {
            let b = segs.get(i + 1).map(|s| s.0).unwrap_or(2.0 * PI);
            let pts: Vec<Pos2> = (0..=4).map(|k| at(a + (b + 0.01 - a) * k as f32 / 4.0, 1.0)).collect();
            p.add(Shape::line(pts, Stroke::new(2.6, *col)));
        }
        for t in &tg {
            p.circle_filled(at(t.2, 1.0), 5.0, t.1);
        }

        // The spot under the pointer on the photo: a cross, as Lightroom shows it.
        if let Some([mx, my]) = mark {
            let x = (c.x + mx * zf * rad).clamp(rect.left() + 4.0, rect.right() - 4.0);
            let y = (c.y - my * zf * rad).clamp(rect.top() + 4.0, rect.bottom() - 4.0);
            for (col, lw) in [(Color32::from_black_alpha(179), 3.6), (Color32::from_white_alpha(242), 1.6)] {
                p.line_segment([egui::pos2(x - 9.0, y), egui::pos2(x + 9.0, y)], Stroke::new(lw, col));
                p.line_segment([egui::pos2(x, y - 9.0), egui::pos2(x, y + 9.0)], Stroke::new(lw, col));
            }
        }
    }
}

/// How a spot reads against the skin tone line (3.x skinReading + skinText).
fn skin_text([x, y]: [f32; 2]) -> String {
    let sat = x.hypot(y) * 100.0;
    let mut d = (y.atan2(x) - SKIN) * 180.0 / PI;
    d = (d + 540.0).rem_euclid(360.0) - 180.0;
    let a = d.abs();
    if sat < 3.0 {
        return "Neutral (no colour to read)".into();
    }
    if a > 60.0 {
        return format!("Sat {}%", sat.round());
    }
    let side = if a < 1.5 {
        "On the skin line".to_string()
    } else {
        format!("{}° toward {}", a.round(), if d > 0.0 { "yellow" } else { "red" })
    };
    format!("{side} · Sat {}%", sat.round())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_red_sits_on_its_tick() {
        let pl = Placer::new("srgb");
        let [x, y] = pl.place(255, 0, 0);
        let t = targets()[0];
        assert!((x.hypot(y) - t.3).abs() < 0.02, "{} vs {}", x.hypot(y), t.3);
        assert!((y.atan2(x) - t.2).abs() < 0.02);
        let [x, y] = pl.place(128, 128, 128);
        assert!(x.hypot(y) < 0.01);
    }
}
