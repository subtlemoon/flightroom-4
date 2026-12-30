//! Flightroom's own part of the Astro tab: nebulae brought out by colour, by
//! structure and with a brush, on top of the picture Siril made.
//!
//! The picture is split in two: the stars, and everything behind them (the
//! holes filled in from around them). Nebula settings touch only what's behind,
//! star settings only the stars; put together unchanged, they give back the
//! exact picture. Splitting is slow and doesn't depend on any setting, so it's
//! kept, and a slider only redoes the sums per pixel.

use crate::doc::{Doc, Rect};
use crate::maths::{blur, med_mad, median, quantile, smoothstep, Map};
use crate::stars::{self, Star};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// The kinds of glow, -100..100: hydrogen red, oxygen teal, reflection blue, warm dust.
    pub ha: f64,
    pub oiii: f64,
    pub blue: f64,
    pub dust: f64,
    /// All of the nebula's colour, -100..100.
    pub color: f64,
    /// Lifts the faint parts, 0..100.
    pub faint: f64,
    /// Contrast of clouds and dust lanes, -100..100.
    pub structure: f64,
    /// Holds back the bright middle, 0..100.
    pub core: f64,
    /// "" | "hoo" (red and teal) | "sho" (gold and blue).
    pub palette: String,
    pub palette_mix: f64,
    /// Stars, 0..100 (0 = none); smaller, 0..100; their colour, -100..100.
    pub stars: f64,
    pub star_size: f64,
    pub star_color: f64,
    pub purple: f64,
    /// The whole picture at the end.
    pub bright: f64,
    pub contrast: f64,
    pub black: f64,
    /// Warmer or cooler, greener or pinker, -100..100.
    pub warmth: f64,
    pub tint: f64,
    /// Curves through points 0..255: light, red, green, blue. Empty = straight.
    pub curves: [Vec<[f64; 2]>; 4],
    pub strokes: Vec<Stroke>,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            ha: 0.0,
            oiii: 0.0,
            blue: 0.0,
            dust: 0.0,
            color: 0.0,
            faint: 0.0,
            structure: 0.0,
            core: 0.0,
            palette: String::new(),
            palette_mix: 100.0,
            stars: 100.0,
            star_size: 0.0,
            star_color: 0.0,
            purple: 0.0,
            bright: 0.0,
            contrast: 0.0,
            black: 0.0,
            warmth: 0.0,
            tint: 0.0,
            curves: Default::default(),
            strokes: Vec::new(),
        }
    }
}

impl Look {
    /// Auto: a gentle start that suits most nebulae.
    pub fn auto(&self) -> Look {
        Look { ha: 25.0, oiii: 25.0, blue: 20.0, dust: 10.0, color: 15.0, faint: 25.0, structure: 25.0, star_size: 20.0, ..self.clone() }
    }

    /// The brush strokes stay where they are in the sky when `from` percent of each side
    /// taken off becomes `to`.
    pub fn retrim(&mut self, from: f64, to: f64) {
        let (a, b) = ((from / 100.0) as f32, (to / 100.0) as f32);
        let k = (1.0 - 2.0 * a) / (1.0 - 2.0 * b);
        for s in &mut self.strokes {
            s.r *= k;
            for p in s.pts.iter_mut().flatten() {
                *p = (a + *p * (1.0 - 2.0 * a) - b) / (1.0 - 2.0 * b);
            }
        }
    }

    /// Nothing that needs the stars apart from the rest.
    fn plain(&self) -> bool {
        let d = Look { bright: self.bright, contrast: self.contrast, black: self.black, warmth: self.warmth, tint: self.tint, curves: self.curves.clone(), palette_mix: self.palette_mix, ..Look::default() };
        *self == d
    }
}

/// One brush stroke, in fractions of the picture's width and height; `r` of its long side.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub tool: Tool,
    pub pts: Vec<[f32; 2]>,
    pub r: f32,
    /// 0..1.
    pub strength: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Reveal,
    Red,
    Teal,
    Blue,
    Gold,
    Darken,
    Erase,
}

const TOOLS: usize = 6;
/// The kinds of glow, in full colour (light, shown values).
pub const TINTS: [(Tool, [f32; 3]); 4] = [(Tool::Red, [1.0, 0.22, 0.30]), (Tool::Teal, [0.16, 0.86, 0.80]), (Tool::Blue, [0.28, 0.50, 1.0]), (Tool::Gold, [1.0, 0.66, 0.24])];

const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
fn luma(p: [f32; 3]) -> f32 {
    p[0] * LUMA[0] + p[1] * LUMA[1] + p[2] * LUMA[2]
}

/// What the whole picture says about itself: its stars, its sky, where the
/// nebula is and what colour. Made once for a picture.
pub struct Sight {
    /// In fractions of the long side.
    stars: Vec<Star>,
    /// The sky's own colour.
    sky: [f32; 3],
    noise: f32,
    /// Brightness smoothed over clouds, and over large areas.
    base: Map,
    wide: Map,
    /// Colour smoothed, so noise doesn't decide what kind of glow a pixel is.
    soft: [Map; 3],
    /// Oxygen against hydrogen, for the palettes.
    balance: f32,
}

impl Sight {
    pub fn new(doc: &Doc) -> Sight {
        // Stars where they're a few pixels wide even in a 45 MP photo.
        let i = doc.level_for(3000);
        let l = &doc.levels[i];
        let long = l.w.max(l.h) as f32;
        let p = l.planes([0, 0, l.w, l.h]);
        let y: Vec<f32> = (0..l.w * l.h).into_par_iter().map(|i| luma([p[0][i], p[1][i], p[2][i]])).collect();
        drop(p);
        let found = stars::find(&y, l.w, l.h, 20_000);
        let stars: Vec<Star> = found.stars.iter().map(|s| Star { x: (s.x + 0.5) / long, y: (s.y + 0.5) / long, fwhm: s.fwhm / long, reach: s.reach / long, ..*s }).collect();
        let mut me = Sight { stars, sky: [0.0; 3], noise: 0.0, base: Map::default(), wide: Map::default(), soft: Default::default(), balance: 1.0 };
        let c = doc.levels.len() - 1;
        let l = &doc.levels[c];
        let (w, h) = (l.w, l.h);
        let (back, _) = me.split(doc, c, [0, 0, w, h]);
        let y: Vec<f32> = (0..w * h).map(|i| luma([back[0][i], back[1][i], back[2][i]])).collect();
        // The sky: the darker part of the picture, not its darkest pixels.
        let calm = blur(&y, w, h, 3.0);
        let cut = quantile(&mut calm.clone(), 0.4);
        let dark: Vec<usize> = (0..w * h).filter(|&i| calm[i] <= cut).collect();
        me.sky = [0, 1, 2].map(|c: usize| median(&mut dark.iter().map(|&i| back[c][i]).collect::<Vec<_>>()));
        let (_, s) = med_mad(&mut dark.iter().map(|&i| calm[i]).collect::<Vec<_>>());
        me.noise = s.max(0.004);
        let long = w.max(h) as f32;
        me.base = Map::new(w, h, blur(&y, w, h, long * 0.004));
        me.wide = Map::new(w, h, blur(&y, w, h, long * 0.02));
        me.soft = [0, 1, 2].map(|c: usize| Map::new(w, h, blur(&back[c], w, h, long * 0.004)));
        let lit = |f: &dyn Fn(usize) -> f32| quantile(&mut (0..w * h).map(f).collect::<Vec<_>>(), 0.985);
        let (sky, soft) = (me.sky, &me.soft);
        let ha = lit(&|i| soft[0].px[i] - sky[0]);
        let ox = lit(&|i| 0.5 * (soft[1].px[i] - sky[1] + soft[2].px[i] - sky[2]));
        me.balance = (ha / ox.max(0.01)).clamp(0.4, 3.0);
        me
    }

    pub fn star_count(&self) -> usize {
        self.stars.len()
    }

    /// A part of a level as [what's behind the stars, the stars]. The two put
    /// together (1 - (1 - a)(1 - b)) are the picture again.
    fn split(&self, doc: &Doc, level: usize, [x0, y0, w, h]: Rect) -> ([Vec<f32>; 3], [Vec<f32>; 3]) {
        let l = &doc.levels[level];
        let long = l.w.max(l.h) as f32;
        // Room around it, so a star over the edge is filled in from both sides.
        let most = self.stars.iter().map(|s| s.reach).fold(0.0, f32::max) * long;
        let pad = (most * 1.6 + 12.0).ceil() as usize;
        // On a fixed grid, so parts drawn apart are filled in alike.
        let (px, py) = (x0.saturating_sub(pad) / 64 * 64, y0.saturating_sub(pad) / 64 * 64);
        let (pw, ph) = ((x0 + w + pad).min(l.w) - px, (y0 + h + pad).min(l.h) - py);
        let img = l.planes([px, py, pw, ph]);
        // How much of each pixel is star (1 = all).
        let mut a = vec![0f32; pw * ph];
        for s in &self.stars {
            let (cx, cy) = (s.x * long - 0.5 - px as f32, s.y * long - 0.5 - py as f32);
            let r = (s.reach * long * 1.1 + 0.8).max(1.2);
            let out = r + 1.0 + 0.2 * r;
            if cx + out < 0.0 || cy + out < 0.0 || cx - out >= pw as f32 || cy - out >= ph as f32 {
                continue;
            }
            for y in (cy - out).ceil().max(0.0) as usize..=((cy + out) as usize).min(ph - 1) {
                for x in (cx - out).ceil().max(0.0) as usize..=((cx + out) as usize).min(pw - 1) {
                    let d = (x as f32 - cx).hypot(y as f32 - cy);
                    let v = 1.0 - smoothstep(r, out, d);
                    let o = &mut a[y * pw + x];
                    *o = o.max(v);
                }
            }
        }
        let filled: Vec<Vec<f32>> = img.par_iter().map(|p| fill(p, &a, pw, ph)).collect();
        let mut back = [vec![0f32; w * h], vec![0f32; w * h], vec![0f32; w * h]];
        let mut star = back.clone();
        for c in 0..3 {
            back[c].par_chunks_mut(w).zip(star[c].par_chunks_mut(w)).enumerate().for_each(|(y, (b, s))| {
                let row = (y + y0 - py) * pw + x0 - px;
                for x in 0..w {
                    let (v, k) = (img[c][row + x], a[row + x]);
                    if k <= 0.0 {
                        b[x] = v;
                        continue;
                    }
                    // Never brighter than what's there: stars only add light.
                    let n = v + (filled[c][row + x].min(v) - v) * k;
                    b[x] = n;
                    s[x] = 1.0 - (1.0 - v) / (1.0 - n).max(1e-3);
                }
            });
        }
        (back, star)
    }
}

/// Fills in where `a` is 1 from around it: averages of what's there, ever
/// coarser, then back down.
fn fill(p: &[f32], a: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut lv: Vec<(usize, usize, Vec<f32>, Vec<f32>)> = vec![(w, h, p.iter().zip(a).map(|(v, a)| v * (1.0 - a)).collect(), a.iter().map(|a| 1.0 - a).collect())];
    while lv.last().is_some_and(|l| l.0.min(l.1) > 2 && l.3.iter().any(|k| *k < 0.5)) {
        let (w, h, v, k) = lv.last().unwrap();
        let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
        let (mut nv, mut nk) = (vec![0f32; nw * nh], vec![0f32; nw * nh]);
        for y in 0..*h {
            for x in 0..*w {
                let (i, o) = (y * w + x, y / 2 * nw + x / 2);
                nv[o] += v[i];
                nk[o] += k[i];
            }
        }
        for (v, k) in nv.iter_mut().zip(nk.iter_mut()) {
            // Up to full trust: one good pixel is enough to go by.
            let t = k.min(1.0);
            *v = if *k > 1e-6 { *v / *k * t } else { 0.0 };
            *k = t;
        }
        lv.push((nw, nh, nv, nk));
    }
    let (w1, h1, v, k) = lv.pop().unwrap();
    let mut up = (w1, h1, v.iter().zip(&k).map(|(v, k)| if *k > 1e-6 { v / k } else { 0.0 }).collect::<Vec<f32>>());
    while let Some((w, h, v, k)) = lv.pop() {
        let mut o = vec![0f32; w * h];
        for y in 0..h {
            // Between the coarse pixels' middles.
            let fy = ((y as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (up.1 - 1) as f32);
            let (ya, ty) = (fy as usize, fy.fract());
            let yb = (ya + 1).min(up.1 - 1);
            for x in 0..w {
                let i = y * w + x;
                if k[i] >= 1.0 {
                    o[i] = v[i];
                    continue;
                }
                let fx = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (up.0 - 1) as f32);
                let (xa, tx) = (fx as usize, fx.fract());
                let xb = (xa + 1).min(up.0 - 1);
                let g = |x: usize, y: usize| up.2[y * up.0 + x];
                let s = (g(xa, ya) * (1.0 - tx) + g(xb, ya) * tx) * (1.0 - ty) + (g(xa, yb) * (1.0 - tx) + g(xb, yb) * tx) * ty;
                o[i] = v[i] + s * (1.0 - k[i]);
            }
        }
        up = (w, h, o);
    }
    up.2
}

/// The brushed areas, one map per tool, redone only from the first changed stroke.
#[derive(Default)]
pub struct Paint {
    size: (usize, usize),
    done: Vec<Stroke>,
    maps: Vec<Map>,
    /// Without the last stroke: it grows while it's drawn.
    before: Vec<Map>,
}

const PAINT_EDGE: usize = 1200;

impl Paint {
    fn update(&mut self, strokes: &[Stroke], w: usize, h: usize) {
        let k = (PAINT_EDGE as f32 / w.max(h) as f32).min(1.0);
        let size = (((w as f32 * k) as usize).max(1), ((h as f32 * k) as usize).max(1));
        if size == self.size && strokes == self.done.as_slice() {
            return;
        }
        let blank = || (0..TOOLS).map(|_| Map::new(size.0, size.1, vec![0.0; size.0 * size.1])).collect::<Vec<_>>();
        if strokes.is_empty() {
            *self = Paint { size, ..Default::default() };
            return;
        }
        let n = self.done.len();
        let same = size == self.size && n > 0 && !self.maps.is_empty();
        let (last, rest) = strokes.split_last().unwrap();
        if same && strokes.len() == n && rest == &self.done[..n - 1] {
            // The last stroke grew.
        } else if same && strokes.len() == n + 1 && rest == self.done.as_slice() {
            self.before = self.maps.clone();
        } else {
            self.before = blank();
            rest.iter().for_each(|s| lay(&mut self.before, s, size));
        }
        self.maps = self.before.clone();
        lay(&mut self.maps, last, size);
        self.size = size;
        self.done = strokes.to_vec();
    }
}

/// Draws a stroke into the maps: soft from its middle out.
fn lay(maps: &mut [Map], s: &Stroke, (w, h): (usize, usize)) {
    let r = (s.r * w.max(h) as f32).max(1.0);
    let mut pts: Vec<[f32; 2]> = Vec::new();
    for (i, p) in s.pts.iter().enumerate() {
        let p = [p[0] * w as f32 - 0.5, p[1] * h as f32 - 0.5];
        // Points closer than the brush can show are skipped (never the last).
        if i == 0 || i + 1 == s.pts.len() || pts.last().is_some_and(|q| (q[0] - p[0]).hypot(q[1] - p[1]) > r * 0.15) {
            pts.push(p);
        }
    }
    if pts.is_empty() {
        return;
    }
    let lo = |c: usize| (pts.iter().map(|p| p[c]).fold(f32::MAX, f32::min) - r).floor().max(0.0) as usize;
    let hi = |c: usize, n: usize| ((pts.iter().map(|p| p[c]).fold(f32::MIN, f32::max) + r).ceil().max(0.0) as usize + 1).min(n);
    let (x0, y0, x1, y1) = (lo(0), lo(1), hi(0, w), hi(1, h));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let mut cover = vec![0f32; (x1 - x0) * (y1 - y0)];
    cover.par_chunks_mut(x1 - x0).enumerate().for_each(|(i, row)| {
        let y = (y0 + i) as f32;
        for k in 0..pts.len() {
            let (a, b) = (pts[k.saturating_sub(1)], pts[k]);
            if y < a[1].min(b[1]) - r || y > a[1].max(b[1]) + r {
                continue;
            }
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = (dx * dx + dy * dy).max(1e-9);
            let from = (a[0].min(b[0]) - r).max(x0 as f32) as usize;
            let to = ((a[0].max(b[0]) + r) as usize + 1).min(x1);
            for x in from..to {
                let t = (((x as f32 - a[0]) * dx + (y - a[1]) * dy) / len).clamp(0.0, 1.0);
                let d = (x as f32 - a[0] - t * dx).hypot(y - a[1] - t * dy) / r;
                let v = 1.0 - smoothstep(0.15, 1.0, d);
                let o = &mut row[x - x0];
                *o = o.max(v);
            }
        }
    });
    let mix = |m: &mut Map, erase: bool| {
        for (i, row) in cover.chunks(x1 - x0).enumerate() {
            for (o, c) in m.px[(y0 + i) * w + x0..].iter_mut().zip(row) {
                let c = c * s.strength.clamp(0.0, 1.0);
                *o = if erase { *o * (1.0 - c) } else { 1.0 - (1.0 - *o) * (1.0 - c) };
            }
        }
    };
    if s.tool == Tool::Erase {
        maps.iter_mut().for_each(|m| mix(m, true));
    } else {
        mix(&mut maps[s.tool as usize], false);
    }
}

type Split = std::sync::Arc<([Vec<f32>; 3], [Vec<f32>; 3])>;

/// A picture with what's known about it, drawn with a look.
pub struct Nebula {
    pub doc: Doc,
    sight: Option<Sight>,
    paint: Paint,
    /// Parts already taken apart, the last used at the back.
    kept: Vec<((usize, Rect), Split)>,
}

impl Nebula {
    pub fn new(doc: Doc) -> Nebula {
        Nebula { doc, sight: None, paint: Paint::default(), kept: Vec::new() }
    }

    pub fn sight(&mut self) -> &Sight {
        if self.sight.is_none() {
            self.sight = Some(Sight::new(&self.doc));
        }
        self.sight.as_ref().unwrap()
    }

    /// Draws part of a level: 0..1 RGB, planes.
    pub fn draw(&mut self, look: &Look, level: usize, rect: Rect) -> [Vec<f32>; 3] {
        self.draw_kept(look, level, rect, true)
    }

    fn draw_kept(&mut self, look: &Look, level: usize, rect: Rect, keep: bool) -> [Vec<f32>; 3] {
        let [x0, y0, w, h] = rect;
        let mut out = if look.plain() {
            self.doc.levels[level].planes(rect)
        } else {
            self.sight();
            let (lw, lh) = (self.doc.levels[level].w, self.doc.levels[level].h);
            self.paint.update(&look.strokes, lw, lh);
            let sight = self.sight.as_ref().unwrap();
            let key = (level, rect);
            let split = match self.kept.iter().position(|k| k.0 == key) {
                Some(i) => {
                    let k = self.kept.remove(i);
                    let s = k.1.clone();
                    self.kept.push(k);
                    s
                }
                None => {
                    let s: Split = std::sync::Arc::new(sight.split(&self.doc, level, rect));
                    if keep {
                        self.kept.push((key, s.clone()));
                        if self.kept.len() > 3 {
                            self.kept.remove(0);
                        }
                    }
                    s
                }
            };
            let mut out = [vec![0f32; w * h], vec![0f32; w * h], vec![0f32; w * h]];
            let rows = Rows { look, sight, paint: &self.paint, split: &split, w, u0: (x0 as f32 + 0.5) / lw as f32, du: 1.0 / lw as f32, v0: (y0 as f32 + 0.5) / lh as f32, dv: 1.0 / lh as f32 };
            let [r, g, b] = &mut out;
            r.par_chunks_mut(w).zip(g.par_chunks_mut(w)).zip(b.par_chunks_mut(w)).enumerate().for_each(|(y, ((r, g), b))| rows.row(y, r, g, b));
            out
        };
        finish(look, &mut out);
        out
    }

    /// As an RGBA picture for the window.
    pub fn rgba(&mut self, look: &Look, level: usize, rect: Rect) -> Vec<u8> {
        let p = self.draw(look, level, rect);
        let mut out = vec![255u8; rect[2] * rect[3] * 4];
        out.par_chunks_mut(4 << 12).enumerate().for_each(|(i, o)| {
            for (k, o) in o.chunks_exact_mut(4).enumerate() {
                let at = (i << 12) + k;
                for c in 0..3 {
                    o[c] = (p[c][at] * 255.0 + 0.5) as u8;
                }
            }
        });
        out
    }

    /// The whole picture at full size, 0..65535, a part at a time.
    pub fn full(&mut self, look: &Look, progress: &mut dyn FnMut(f32)) -> (usize, usize, Vec<u16>) {
        let (w, h) = (self.doc.levels[0].w, self.doc.levels[0].h);
        self.kept.clear();
        let mut out = vec![0u16; w * h * 3];
        const N: usize = 2048;
        let tiles: Vec<Rect> = (0..h).step_by(N).flat_map(|y| (0..w).step_by(N).map(move |x| [x, y, N.min(w - x), N.min(h - y)])).collect();
        for (i, t) in tiles.iter().enumerate() {
            let p = self.draw_kept(look, 0, *t, false);
            let [x0, y0, tw, th] = *t;
            out[y0 * w * 3..(y0 + th) * w * 3].par_chunks_mut(w * 3).enumerate().for_each(|(y, o)| {
                for (x, o) in o[x0 * 3..(x0 + tw) * 3].chunks_exact_mut(3).enumerate() {
                    for c in 0..3 {
                        o[c] = (p[c][y * tw + x] * 65535.0 + 0.5) as u16;
                    }
                }
            });
            progress((i + 1) as f32 / tiles.len() as f32);
        }
        (w, h, out)
    }
}

struct Rows<'a> {
    look: &'a Look,
    sight: &'a Sight,
    paint: &'a Paint,
    split: &'a ([Vec<f32>; 3], [Vec<f32>; 3]),
    w: usize,
    u0: f32,
    du: f32,
    v0: f32,
    dv: f32,
}

/// Hue (degrees) and strength of a colour's difference from grey.
fn hue(p: [f32; 3]) -> (f32, f32) {
    let max = p[0].max(p[1]).max(p[2]);
    let min = p[0].min(p[1]).min(p[2]);
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0);
    }
    let h = if max == p[0] {
        (p[1] - p[2]) / d
    } else if max == p[1] {
        2.0 + (p[2] - p[0]) / d
    } else {
        4.0 + (p[0] - p[1]) / d
    };
    ((h * 60.0).rem_euclid(360.0), d)
}

/// How much a hue belongs to one kind of glow: 1 at its middle, 0 at its edges.
fn band(h: f32, mid: f32, half: f32) -> f32 {
    let d = ((h - mid + 540.0).rem_euclid(360.0) - 180.0).abs();
    1.0 - smoothstep(half * 0.45, half, d)
}

impl Rows<'_> {
    fn row(&self, y: usize, r: &mut [f32], g: &mut [f32], b: &mut [f32]) {
        let (w, l, s) = (self.w, self.look, self.sight);
        let v = self.v0 + y as f32 * self.dv;
        let read = |m: &Map| {
            let mut o = vec![0f32; w];
            m.row(v, self.u0, self.du, &mut o);
            o
        };
        let (base, wide) = (read(&s.base), read(&s.wide));
        let soft = [read(&s.soft[0]), read(&s.soft[1]), read(&s.soft[2])];
        let paint: Vec<Vec<f32>> = self.paint.maps.iter().map(read).collect();
        let sky_y = luma(s.sky);
        let k = |v: f64| (v / 100.0) as f32;
        let (faint, structure, core, color) = (k(l.faint), k(l.structure), k(l.core), k(l.color));
        // Kinds of glow: middle hue, half width, slider, the colour it's pushed to.
        let kinds = [(355.0, 38.0, k(l.ha), TINTS[0]), (178.0, 42.0, k(l.oiii), TINTS[1]), (222.0, 38.0, k(l.blue), TINTS[2]), (32.0, 30.0, k(l.dust), TINTS[3])];
        let toned = !paint.is_empty() || kinds.iter().any(|x| x.2 != 0.0);
        let at = y * w;
        for x in 0..w {
            let i = at + x;
            let mut p = [self.split.0[0][i], self.split.0[1][i], self.split.0[2][i]];
            let over = base[x] - sky_y;
            // How surely this is nebula, not sky: from just over the sky's own unevenness.
            let there = smoothstep(1.0 * s.noise, 1.0 * s.noise + 0.07, over);
            let brush = |t: Tool| paint.get(t as usize).map_or(0.0, |m| m[x]);

            // Clouds and lanes against their surroundings; the bright middle held back.
            if structure != 0.0 || core > 0.0 {
                let y0 = luma(p).max(1e-4);
                let mut y1 = y0 + (base[x] - wide[x]) * structure * 1.1 * there + (y0 - base[x]) * structure * 0.5 * there;
                if core > 0.0 {
                    y1 -= core * 0.75 * (wide[x].max(base[x]) - 0.38).max(0.0) * there;
                }
                let f = (y1.max(0.0) / y0).clamp(0.2, 3.0);
                p = p.map(|v| v * f);
            }
            // Faint light lifted away from the sky, colour and all.
            let lift = faint * smoothstep(0.3 * s.noise, 0.3 * s.noise + 0.05, over) * (1.0 - smoothstep(0.35, 0.75, base[x])) + 1.3 * brush(Tool::Reveal) * smoothstep(-1.5 * s.noise, 1.5 * s.noise + 0.03, over);
            if lift > 0.0 {
                for c in 0..3 {
                    p[c] = s.sky[c] + (p[c] - s.sky[c]) * (1.0 + 1.1 * lift);
                }
            }
            // Colour, by the kind of glow it is.
            let mut gain = color * 1.2 * there;
            let mut push = [0f32; 3];
            if toned {
                let q = [soft[0][x] - s.sky[0], soft[1][x] - s.sky[1], soft[2][x] - s.sky[2]];
                let (h, d) = hue(q);
                let sure = smoothstep(0.012, 0.06, d) * there;
                for (mid, half, v, (tool, tint)) in kinds {
                    // The color brushes strengthen what's there; they never put in a color that isn't.
                    let v = v + 1.5 * brush(tool);
                    let m = band(h, mid, half) * sure;
                    if m > 0.0 && v != 0.0 {
                        gain += if v > 0.0 { 1.3 * v * m } else { v * m };
                        if v > 0.0 {
                            let t = luma(tint);
                            for c in 0..3 {
                                push[c] += (tint[c] / t - 1.0) * v * m * 0.16;
                            }
                        }
                    }
                }
            }
            if gain != 0.0 || push != [0.0; 3] {
                let y0 = luma(p);
                let glow = (y0 - sky_y).max(0.0);
                let f = (1.0 + gain).max(0.0);
                for c in 0..3 {
                    p[c] = y0 + (p[c] - y0) * f + push[c] * glow;
                }
            }
            if !l.palette.is_empty() {
                p = self.palette(p, there);
            }
            if !paint.is_empty() {
                let d = brush(Tool::Darken);
                if d > 0.0 {
                    p = p.map(|v| v * (1.0 - 0.75 * d));
                }
            }

            // The stars, back on top.
            let mut st = [self.split.1[0][i], self.split.1[1][i], self.split.1[2][i]];
            if st != [0.0; 3] {
                let top = st[0].max(st[1]).max(st[2]).max(0.0);
                if l.star_size > 0.0 {
                    let f = top.powf(1.4 * k(l.star_size));
                    st = st.map(|v| v * f);
                }
                if l.star_color != 0.0 {
                    let m = luma(st);
                    st = st.map(|v| m + (v - m) * (1.0 + k(l.star_color)));
                }
                if l.purple > 0.0 {
                    // Violet rings from the lens: red and blue both above green.
                    let extra = (st[0].min(st[2]) - st[1]).max(0.0) * k(l.purple);
                    st[0] -= extra;
                    st[2] -= extra;
                }
                let amt = k(l.stars);
                st = st.map(|v| v * amt);
            }
            for (c, o) in [&mut r[x], &mut g[x], &mut b[x]].into_iter().enumerate() {
                *o = 1.0 - (1.0 - p[c]) * (1.0 - st[c].min(1.0));
            }
        }
    }

    /// Hydrogen and oxygen shown in other colours, for photos through a dual-band filter.
    fn palette(&self, p: [f32; 3], there: f32) -> [f32; 3] {
        let s = self.sight;
        let mix = (self.look.palette_mix / 100.0) as f32 * there;
        let h = (p[0] - s.sky[0]).max(0.0);
        let o = (0.5 * (p[1] - s.sky[1] + p[2] - s.sky[2])).max(0.0) * s.balance;
        let to = if self.look.palette == "hoo" {
            [h, o * 0.95, o]
        } else {
            // Gold where hydrogen leads, blue where oxygen does.
            let t = smoothstep(0.25, 0.75, h / (h + o).max(1e-4));
            let m = h.max(o);
            [m * (0.12 + 0.88 * t), m * (0.55 + 0.13 * t), m * (0.95 - 0.78 * t)]
        };
        std::array::from_fn(|c| p[c] + (s.sky[c] + to[c] - p[c]) * mix)
    }
}

fn finish(l: &Look, p: &mut [Vec<f32>; 3]) {
    let (b, c, k) = ((l.bright / 100.0) as f32, (l.contrast / 100.0) as f32, (l.black / 100.0) as f32);
    let gamma = 2f32.powf(-b);
    let same = b == 0.0 && c == 0.0 && k == 0.0;
    let (warm, tint) = ((l.warmth / 100.0) as f32, (l.tint / 100.0) as f32);
    let gain = [warm * 0.35 + tint * 0.1, -tint * 0.2, tint * 0.1 - warm * 0.35].map(|v| 2f32.powf(v));
    let table = |i: usize| (l.curves[i].len() > 1).then(|| flightroom_core::curve::curve_table(&l.curves[i]));
    let light = table(0);
    p.par_iter_mut().enumerate().for_each(|(ch, p)| {
        let own = table(ch + 1);
        let gain = gain[ch];
        p.par_chunks_mut(1 << 14).for_each(|p| {
            for v in p {
                let mut x = (*v * gain).clamp(0.0, 1.0);
                if !same {
                    let lo = 0.25 * k;
                    x = if lo >= 0.0 { ((x - lo) / (1.0 - lo)).max(0.0) } else { -lo + x * (1.0 + lo) };
                    x = x.powf(gamma);
                    let s = x * x * (3.0 - 2.0 * x);
                    x += (s - x) * c;
                }
                for t in [&light, &own].into_iter().flatten() {
                    let at = x.clamp(0.0, 1.0) * 255.0;
                    let i = (at as usize).min(254);
                    x = t[i] + (t[i + 1] - t[i]) * (at - i as f32);
                }
                *v = x.clamp(0.0, 1.0);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stars::fake;
    use half::f16;

    /// A red cloud at the left, a teal one at the right, stars over all of it.
    fn sky() -> (usize, usize, Vec<[f32; 3]>, Vec<[f32; 3]>) {
        let (w, h) = (1200usize, 800usize);
        let mut r = fake::Rng(8);
        let stars = fake::places(150, w, h, 4);
        let mut s = vec![0f32; w * h];
        fake::draw(&mut s, w, h, &stars, 1.6);
        let blob = |x: usize, y: usize, cx: f32| (-((x as f32 - cx).powi(2) + (y as f32 - 400.0).powi(2)) / (2.0 * 110f32.powi(2))).exp();
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let (a, b) = (blob(x, y, 350.0) * 0.25, blob(x, y, 850.0) * 0.25);
                let n = [a + 0.1 * b, 0.25 * a + b, 0.35 * a + 0.95 * b];
                n.map(|v| {
                    let v = 0.12 + v + 0.006 * r.normal();
                    1.0 - (1.0 - v) * (1.0 - (s[i] * 3.0).min(0.98))
                })
            })
            .collect();
        (w, h, px, stars)
    }

    fn nebula(w: usize, h: usize, px: &[[f32; 3]]) -> Nebula {
        Nebula::new(Doc::new(w, h, px.iter().flatten().map(|v| f16::from_f32(*v).to_bits()).collect()))
    }

    fn mean(p: &[Vec<f32>; 3], w: usize, x: usize, y: usize, n: usize) -> [f32; 3] {
        [0, 1, 2].map(|c: usize| median(&mut (y - n..y + n).flat_map(|b| (x - n..x + n).map(move |a| b * w + a)).map(|i| p[c][i]).collect::<Vec<_>>()))
    }

    #[test]
    fn nothing_changed_is_the_same_picture() {
        let (w, h, px, _) = sky();
        let mut n = nebula(w, h, &px);
        // One slider that moves nothing here still goes through the split and back.
        let l = Look { star_color: 1e-9, ..Look::default() };
        assert!(!l.plain());
        let p = n.draw(&l, 0, [0, 0, w, h]);
        let worst = px.iter().enumerate().flat_map(|(i, v)| [0, 1, 2].map(|c: usize| (v[c].clamp(0.0, 1.0) - p[c][i]).abs())).fold(0.0, f32::max);
        assert!(worst < 2e-3, "off by {worst}");
        assert!(n.sight().star_count() > 100, "{} stars", n.sight().star_count());
    }

    #[test]
    fn each_slider_moves_its_own_glow() {
        let (w, h, px, stars) = sky();
        let mut n = nebula(w, h, &px);
        let all = [0, 0, w, h];
        let was = n.draw(&Look::default(), 0, all);
        let red = n.draw(&Look { ha: 60.0, ..Look::default() }, 0, all);
        let sat = |p: [f32; 3]| p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]);
        let at = |p, x| mean(p, w, x, 400, 30);
        assert!(sat(at(&red, 350)) > 1.3 * sat(at(&was, 350)), "the red cloud is redder");
        assert!((sat(at(&red, 850)) - sat(at(&was, 850))).abs() < 0.01, "the teal one isn't");
        let corner = |p| mean(p, w, 60, 60, 30);
        assert!((0..3).all(|c| (corner(&red)[c] - corner(&was)[c]).abs() < 0.01), "nor is the sky");
        // No stars: the brightest places are gone, the clouds stay.
        let none = n.draw(&Look { stars: 0.0, ..Look::default() }, 0, all);
        let (a, b) = (at(&none, 850), at(&was, 850));
        assert!((0..3).all(|c| (a[c] - b[c]).abs() < 0.02), "{a:?} {b:?}");
        let big: Vec<&[f32; 3]> = stars.iter().filter(|s| s[2] > 0.12 && s[0] > 9.0 && s[1] > 9.0 && s[0] < 1190.0 && s[1] < 790.0).collect();
        let left = big.iter().filter(|s| none[1][s[1] as usize * w + s[0] as usize] > 0.75).count();
        assert!(left * 20 <= big.len(), "{left} of {} bright stars left", big.len());
    }

    #[test]
    fn brushes_paint_where_they_went() {
        let (w, h, px, _) = sky();
        let mut n = nebula(w, h, &px);
        let all = [0, 0, w, h];
        let was = n.draw(&Look::default(), 0, all);
        let st = |tool, x0: f32, x1: f32| Stroke { tool, pts: (0..20).map(|i| [x0 + (x1 - x0) * i as f32 / 19.0, 0.5]).collect(), r: 0.05, strength: 1.0 };
        // Blue on a red cloud: there's no blue to strengthen. Red makes it redder.
        let mut l = Look { strokes: vec![st(Tool::Blue, 0.27, 0.31)], ..Look::default() };
        let b0 = mean(&was, w, 350, 400, 15);
        let b1 = mean(&n.draw(&l, 0, all), w, 350, 400, 15);
        assert!((0..3).all(|c| (b0[c] - b1[c]).abs() < 0.02), "nothing blue was there: {b0:?} {b1:?}");
        l.strokes[0].tool = Tool::Red;
        let a = n.draw(&l, 0, all);
        let b1 = mean(&a, w, 350, 400, 15);
        assert!(b1[0] - b1[2] > (b0[0] - b0[2]) * 1.3, "redder: {b0:?} {b1:?}");
        assert!((mean(&a, w, 850, 400, 15)[0] - mean(&was, w, 850, 400, 15)[0]).abs() < 1e-3);
        // Erasing it brings the picture back, drawn stroke by stroke or all at once.
        l.strokes.push(st(Tool::Erase, 0.25, 0.33));
        let e = n.draw(&l, 0, all);
        let mut fresh = nebula(w, h, &px);
        let f = fresh.draw(&l, 0, all);
        assert!((0..3).all(|c| (mean(&e, w, 350, 400, 15)[c] - b0[c]).abs() < 0.02));
        assert!(e[0].iter().zip(&f[0]).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    fn curves_and_trimming() {
        let (w, h, px, _) = sky();
        let mut n = nebula(w, h, &px);
        let was = n.draw(&Look::default(), 0, [0, 0, w, h]);
        let at = |p: &[Vec<f32>; 3]| mean(p, w, 350, 400, 15);
        let straight = vec![[0.0, 0.0], [255.0, 255.0]];
        let mut l = Look { curves: [straight.clone(), vec![], vec![], vec![]], ..Look::default() };
        assert!((0..3).all(|c| (at(&n.draw(&l, 0, [0, 0, w, h]))[c] - at(&was)[c]).abs() < 2e-3));
        l.curves[3] = vec![[0.0, 0.0], [64.0, 100.0], [255.0, 255.0]];
        let b = at(&n.draw(&l, 0, [0, 0, w, h]));
        assert!(b[2] > at(&was)[2] + 0.05 && (b[0] - at(&was)[0]).abs() < 2e-3);
        let mut l = Look { strokes: vec![Stroke { tool: Tool::Red, pts: vec![[0.5, 0.25]], r: 0.04, strength: 1.0 }], ..Look::default() };
        l.retrim(0.0, 10.0);
        let s = &l.strokes[0];
        assert!((s.pts[0][0] - 0.5).abs() < 1e-6 && (s.pts[0][1] - 0.1875).abs() < 1e-6 && (s.r - 0.05).abs() < 1e-6);
        l.retrim(10.0, 0.0);
        assert!((l.strokes[0].pts[0][1] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn parts_join_without_seams() {
        let (w, h, px, _) = sky();
        let mut n = nebula(w, h, &px);
        let l = Look { stars: 0.0, ..Look::default().auto() };
        let whole = n.draw(&l, 0, [0, 0, w, h]);
        let part = n.draw(&l, 0, [500, 300, 300, 200]);
        let worst = (0..200 * 300).map(|i| (part[1][i] - whole[1][(300 + i / 300) * w + 500 + i % 300]).abs()).fold(0.0, f32::max);
        assert!(worst < 0.03, "seam of {worst}");
        let (_, _, full) = n.full(&l, &mut |_| {});
        assert!((full[(400 * w + 600) * 3] as f32 / 65535.0 - whole[0][400 * w + 600]).abs() < 1e-3);
    }

    /// Pictures to look at: FR4_SIRIL, FR4_STACK=<a stack>, FR4_OUT=<folder>.
    #[test]
    #[ignore]
    fn pictures() {
        use crate::steps::{Chain, Steps};
        let Ok(out) = std::env::var("FR4_OUT").map(std::path::PathBuf::from) else { return };
        let mut s = crate::siril::for_tests().unwrap();
        std::fs::copy(std::env::var("FR4_STACK").unwrap(), s.dir.join("f.fit")).unwrap();
        let go = crate::Cancel::default();
        s.run(&["load f".into(), "resample -maxdim=1800 -interp=area".into(), "save p".into()], &go, &mut |_| {}).unwrap();
        let (f, left) = Chain::new("p", true).run(&mut s, &Steps::default().auto(), &go, &mut |_, _| {}).unwrap();
        eprintln!("{left:?}");
        let t = std::time::Instant::now();
        let mut n = Nebula::new(Doc::open(&f).unwrap());
        eprintln!("read {:?}", t.elapsed());
        let t = std::time::Instant::now();
        eprintln!("{} stars", n.sight().star_count());
        eprintln!("sight {:?}", t.elapsed());
        let d = Look::default;
        let pts = |x: f32| (0..10).map(|i| [x, 0.25 + 0.05 * i as f32]).collect::<Vec<_>>();
        let st = |tool, x| Stroke { tool, pts: pts(x), r: 0.06, strength: 0.7 };
        for (name, l) in [
            ("0-siril", d()),
            ("1-auto", d().auto()),
            ("2-faint", Look { faint: 100.0, ..d() }),
            ("3-structure", Look { structure: 100.0, ..d() }),
            ("4-ha", Look { ha: 100.0, ..d() }),
            ("5-oiii", Look { oiii: 100.0, ..d() }),
            ("6-nostars", Look { stars: 0.0, ..d() }),
            ("7-small", Look { star_size: 100.0, ..d() }),
            ("8-hoo", Look { palette: "hoo".into(), ..d() }),
            ("9-sho", Look { palette: "sho".into(), ..d() }),
            ("a-core", Look { core: 100.0, ..d() }),
            ("b-brush", Look { strokes: vec![st(Tool::Reveal, 0.12), st(Tool::Red, 0.28), st(Tool::Teal, 0.44), st(Tool::Blue, 0.6), st(Tool::Gold, 0.76), st(Tool::Darken, 0.92)], ..d() }),
        ] {
            let (w, h) = (n.doc.levels[0].w, n.doc.levels[0].h);
            n.draw(&l, 0, [0, 0, w, h]);
            let t = std::time::Instant::now();
            n.draw(&l, 0, [0, 0, w, h]);
            let ms = t.elapsed();
            let (w, h, px) = n.full(&l, &mut |_| {});
            crate::doc::save(&out.join(format!("{name}.jpg")), w, h, px, Some(90)).unwrap();
            eprintln!("{name} {ms:?}");
        }
    }
}
