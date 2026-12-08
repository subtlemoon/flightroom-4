//! Retouch layers as 3.x keeps them (src/develop/retouch.js, selection.js,
//! adjust.js, filters.js): what each layer and stroke is, kept as the same
//! JSON 3.x writes, and the sums the compositor (compose.rs) needs from it.
//! Nothing here is pixels except a selection's picture.
//!
//! Positions are fractions of the photo as you see it (upright, after
//! Transform, before cropping); sizes are a brush's radius as a fraction of
//! the photo's long edge; a transform is [a, b, c, d, e, f] in long-edge units.

use base64::Engine;
use serde_json::{json, Map, Value};
use std::io::{Read, Write};

// --- reading the JSON as 3.x does --------------------------------------------------

/// `v[k] ?? d`
pub fn num(v: &Value, k: &str, d: f64) -> f64 {
    match &v[k] {
        Value::Number(n) => n.as_f64().unwrap_or(d),
        Value::Bool(b) => *b as u8 as f64,
        _ => d,
    }
}
/// `v[k] || 0`
pub fn n0(v: &Value, k: &str) -> f64 {
    num(v, k, 0.0)
}
/// `!!v[k]`
pub fn truthy(v: &Value, k: &str) -> bool {
    match &v[k] {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
/// A colour or other short list of numbers (`v[k] || d`).
pub fn nums(v: &Value, k: &str, d: &[f64]) -> Vec<f64> {
    match v[k].as_array() {
        Some(a) => a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect(),
        None => d.to_vec(),
    }
}
pub fn st<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
/// `!!x && x.on !== false`
pub fn on(x: &Value) -> bool {
    !(x.is_null() || x == &Value::Bool(false)) && x["on"] != Value::Bool(false)
}

// --- kinds -------------------------------------------------------------------------

pub const BLEND_MODES: [(&str, &str); 27] = [
    ("normal", "Normal"), ("dissolve", "Dissolve"),
    ("darken", "Darken"), ("multiply", "Multiply"), ("colorBurn", "Color Burn"), ("linearBurn", "Linear Burn"), ("darkerColor", "Darker Color"),
    ("lighten", "Lighten"), ("screen", "Screen"), ("colorDodge", "Color Dodge"), ("linearDodge", "Linear Dodge (Add)"), ("lighterColor", "Lighter Color"),
    ("overlay", "Overlay"), ("soft", "Soft Light"), ("hardLight", "Hard Light"), ("vividLight", "Vivid Light"), ("linearLight", "Linear Light"), ("pinLight", "Pin Light"), ("hardMix", "Hard Mix"),
    ("difference", "Difference"), ("exclusion", "Exclusion"), ("subtract", "Subtract"), ("divide", "Divide"),
    ("hue", "Hue"), ("saturation", "Saturation"), ("color", "Color"), ("luminosity", "Luminosity"),
];
/// `BLEND_INDEX[mode] ?? 0`
pub fn blend_index(mode: &str) -> f64 {
    BLEND_MODES.iter().position(|(k, _)| *k == mode).unwrap_or(0) as f64
}

/// Ops that take their pixels from the photo itself (at an offset).
pub fn sourced(t: &str) -> bool {
    matches!(t, "clone" | "heal" | "patch")
}
/// Ops drawn with a brush.
pub fn stroked(t: &str) -> bool {
    matches!(t, "paint" | "erase" | "clone" | "heal" | "dodge" | "burn" | "sponge" | "blur" | "sharpen" | "smudge")
}
/// Ops that work on what's already there.
pub fn snapshot(t: &str) -> bool {
    matches!(t, "dodge" | "burn" | "sponge" | "blur" | "sharpen" | "smudge" | "redeye")
}
/// Ops whose area is their selection rather than a brush.
pub fn region(t: &str) -> bool {
    matches!(t, "patch" | "redeye")
}

pub fn kind_of(l: &Value) -> &str {
    match l["kind"].as_str() {
        Some(k) if !k.is_empty() => k,
        _ => "pixel",
    }
}

pub fn ops(v: &Value) -> &[Value] {
    v["ops"].as_array().map_or(&[], |a| a.as_slice())
}

fn has_content(l: &Value) -> bool {
    kind_of(l) != "pixel" || !ops(l).is_empty() || l["filters"].as_array().is_some_and(|f| f.iter().any(|f| truthy(f, "on") && st(f, "type") == "clouds"))
}

/// The layers to draw, bottom first (retouch.js renderLayers): hidden ones and
/// those in hidden groups left out, a group's opacity passed on to what's in
/// it, clipped layers only while the layer they're clipped to shows.
pub fn render_layers(layers: &[Value], live: Option<&str>) -> Vec<Value> {
    let by_id = |id: &Value| layers.iter().find(|l| id.is_string() && &l["id"] == id);
    let mut out = Vec::new();
    let mut base = false;
    for l in layers {
        if kind_of(l) == "group" {
            continue;
        }
        let mut hidden = truthy(l, "hidden");
        let mut k = 1.0;
        let mut gm: Vec<Value> = Vec::new();
        let mut p = by_id(&l["parent"]);
        let mut n = 0;
        while let Some(g) = p {
            if n >= 32 {
                break;
            }
            if truthy(g, "hidden") {
                hidden = true;
            }
            k *= n0(g, "opacity") / 100.0;
            if g["mask"].is_object() && !truthy(&g["mask"], "off") {
                gm.push(g["mask"].clone());
            }
            p = by_id(&g["parent"]);
            n += 1;
        }
        let shown = !hidden && n0(l, "opacity") * k > 0.0 && (has_content(l) || (live.is_some() && l["id"].as_str() == live));
        let clip = truthy(l, "clip");
        if !clip {
            base = shown;
        } else if !base {
            continue;
        }
        if !shown {
            continue;
        }
        if k == 1.0 && gm.is_empty() {
            out.push(l.clone());
            continue;
        }
        let mut o = l.clone();
        o["opacity"] = json!(n0(l, "opacity") * k);
        if !gm.is_empty() {
            o["groupMasks"] = Value::Array(gm);
            if !l["mask"].is_object() || truthy(&l["mask"], "off") {
                o["mask"] = json!({ "base": 1, "ops": [] });
            }
        }
        out.push(o);
    }
    out
}

// --- brushes ---------------------------------------------------------------------

pub fn pts(op: &Value) -> Vec<[f64; 2]> {
    op["pts"].as_array().map_or_else(Vec::new, |a| a.iter().map(|p| [p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)]).collect())
}

/// A stroke's dabs in oriented pixels: x, y, radius, then the direction the
/// stroke moves there (radians), per dab; a quarter of the brush's width apart.
pub fn stroke_dabs(op: &Value, ow: f64, oh: f64) -> Vec<f32> {
    let r = 0.5f64.max(n0(op, "size") * ow.max(oh));
    let step = 0.75f64.max(r * 0.5);
    let p = pts(op);
    let mut out: Vec<f64> = Vec::new();
    let ang = |i: usize| if i >= 1 && i < p.len() { ((p[i][1] - p[i - 1][1]) * oh).atan2((p[i][0] - p[i - 1][0]) * ow) } else { 0.0 };
    for i in 0..p.len() {
        let (x, y) = (p[i][0] * ow, p[i][1] * oh);
        if i == 0 {
            out.extend([x, y, r, ang(1)]);
            continue;
        }
        let (px, py) = (p[i - 1][0] * ow, p[i - 1][1] * oh);
        let n = 1f64.max(js_round((x - px).hypot(y - py) / step)) as usize;
        let a = ang(i);
        for k in 1..=n {
            let t = k as f64;
            out.extend([px + ((x - px) * t) / n as f64, py + ((y - py) * t) / n as f64, r, a]);
        }
    }
    out.into_iter().map(|v| v as f32).collect()
}

fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Where an op draws, in oriented pixels: [x0, y0, x1, y1]; None for the whole photo.
pub fn op_bounds(op: &Value, ow: f64, oh: f64) -> Option<[f64; 4]> {
    let t = st(op, "t");
    if !stroked(t) {
        let b = if op["clip"].is_object() { selection_bounds(&op["clip"], ow, oh) } else { None }?;
        let pad = if t == "patch" { 0.02 * ow.max(oh) } else { 1.0 };
        return Some([b[0] * ow - pad, b[1] * oh - pad, b[2] * ow + pad, b[3] * oh + pad]);
    }
    let r = 0.5f64.max(n0(op, "size") * ow.max(oh)) + 1.0;
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for [x, y] in pts(op) {
        x0 = x0.min(x * ow);
        x1 = x1.max(x * ow);
        y0 = y0.min(y * oh);
        y1 = y1.max(y * oh);
    }
    Some([x0 - r, y0 - r, x1 + r, y1 + r])
}

/// Text, shape and placed-picture layers: where they draw (oriented px, before the layer's transform).
pub fn raster_bounds(l: &Value, ow: f64, oh: f64) -> Option<[f64; 4]> {
    let kind = kind_of(l);
    if kind == "image" && l["image"].is_object() {
        let i = &l["image"];
        return Some([n0(i, "x0") * ow, n0(i, "y0") * oh, n0(i, "x1") * ow, n0(i, "y1") * oh]);
    }
    if kind == "shape" && l["shape"].is_object() {
        let sh = &l["shape"];
        let pad = if sh["stroke"].is_object() { n0(&sh["stroke"], "width") * ow.max(oh) } else { 0.0 } + 2.0;
        let (x0, x1, y0, y1) = (n0(sh, "x0"), n0(sh, "x1"), n0(sh, "y0"), n0(sh, "y1"));
        return Some([x0.min(x1) * ow - pad, y0.min(y1) * oh - pad, x0.max(x1) * ow + pad, y0.max(y1) * oh + pad]);
    }
    if kind == "text" && l["text"].is_object() {
        let b = crate::raster::text_layout(&l["text"], ow, oh).bx;
        return Some([b[0] - 2.0, b[1] - 2.0, b[2] + 2.0, b[3] + 2.0]);
    }
    None
}

/// A layer's content box in oriented px as shown (after its transform); None for the whole photo.
pub fn layer_bounds(l: &Value, ow: f64, oh: f64) -> Option<[f64; 4]> {
    let kind = kind_of(l);
    if matches!(kind, "photo" | "stamp" | "adjust" | "fill") {
        return None;
    }
    let mut b = if kind == "stretch" && l["stretch"].is_object() { Some(stretch_bounds(&l["stretch"], ow, oh)) } else { raster_bounds(l, ow, oh) };
    for op in ops(l) {
        let ob = op_bounds(op, ow, oh)?;
        b = Some(match b {
            Some(b) => [b[0].min(ob[0]), b[1].min(ob[1]), b[2].max(ob[2]), b[3].max(ob[3])],
            None => ob,
        });
    }
    let mut b = b?;
    if let Some(tf) = tf_of(&l["tf"]) {
        let m = tf_px(&tf, ow, oh);
        b = box_of(&[[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]]].map(|[x, y]| tf_apply(&m, x, y)));
    }
    Some(b)
}

fn box_of(p: &[[f64; 2]]) -> [f64; 4] {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for q in p {
        b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[0]), b[3].max(q[1])];
    }
    b
}

// --- affine transforms (x' = a x + b y + c, y' = d x + e y + f) -------------------

pub type Tf = [f64; 6];
pub const IDENT: Tf = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// A transform that isn't the identity, or None.
pub fn tf_of(v: &Value) -> Option<Tf> {
    let a = v.as_array()?;
    if a.len() < 6 {
        return None;
    }
    let m: Tf = std::array::from_fn(|i| a[i].as_f64().unwrap_or(0.0));
    (!is_ident(&m)).then_some(m)
}
pub fn is_ident(m: &Tf) -> bool {
    m.iter().zip(IDENT).all(|(v, i)| (v - i).abs() < 1e-9)
}
/// A transform kept in long-edge units, in oriented pixels.
pub fn tf_px(tf: &Tf, ow: f64, oh: f64) -> Tf {
    let l = ow.max(oh);
    [tf[0], tf[1], tf[2] * l, tf[3], tf[4], tf[5] * l]
}
pub fn tf_inv(m: &Tf) -> Tf {
    let mut det = m[0] * m[4] - m[1] * m[3];
    if det == 0.0 {
        det = 1e-12;
    }
    let (a, b, d, e) = (m[4] / det, -m[1] / det, -m[3] / det, m[0] / det);
    [a, b, -(a * m[2] + b * m[5]), d, e, -(d * m[2] + e * m[5])]
}
pub fn tf_apply(m: &Tf, x: f64, y: f64) -> [f64; 2] {
    [m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]]
}
pub fn tf_scale(m: &Tf) -> f64 {
    (m[0] * m[4] - m[1] * m[3]).abs().sqrt()
}

// --- pixel stretch -------------------------------------------------------------

pub struct StretchLine {
    pub col: bool,
    pub line: f64,
    pub a0: f64,
    pub a1: f64,
}

pub fn stretch_line(s: &Value, ow: f64, oh: f64) -> StretchLine {
    let col = truthy(s, "col");
    let (size, len) = if col { (ow, oh) } else { (oh, ow) };
    let line = (size - 1.0).min(0f64.max((n0(s, "at") * size + 1e-6).floor())) + 0.5;
    StretchLine { col, line, a0: 0f64.max(num(s, "from", 0.0) * len), a1: len.min(num(s, "to", 1.0) * len) }
}

/// Oriented px -> the pixel on the line it takes its colour from (3x3, row by row).
pub fn stretch_map(s: &Value, ow: f64, oh: f64) -> [f64; 9] {
    let l = stretch_line(s, ow, oh);
    if l.col {
        [0.0, 0.0, l.line, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0, 0.0, 0.0, l.line, 0.0, 0.0, 1.0]
    }
}

pub fn stretch_bounds(s: &Value, ow: f64, oh: f64) -> [f64; 4] {
    let l = stretch_line(s, ow, oh);
    if l.col {
        [l.line - 0.5, l.a0, l.line + 0.5, l.a1]
    } else {
        [l.a0, l.line - 0.5, l.a1, l.line + 0.5]
    }
}

// --- selections ------------------------------------------------------------------

fn shapes(sel: &Value) -> &[Value] {
    sel["shapes"].as_array().map_or(&[], |a| a.as_slice())
}

/// The shape's box in fractions (before the selection's transform).
fn shape_box(sh: &Value, ow: f64, oh: f64) -> [f64; 4] {
    let kind = st(sh, "kind");
    if kind == "poly" || kind == "stroke" {
        let p = pts(sh);
        let l = ow.max(oh);
        let (rx, ry) = if kind == "stroke" { (n0(sh, "size") * l / ow, n0(sh, "size") * l / oh) } else { (0.0, 0.0) };
        let b = box_of(&p);
        return [b[0] - rx, b[1] - ry, b[2] + rx, b[3] + ry];
    }
    let (x0, x1, y0, y1) = (n0(sh, "x0"), n0(sh, "x1"), n0(sh, "y0"), n0(sh, "y1"));
    [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
}

/// Where a selection can be, in fractions: [x0, y0, x1, y1]; None when inverted (anywhere).
pub fn selection_bounds(sel: &Value, ow: f64, oh: f64) -> Option<[f64; 4]> {
    if truthy(sel, "invert") {
        return None;
    }
    let mut b: Option<[f64; 4]> = None;
    for sh in shapes(sel) {
        let s = shape_box(sh, ow, oh);
        let mode = st(sh, "mode");
        b = Some(match b {
            None => s,
            Some(b) if mode == "add" => [b[0].min(s[0]), b[1].min(s[1]), b[2].max(s[2]), b[3].max(s[3])],
            Some(b) if mode == "and" => [b[0].max(s[0]), b[1].max(s[1]), b[2].min(s[2]), b[3].min(s[3])],
            Some(b) => b,
        });
    }
    let mut b = b?;
    if let Some(tf) = tf_of(&sel["tf"]) {
        let m = tf_px(&tf, ow, oh);
        let p = [[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]]].map(|[x, y]| tf_apply(&m, x * ow, y * oh));
        let q = box_of(&p);
        b = [q[0] / ow, q[1] / oh, q[2] / ow, q[3] / oh];
    }
    let f = n0(sel, "feather") * 2.0;
    let l = ow.max(oh);
    Some([b[0] - f * l / ow, b[1] - f * l / oh, b[2] + f * l / ow, b[3] + f * l / oh])
}

fn b64(t: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(t.trim()).ok()
}
fn inflate(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(b).read_to_end(&mut out).ok()?;
    Some(out)
}

/// A selection drawn as W x H coverage (0-255, top row first) over the photo
/// (ow x oh oriented px), as selection.js selectionCanvas draws it on a canvas:
/// each shape's exact area under every pixel (as Chromium's canvas works it
/// out), combined in order, inverted, then feathered.
pub fn selection_alpha(sel: &Value, w: u32, h: u32, ow: f64, oh: f64) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    let m = tf_of(&sel["tf"]).map_or(IDENT, |t| tf_px(&t, ow, oh));
    let (kx, ky) = (w as f64 / ow, h as f64 / oh);
    let ts: Tf = [kx * m[0], kx * m[1], kx * m[2], ky * m[3], ky * m[4], ky * m[5]];
    let mut a = vec![0f32; wu * hu];
    for (i, sh) in shapes(sel).iter().enumerate() {
        let Some(c) = shape_coverage(sh, &ts, w, h, ow, oh) else { continue };
        let mode = st(sh, "mode");
        if i == 0 || mode == "add" {
            for (d, s) in a.iter_mut().zip(&c) {
                *d = s + *d * (1.0 - s);
            }
        } else if mode == "sub" {
            for (d, s) in a.iter_mut().zip(&c) {
                *d *= 1.0 - s;
            }
        } else {
            for (d, s) in a.iter_mut().zip(&c) {
                *d *= s;
            }
        }
    }
    if truthy(sel, "invert") {
        for v in &mut a {
            *v = 1.0 - *v;
        }
    }
    let mut out: Vec<u8> = a.iter().map(|v| (v * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8).collect();
    let blur = n0(sel, "feather") * w.max(h) as f64;
    if blur >= 0.3 {
        out = gaussian_alpha(&out, wu, hu, blur / 2.0);
    }
    out
}

/// One shape's coverage (0-1 per pixel) through the canvas transform `ts`.
fn shape_coverage(sh: &Value, ts: &Tf, w: u32, h: u32, ow: f64, oh: f64) -> Option<Vec<f32>> {
    let kind = st(sh, "kind");
    if kind == "bitmap" {
        return bitmap_coverage(sh, ts, w, h, ow, oh);
    }
    let p = pts(sh);
    let mut polys: Vec<Vec<[f64; 2]>> = Vec::new();
    let (x0, x1, y0, y1) = (n0(sh, "x0"), n0(sh, "x1"), n0(sh, "y0"), n0(sh, "y1"));
    let scale = (ts[0] * ts[4] - ts[1] * ts[3]).abs().sqrt().max(1e-9);
    match kind {
        "rect" => {
            let (l, t, r, b) = (x0.min(x1) * ow, y0.min(y1) * oh, x0.max(x1) * ow, y0.max(y1) * oh);
            polys.push(vec![[l, t], [r, t], [r, b], [l, b]]);
        }
        "ellipse" => polys.push(ellipse((x0 + x1) / 2.0 * ow, (y0 + y1) / 2.0 * oh, (x1 - x0).abs() / 2.0 * ow, (y1 - y0).abs() / 2.0 * oh, scale)),
        "stroke" => {
            let r = n0(sh, "size") * ow.max(oh);
            let q: Vec<[f64; 2]> = p.iter().map(|[x, y]| [x * ow, y * oh]).collect();
            for c in &q {
                polys.push(ellipse(c[0], c[1], r, r, scale));
            }
            for s in q.windows(2) {
                let (dx, dy) = (s[1][0] - s[0][0], s[1][1] - s[0][1]);
                let len = dx.hypot(dy);
                if len == 0.0 {
                    continue;
                }
                let (nx, ny) = (-dy / len * r, dx / len * r);
                polys.push(vec![[s[0][0] + nx, s[0][1] + ny], [s[1][0] + nx, s[1][1] + ny], [s[1][0] - nx, s[1][1] - ny], [s[0][0] - nx, s[0][1] - ny]]);
            }
        }
        _ => polys.push(p.iter().map(|[x, y]| [x * ow, y * oh]).collect()),
    }
    let mut ras = Raster::new(w as usize, h as usize);
    for poly in &polys {
        let mut q: Vec<[f64; 2]> = poly.iter().map(|[x, y]| tf_apply(ts, *x, *y)).collect();
        // Every piece the same way round, so where they overlap they don't cancel out.
        if kind == "stroke" && signed_area(&q) < 0.0 {
            q.reverse();
        }
        for i in 0..q.len() {
            ras.line(q[i], q[(i + 1) % q.len()]);
        }
    }
    Some(ras.coverage())
}

fn signed_area(p: &[[f64; 2]]) -> f64 {
    (0..p.len()).map(|i| {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        a[0] * b[1] - b[0] * a[1]
    }).sum::<f64>() / 2.0
}

/// An ellipse as a polygon fine enough to be within a hundredth of a pixel (at `scale` px per unit).
fn ellipse(cx: f64, cy: f64, rx: f64, ry: f64, scale: f64) -> Vec<[f64; 2]> {
    let r = rx.max(ry) * scale;
    let n = if r < 0.02 { 8 } else { ((std::f64::consts::PI / (1.0 - 0.01 / r.max(0.02)).clamp(-1.0, 1.0).acos()).ceil() as usize).clamp(16, 4096) };
    (0..n).map(|i| {
        let a = i as f64 / n as f64 * std::f64::consts::TAU;
        [cx + a.cos() * rx, cy + a.sin() * ry]
    }).collect()
}

/// Polygon coverage as Chromium's canvas (Skia's supersampler) works it out:
/// four sample lines down each pixel, each covered exactly across, nonzero winding.
struct Raster {
    w: usize,
    h: usize,
    /// x0, y0, x1, y1 (y0 < y1), winding
    edges: Vec<[f64; 5]>,
}

const SUB: usize = 4;

impl Raster {
    fn new(w: usize, h: usize) -> Raster {
        Raster { w, h, edges: Vec::new() }
    }

    fn line(&mut self, a: [f64; 2], b: [f64; 2]) {
        if a[1] == b[1] {
            return;
        }
        self.edges.push(if a[1] < b[1] { [a[0], a[1], b[0], b[1], 1.0] } else { [b[0], b[1], a[0], a[1], -1.0] });
    }

    fn coverage(&mut self) -> Vec<f32> {
        let (w, h) = (self.w, self.h);
        let mut out = vec![0f32; w * h];
        self.edges.sort_by(|a, b| a[1].partial_cmp(&b[1]).unwrap());
        let mut next = 0;
        let mut active: Vec<usize> = Vec::new();
        let mut xs: Vec<(f64, f64)> = Vec::new();
        let wf = w as f64;
        let k = 1.0 / SUB as f32;
        for y in 0..h {
            for i in 0..SUB {
                let ys = y as f64 + (i as f64 + 0.5) / SUB as f64;
                while next < self.edges.len() && self.edges[next][1] <= ys {
                    active.push(next);
                    next += 1;
                }
                active.retain(|e| self.edges[*e][3] > ys);
                xs.clear();
                for e in &active {
                    let [x0, y0, x1, y1, d] = self.edges[*e];
                    if ys < y0 {
                        continue;
                    }
                    xs.push((x0 + (x1 - x0) * (ys - y0) / (y1 - y0), d));
                }
                if xs.len() < 2 {
                    continue;
                }
                xs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                let row = &mut out[y * w..(y + 1) * w];
                let mut wind = 0.0;
                let mut start = 0.0;
                for (x, d) in xs.iter() {
                    let was = wind != 0.0;
                    wind += d;
                    if !was && wind != 0.0 {
                        start = *x;
                    } else if was && wind == 0.0 {
                        let (a, b) = (start.clamp(0.0, wf), x.clamp(0.0, wf));
                        if b > a {
                            let (ai, bi) = (a.floor() as usize, b.floor() as usize);
                            if ai == bi {
                                row[ai] += k * (b - a) as f32;
                            } else {
                                row[ai] += k * (ai as f64 + 1.0 - a) as f32;
                                for v in &mut row[ai + 1..bi] {
                                    *v += k;
                                }
                                if bi < w {
                                    row[bi] += k * (b - bi as f64) as f32;
                                }
                            }
                        }
                    }
                }
            }
        }
        for v in &mut out {
            *v = v.min(1.0);
        }
        out
    }
}

/// A selection image (the magic wand's and the like) scaled smoothly into place.
fn bitmap_coverage(sh: &Value, ts: &Tf, w: u32, h: u32, ow: f64, oh: f64) -> Option<Vec<f32>> {
    use tiny_skia::{Pixmap, PixmapPaint, Transform};
    let (bw, bh) = (n0(sh, "w") as u32, n0(sh, "h") as u32);
    let px = b64(st(sh, "data")).and_then(|d| inflate(&d))?;
    let mut img = Pixmap::new(bw.max(1), bh.max(1))?;
    for (o, a) in img.data_mut().chunks_exact_mut(4).zip(&px) {
        o.copy_from_slice(&[*a, *a, *a, *a]); // white, premultiplied
    }
    let (x0, y0, x1, y1) = (n0(sh, "x0") * ow, n0(sh, "y0") * oh, n0(sh, "x1") * ow, n0(sh, "y1") * oh);
    let t = Transform::from_row(ts[0] as f32, ts[3] as f32, ts[1] as f32, ts[4] as f32, ts[2] as f32, ts[5] as f32);
    let place = Transform::from_row(((x1 - x0) / bw as f64) as f32, 0.0, 0.0, ((y1 - y0) / bh as f64) as f32, x0 as f32, y0 as f32);
    let mut pm = Pixmap::new(w, h)?;
    pm.draw_pixmap(0, 0, img.as_ref(), &PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() }, t.pre_concat(place), None);
    Some(pm.data().chunks_exact(4).map(|p| p[3] as f32 / 255.0).collect())
}

/// A canvas's blur() filter on one channel: three box blurs (as Skia does it),
/// edges fading to clear.
fn gaussian_alpha(a: &[u8], w: usize, h: usize, sigma: f64) -> Vec<u8> {
    let d = (sigma * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5).floor() as usize;
    let mut v: Vec<f64> = a.iter().map(|x| *x as f64).collect();
    if d < 1 {
        return a.to_vec();
    }
    // (size, how far the window starts before the pixel)
    let passes: Vec<(usize, usize)> = if d % 2 == 1 { vec![(d, d / 2); 3] } else { vec![(d, d / 2), (d, d / 2 - 1), (d + 1, d / 2)] };
    let mut line = Vec::new();
    for horizontal in [true, false] {
        let (n, count) = if horizontal { (w, h) } else { (h, w) };
        let at = |i: usize, j: usize| if horizontal { i * w + j } else { j * w + i };
        for i in 0..count {
            line.clear();
            line.extend((0..n).map(|j| v[at(i, j)]));
            for &(size, off) in &passes {
                // running sum over [j - off, j - off + size - 1]
                let mut pre = vec![0f64; n + 1];
                for j in 0..n {
                    pre[j + 1] = pre[j] + line[j];
                }
                let sum = |lo: i64, hi: i64| {
                    let (lo, hi) = (lo.clamp(0, n as i64) as usize, (hi + 1).clamp(0, n as i64) as usize);
                    if hi > lo { pre[hi] - pre[lo] } else { 0.0 }
                };
                for j in 0..n {
                    let lo = j as i64 - off as i64;
                    line[j] = sum(lo, lo + size as i64 - 1) / size as f64;
                }
            }
            for j in 0..n {
                v[at(i, j)] = line[j];
            }
        }
    }
    v.iter().map(|x| (x + 0.5).floor().clamp(0.0, 255.0) as u8).collect()
}

// --- the sidecar -----------------------------------------------------------------

fn r5(v: f64) -> f64 {
    js_round(v * 1e5) / 1e5
}

/// Layers from Flightroom's own fr:Layers value (JSON, deflated, base64, "z:" first).
pub fn layers_from_text(text: &str) -> Vec<Value> {
    if text.is_empty() {
        return Vec::new();
    }
    let json = match text.strip_prefix("z:") {
        Some(t) => match b64(t).and_then(|d| inflate(&d)).and_then(|d| String::from_utf8(d).ok()) {
            Some(j) => j,
            None => return Vec::new(),
        },
        None => text.to_string(),
    };
    let Ok(v) = serde_json::from_str::<Value>(&json) else { return Vec::new() };
    let Some(layers) = v["layers"].as_array() else { return Vec::new() };
    let clips = v["clips"].as_array().cloned().unwrap_or_default();
    let clip_at = |c: &Value| c.as_u64().and_then(|i| clips.get(i as usize).cloned());
    let fix_ops = |list: &Value| -> Value {
        Value::Array(
            list.as_array()
                .map(|a| a.as_slice())
                .unwrap_or(&[])
                .iter()
                .map(|op| {
                    let mut o = op.clone();
                    if let Some(p) = op["pts"].as_array() {
                        o["pts"] = Value::Array(p.chunks_exact(2).map(|c| json!([c[0], c[1]])).collect());
                    }
                    if !op["clip"].is_null() {
                        match clip_at(&op["clip"]) {
                            Some(c) => o["clip"] = c,
                            None => {
                                o.as_object_mut().map(|m| m.remove("clip"));
                            }
                        }
                    }
                    o
                })
                .collect(),
        )
    };
    layers
        .iter()
        .filter(|l| l["ops"].is_array())
        .map(|l| {
            let mut o = l.clone();
            o["ops"] = fix_ops(&l["ops"]);
            if l["mask"].is_object() {
                o["mask"]["ops"] = fix_ops(&l["mask"]["ops"]);
            }
            if let Some(fs) = l["filters"].as_array() {
                o["filters"] = Value::Array(
                    fs.iter()
                        .map(|f| {
                            let mut g = f.clone();
                            if !f["clip"].is_null() {
                                match clip_at(&f["clip"]) {
                                    Some(c) => g["clip"] = c,
                                    None => {
                                        g.as_object_mut().map(|m| m.remove("clip"));
                                    }
                                }
                            }
                            g
                        })
                        .collect(),
                );
            }
            o
        })
        .collect()
}

/// Layers as fr:Layers text (retouch.js layersToText); a selection several strokes share is kept once.
pub fn layers_to_text(layers: &[Value]) -> String {
    if layers.is_empty() {
        return String::new();
    }
    let mut clips: Vec<Value> = Vec::new();
    let mut clip_id = |c: &Value| -> usize {
        match clips.iter().position(|x| x == c) {
            Some(i) => i,
            None => {
                clips.push(c.clone());
                clips.len() - 1
            }
        }
    };
    let fix_ops = |list: &Value, clip_id: &mut dyn FnMut(&Value) -> usize| -> Value {
        Value::Array(
            list.as_array()
                .map(|a| a.as_slice())
                .unwrap_or(&[])
                .iter()
                .map(|op| {
                    let mut o = op.clone();
                    if op["pts"].is_array() {
                        o["pts"] = Value::Array(pts(op).iter().flat_map(|p| [json!(r5(p[0])), json!(r5(p[1]))]).collect());
                    }
                    if op["clip"].is_object() {
                        o["clip"] = json!(clip_id(&op["clip"]));
                    }
                    o
                })
                .collect(),
        )
    };
    let out: Vec<Value> = layers
        .iter()
        .map(|l| {
            let mut o = l.clone();
            o["ops"] = fix_ops(&l["ops"], &mut clip_id);
            if l["mask"].is_object() {
                o["mask"]["ops"] = fix_ops(&l["mask"]["ops"], &mut clip_id);
            }
            if let Some(fs) = l["filters"].as_array() {
                o["filters"] = Value::Array(
                    fs.iter()
                        .map(|f| {
                            let mut g = f.clone();
                            if f["clip"].is_object() {
                                g["clip"] = json!(clip_id(&f["clip"]));
                            }
                            g
                        })
                        .collect(),
                );
            }
            o
        })
        .collect();
    let mut doc = Map::new();
    doc.insert("v".into(), json!(2));
    doc.insert("layers".into(), Value::Array(out));
    doc.insert("clips".into(), Value::Array(clips));
    let text = serde_json::to_string(&Value::Object(doc)).unwrap_or_default();
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
    let _ = e.write_all(text.as_bytes());
    format!("z:{}", base64::engine::general_purpose::STANDARD.encode(e.finish().unwrap_or_default()))
}

/// A part of the photo (sensor px) that a clone or pixel stretch copies from,
/// fetched at about the scale it's shown at.
pub struct SourceRegion {
    pub id: String,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub ow: usize,
    pub oh: usize,
}

/// The parts of the photo (sensor px) that clones, heals and pixel stretches
/// inside `bx` (oriented px) copy from (retouch.js sourceRegions). to_source maps
/// oriented px to photo coordinates (0-1); sw x sh is the sensor size.
#[allow(clippy::too_many_arguments)]
pub fn source_regions(layers: &[Value], ow: f64, oh: f64, sw: f64, sh: f64, to_source: &dyn Fn(f64, f64) -> [f64; 2], bx: [f64; 4], scale: f64, max: usize) -> Vec<SourceRegion> {
    let mut out: Vec<SourceRegion> = Vec::new();
    let add = |out: &mut Vec<SourceRegion>, id: &str, p: &[[f64; 2]]| {
        let xs: Vec<f64> = p.iter().map(|q| q[0] * sw).collect();
        let ys: Vec<f64> = p.iter().map(|q| q[1] * sh).collect();
        let mn = |v: &[f64]| v.iter().cloned().fold(f64::INFINITY, f64::min);
        let mx = |v: &[f64]| v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let sx0 = 0f64.max((mn(&xs) - 16.0).floor());
        let sx1 = sw.min((mx(&xs) + 16.0).ceil());
        let sy0 = 0f64.max((mn(&ys) - 16.0).floor());
        let sy1 = sh.min((mx(&ys) + 16.0).ceil());
        if sx1 - sx0 < 2.0 || sy1 - sy0 < 2.0 {
            return;
        }
        let k = 1f64.min(scale * 1.1);
        out.push(SourceRegion {
            id: id.to_string(),
            x: sx0 as usize,
            y: sy0 as usize,
            w: (sx1 - sx0) as usize,
            h: (sy1 - sy0) as usize,
            ow: 1f64.max(js_round((sx1 - sx0) * k)) as usize,
            oh: 1f64.max(js_round((sy1 - sy0) * k)) as usize,
        });
    };
    for l in layers {
        // The visible box in the layer's own coordinates.
        let mut lb = bx;
        if let Some(tf) = tf_of(&l["tf"]) {
            let inv = tf_inv(&tf_px(&tf, ow, oh));
            lb = box_of(&[[bx[0], bx[1]], [bx[2], bx[1]], [bx[0], bx[3]], [bx[2], bx[3]]].map(|[x, y]| tf_apply(&inv, x, y)));
        }
        let id = st(l, "id");
        if kind_of(l) == "stretch" && l["stretch"].is_object() && out.len() < max {
            let sl = stretch_line(&l["stretch"], ow, oh);
            let (a0, a1) = if sl.col { (sl.a0.max(lb[1]), sl.a1.min(lb[3])) } else { (sl.a0.max(lb[0]), sl.a1.min(lb[2])) };
            if a1 > a0 {
                let mut p = Vec::new();
                for i in 0..=4 {
                    let a = a0 + ((a1 - a0) * i as f64) / 4.0;
                    for d in [-1.0, 1.0] {
                        p.push(if sl.col { to_source(sl.line + d, a) } else { to_source(a, sl.line + d) });
                    }
                }
                add(&mut out, id, &p);
            }
        }
        for op in ops(l) {
            if !sourced(st(op, "t")) || out.len() >= max {
                continue;
            }
            let Some(b) = op_bounds(op, ow, oh) else { continue };
            let size = n0(op, "size");
            let pad = (if size == 0.0 { 0.02 } else { size }) * ow.max(oh) * 0.6 + 4.0;
            let (x0, y0) = ((b[0] - pad).max(lb[0]), (b[1] - pad).max(lb[1]));
            let (x1, y1) = ((b[2] + pad).min(lb[2]), (b[3] + pad).min(lb[3]));
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let (dx, dy) = (n0(op, "dx") * ow, n0(op, "dy") * oh);
            let mut p = Vec::new();
            for i in 0..=4 {
                let t = i as f64 / 4.0;
                for [x, y] in [[x0 + (x1 - x0) * t, y0], [x0 + (x1 - x0) * t, y1], [x0, y0 + (y1 - y0) * t], [x1, y0 + (y1 - y0) * t]] {
                    p.push(to_source(x + dx, y + dy));
                }
            }
            add(&mut out, st(op, "id"), &p);
        }
    }
    out
}

/// How far past its own pixels a layer's styles, filters and feathered mask reach
/// (output px; export.js layerReach). long: the photo's long edge, k: output px per oriented px.
pub fn layer_reach(l: &Value, long: f64, k: f64) -> f64 {
    let style = &l["style"];
    let sty = |key: &str| if style.is_object() { &style[key] } else { &Value::Null };
    let o = |x: &Value| !x.is_null() && x != &Value::Bool(false) && x["on"] != Value::Bool(false);
    let mut styles: f64 = 0.0;
    if o(sty("shadow")) {
        styles = styles.max((n0(sty("shadow"), "distance") + n0(sty("shadow"), "size")) * long);
    }
    if o(sty("glow")) {
        styles = styles.max(n0(sty("glow"), "size") * long);
    }
    if o(sty("stroke")) {
        styles = styles.max(n0(sty("stroke"), "size") * long);
    }
    if o(sty("bevel")) {
        styles = styles.max((n0(sty("bevel"), "size") + n0(sty("bevel"), "soften")) * long);
    }
    if o(sty("satin")) {
        styles = styles.max((n0(sty("satin"), "distance") + n0(sty("satin"), "size")) * long);
    }
    let filters: f64 = l["filters"]
        .as_array()
        .map_or(&[][..], |a| a.as_slice())
        .iter()
        .filter(|x| x["on"] != Value::Bool(false))
        .map(|x| if matches!(st(x, "type"), "radial" | "pinch" | "spherize" | "twirl") { n0(x, "rad") * long } else { filter_reach(x) })
        .sum();
    let smear = if ops(l).iter().any(|op| snapshot(st(op, "t"))) { 8.0 } else { 0.0 };
    let m = &l["mask"];
    let feather = if m.is_object() && !truthy(m, "off") { n0(m, "feather") * long } else { 0.0 };
    (styles * 1.5 + filters + feather) * k + smear
}

// --- adjustment layers (adjust.js) ---------------------------------------------------

pub const ADJUSTMENTS: [&str; 16] = ["brightness", "levels", "curves", "exposure", "vibrance", "hsl", "balance", "bw", "photo", "mixer", "selective", "invert", "posterize", "threshold", "gradmap", "lut"];
const SELECTIVE_COLORS: [&str; 9] = ["reds", "yellows", "greens", "cyans", "blues", "magentas", "whites", "neutrals", "blacks"];

/// Natural cubic spline through points (0-255 both ways), as Photoshop's Curves.
pub fn curve_table(points: &[[f64; 2]]) -> Vec<f32> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    let n = p.len();
    if n < 2 {
        return (0..256).map(|i| (i as f64 / 255.0) as f32).collect();
    }
    let x: Vec<f64> = p.iter().map(|q| q[0]).collect();
    let y: Vec<f64> = p.iter().map(|q| q[1]).collect();
    let nz = |v: f64| if v == 0.0 { 1.0 } else { v };
    let mut m = vec![0f64; n];
    if n > 2 {
        let (mut a, mut b, mut c, mut d) = (vec![0f64; n], vec![0f64; n], vec![0f64; n], vec![0f64; n]);
        for i in 1..n - 1 {
            a[i] = x[i] - x[i - 1];
            b[i] = 2.0 * (x[i + 1] - x[i - 1]);
            c[i] = x[i + 1] - x[i];
            d[i] = 6.0 * ((y[i + 1] - y[i]) / nz(x[i + 1] - x[i]) - (y[i] - y[i - 1]) / nz(x[i] - x[i - 1]));
        }
        for i in 2..n - 1 {
            let w = a[i] / b[i - 1];
            b[i] -= w * c[i - 1];
            d[i] -= w * d[i - 1];
        }
        for i in (1..n - 1).rev() {
            m[i] = (d[i] - c[i] * m[i + 1]) / b[i];
        }
    }
    (0..256)
        .map(|vi| {
            let v = vi as f64;
            let r = if v <= x[0] {
                y[0]
            } else if v >= x[n - 1] {
                y[n - 1]
            } else {
                let mut i = 0;
                while x[i + 1] < v {
                    i += 1;
                }
                let h = nz(x[i + 1] - x[i]);
                let t = (v - x[i]) / h;
                (1.0 - t) * y[i] + t * y[i + 1] + ((((1.0 - t).powi(3) - (1.0 - t)) * m[i] + (t.powi(3) - t) * m[i + 1]) * h * h) / 6.0
            };
            (255f64.min(0f64.max(r)) / 255.0) as f32
        })
        .collect()
}

fn levels_table(l: &Value) -> Vec<f32> {
    let (in0, in1, gamma, out0, out1) = (num(l, "in0", 0.0), num(l, "in1", 255.0), num(l, "gamma", 1.0), num(l, "out0", 0.0), num(l, "out1", 255.0));
    (0..256)
        .map(|v| {
            let t = 1f64.min(0f64.max((v as f64 - in0) / 1f64.max(in1 - in0)));
            ((out0 + (out1 - out0) * t.powf(1.0 / 0.01f64.max(gamma))) / 255.0) as f32
        })
        .collect()
}

fn curve_pts(v: &Value) -> Vec<[f64; 2]> {
    v.as_array().map_or_else(|| vec![[0.0, 0.0], [255.0, 255.0]], |a| a.iter().map(|p| [p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)]).collect())
}

/// The adjustment's lookup texture (RGBA bytes), or None: Levels and Curves
/// 256 x 1; Color Lookup its 3D table as n slices of n x n side by side.
pub fn adjustment_lut(adj: &Value) -> Option<(u32, u32, Vec<u8>)> {
    let t = st(adj, "type");
    if t == "lut" {
        let n = adj["lut"]["n"].as_u64()? as usize;
        let rgb = b64(adj["lut"]["data"].as_str()?)?;
        if rgb.len() != n * n * n * 3 {
            return None;
        }
        let mut out = vec![0u8; n * n * n * 4];
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let src = ((b * n + g) * n + r) * 3;
                    let dst = (g * n * n + b * n + r) * 4;
                    out[dst..dst + 3].copy_from_slice(&rgb[src..src + 3]);
                    out[dst + 3] = 255;
                }
            }
        }
        return Some(((n * n) as u32, n as u32, out));
    }
    if t != "levels" && t != "curves" {
        return None;
    }
    let tab = |v: &Value| if t == "levels" { levels_table(v) } else { curve_table(&curve_pts(v)) };
    let m = tab(&adj["rgb"]);
    let ch = [tab(&adj["r"]), tab(&adj["g"]), tab(&adj["b"])];
    let at = |tab: &[f32], v: f32| {
        let f = v as f64 * 255.0;
        let i = 254f64.min(f.floor()) as usize;
        tab[i] as f64 + (tab[i + 1] as f64 - tab[i] as f64) * (f - i as f64)
    };
    let mut out = vec![0u8; 256 * 4];
    for v in 0..256 {
        for c in 0..3 {
            out[v * 4 + c] = (at(&ch[c], m[v]) * 255.0 + 0.5).floor() as u8;
        }
        out[v * 4 + 3] = 255;
    }
    Some((256, 1, out))
}

/// The shader's view of an adjustment: its type number and 48 values.
pub fn adjustment_uniforms(adj: &Value) -> (f64, Vec<f64>) {
    let mut p = vec![0f64; 48];
    let mut set = |i: usize, v: &[f64]| {
        for (k, x) in v.iter().enumerate() {
            p[i * 4 + k] = (*x as f32) as f64;
        }
    };
    let g = |k: &str| n0(adj, k);
    let flag = |k: &str| if truthy(adj, k) { 1.0 } else { 0.0 };
    let t = st(adj, "type");
    let div = |v: Vec<f64>| v.into_iter().map(|x| x / 100.0).collect::<Vec<f64>>();
    match t {
        "brightness" => set(0, &[g("brightness") / 100.0, g("contrast") / 100.0]),
        "exposure" => set(0, &[g("exposure"), g("offset"), g("gamma")]),
        "vibrance" => set(0, &[g("vibrance") / 100.0, g("saturation") / 100.0]),
        "hsl" => set(0, &[g("hue") / 360.0, g("sat") / 100.0, g("light") / 100.0, flag("colorize")]),
        "balance" => {
            let mut a = div(nums(adj, "shadows", &[0.0; 3]));
            a.push(flag("preserve"));
            set(0, &a);
            set(1, &div(nums(adj, "mid", &[0.0; 3])));
            set(2, &div(nums(adj, "highlights", &[0.0; 3])));
        }
        "bw" => {
            set(0, &[g("reds") / 100.0, g("yellows") / 100.0, g("greens") / 100.0, g("cyans") / 100.0]);
            set(1, &[g("blues") / 100.0, g("magentas") / 100.0, flag("tint")]);
            set(2, &nums(adj, "tintColor", &[0.88, 0.78, 0.6]));
        }
        "photo" => {
            let mut a = nums(adj, "color", &[0.925, 0.541, 0.0]);
            a.push(g("density") / 100.0);
            set(0, &a);
            set(1, &[flag("preserve")]);
        }
        "mixer" => {
            let rows = &adj["rows"];
            set(0, &div(nums(rows, "r", &[100.0, 0.0, 0.0, 0.0])));
            set(1, &div(nums(rows, "g", &[0.0, 100.0, 0.0, 0.0])));
            set(2, &div(nums(rows, "b", &[0.0, 0.0, 100.0, 0.0])));
            set(3, &[flag("mono")]);
        }
        "selective" => {
            for (i, k) in SELECTIVE_COLORS.iter().enumerate() {
                set(i, &div(nums(&adj["cmyk"], k, &[0.0; 4])));
            }
            set(9, &[flag("absolute")]);
        }
        "posterize" => set(0, &[g("levels")]),
        "threshold" => set(0, &[g("level") / 255.0]),
        "gradmap" => {
            let (c0, c1) = (nums(adj, "c0", &[0.0; 3]), nums(adj, "c1", &[1.0; 3]));
            let rev = truthy(adj, "reverse");
            set(0, if rev { &c1 } else { &c0 });
            set(1, if rev { &c0 } else { &c1 });
        }
        "lut" => set(0, &[adj["lut"]["n"].as_f64().unwrap_or(0.0)]),
        _ => {}
    }
    (ADJUSTMENTS.iter().position(|k| *k == t).map_or(-1.0, |i| i as f64), p)
}

// --- filters (filters.js) ----------------------------------------------------------

#[derive(Default, Debug)]
pub struct FilterPlan {
    pub blur: f64,
    pub boxr: f64,
    pub max: f64,
    pub min: f64,
    pub motion: Option<(f64, f64)>,
    pub fx: f64,
    pub p: Vec<f64>,
}

/// How a filter runs: its blur first (photo px) when it needs one, then the FX pass.
pub fn filter_plan(f: &Value) -> FilterPlan {
    let g = |k: &str| n0(f, k);
    let fp = |fx: f64, p: Vec<f64>| FilterPlan { fx, p, ..Default::default() };
    let blur = |b: f64, fx: f64, p: Vec<f64>| FilterPlan { blur: b, fx, p, ..Default::default() };
    match st(f, "type") {
        "blur" => blur(0.8, 1.0, vec![]),
        "blurMore" => blur(1.8, 1.0, vec![]),
        "gaussian" => blur(g("radius"), 1.0, vec![]),
        "box" => FilterPlan { boxr: g("radius"), fx: 1.0, ..Default::default() },
        "motion" => FilterPlan { motion: Some((g("distance"), g("angle"))), fx: 1.0, ..Default::default() },
        "field" => blur(g("blur"), 1.0, vec![]),
        "tiltshift" => blur(g("blur"), 2.0, vec![g("pos") / 100.0, g("focus") / 100.0, g("trans") / 100.0, g("angle")]),
        "iris" => blur(g("blur"), 3.0, vec![g("x") / 100.0, g("y") / 100.0, g("size") / 100.0, g("trans") / 100.0]),
        "unsharp" => blur(g("radius"), 4.0, vec![g("amount") / 100.0, g("threshold") / 255.0]),
        "smart" => blur(g("radius"), 4.0, vec![g("amount") / 100.0, g("noise") / 2550.0]),
        "sharpen" => blur(0.7, 4.0, vec![0.6, 0.0]),
        "sharpenMore" => blur(0.9, 4.0, vec![1.4, 0.0]),
        "highpass" => blur(g("radius"), 5.0, vec![]),
        "maximum" => FilterPlan { max: g("radius"), fx: 1.0, ..Default::default() },
        "minimum" => FilterPlan { min: g("radius"), fx: 1.0, ..Default::default() },
        "surface" => fp(6.0, vec![g("radius"), g("threshold") / 255.0]),
        "despeckle" => fp(6.0, vec![2.0, 0.08]),
        "reduce" => fp(6.0, vec![2.0 + g("strength"), 0.03 + (g("strength") / 10.0) * 0.12 * (1.0 - g("detail") / 200.0)]),
        "median" => fp(7.0, vec![g("radius"), 0.0]),
        "dust" => fp(7.0, vec![g("radius"), g("threshold") / 255.0 + 1e-4]),
        "mosaic" => fp(8.0, vec![g("cell")]),
        "crystallize" => fp(9.0, vec![g("cell")]),
        "halftone" => fp(10.0, vec![g("radius")]),
        "pinch" => fp(11.0, vec![g("amount") / 100.0]),
        "spherize" => fp(12.0, vec![g("amount") / 100.0]),
        "twirl" => fp(13.0, vec![g("angle")]),
        "ripple" => fp(14.0, vec![g("amount") / 100.0, f["size"].as_str().and_then(|s| s.parse().ok()).unwrap_or_else(|| g("size"))]),
        "wave" => fp(15.0, vec![g("length"), g("amp"), g("angle")]),
        "radial" => fp(16.0, vec![g("amount"), if st(f, "method") == "zoom" { 1.0 } else { 0.0 }]),
        "noise" => fp(17.0, vec![g("amount") / 100.0, if st(f, "dist") == "gaussian" { 1.0 } else { 0.0 }, if truthy(f, "mono") { 1.0 } else { 0.0 }]),
        "clouds" => fp(18.0, vec![g("scale")]),
        "flare" => fp(19.0, vec![g("bright") / 100.0, g("x") / 100.0, g("y") / 100.0]),
        "emboss" => fp(20.0, vec![g("angle"), g("height"), g("amount") / 100.0]),
        "edges" => fp(21.0, vec![]),
        "solarize" => fp(22.0, vec![]),
        "oil" => fp(23.0, vec![g("radius") * 1.5]),
        "diffuse" => fp(24.0, vec![2.0]),
        _ => fp(0.0, vec![]),
    }
}

/// How far (photo px) a filter reaches for its pixels: export tiles leave that much room.
pub fn filter_reach(f: &Value) -> f64 {
    let g = |k: &str| n0(f, k);
    match st(f, "type") {
        "blur" => 3.0,
        "blurMore" => 6.0,
        "gaussian" | "highpass" | "unsharp" | "smart" => g("radius") * 3.0,
        "box" | "surface" | "median" | "dust" | "maximum" | "minimum" | "oil" => g("radius") * 2.0,
        "motion" => g("distance"),
        "tiltshift" | "iris" | "field" => g("blur") * 3.0,
        "mosaic" | "crystallize" => g("cell") * 2.0,
        "halftone" => g("radius") * 2.0,
        "wave" => g("amp"),
        "ripple" => g("amount").abs() * 0.1 + 10.0,
        "reduce" => 12.0,
        _ => 4.0,
    }
}

// --- editing (retouch.js newLayer/nextName/toLayer, selection.js inSelection,
// moveSelection, selectionOutline): what Retouch's tools need ---------------------

/// Layers painted on directly (others are painted through their mask).
pub fn paintable(kind: &str) -> bool {
    matches!(kind, "pixel" | "photo" | "stamp" | "image")
}

/// "Name n" with the next free n among the layers.
pub fn next_name(layers: &[Value], base: &str) -> String {
    let pre = format!("{base} ");
    let n = layers
        .iter()
        .filter_map(|l| l["name"].as_str()?.strip_prefix(&pre)?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    format!("{base} {}", n + 1)
}

/// A new layer as retouch.js newLayer makes it; `extra`'s keys are added.
pub fn new_layer(layers: &[Value], id: String, name: Option<String>, kind: &str, extra: Value) -> Value {
    let mut l = json!({
        "id": id,
        "name": name.unwrap_or_else(|| next_name(layers, "Layer")),
        "kind": kind, "hidden": false, "opacity": 100, "fill": 100,
        "blend": if kind == "group" { "pass" } else { "normal" },
        "ops": [],
    });
    if let (Some(o), Value::Object(e)) = (l.as_object_mut(), extra) {
        o.extend(e);
    }
    l
}

/// Layers in a group (any depth).
pub fn in_group<'a>(layers: &'a [Value], group: &str) -> Vec<&'a Value> {
    let mut ids: Vec<String> = vec![group.to_string()];
    loop {
        let more: Vec<String> = layers
            .iter()
            .filter(|l| l["parent"].as_str().is_some_and(|p| ids.iter().any(|i| i == p)))
            .filter_map(|l| l["id"].as_str().map(String::from))
            .filter(|id| !ids.contains(id))
            .collect();
        if more.is_empty() {
            break;
        }
        ids.extend(more);
    }
    layers.iter().filter(|l| l["id"].as_str().is_some_and(|i| i != group && ids.iter().any(|x| x == i))).collect()
}

pub fn tf_mul(a: &Tf, b: &Tf) -> Tf {
    [
        a[0] * b[0] + a[1] * b[3],
        a[0] * b[1] + a[1] * b[4],
        a[0] * b[2] + a[1] * b[5] + a[2],
        a[3] * b[0] + a[4] * b[3],
        a[3] * b[1] + a[4] * b[4],
        a[3] * b[2] + a[4] * b[5] + a[5],
    ]
}
/// Oriented px back to long-edge units (as layers keep them).
pub fn tf_units(m: &Tf, ow: f64, oh: f64) -> Tf {
    let l = ow.max(oh);
    [m[0], m[1], m[2] / l, m[3], m[4], m[5] / l]
}
/// Scale (sx, sy) and turn (degrees) about (cx, cy).
pub fn tf_about(cx: f64, cy: f64, sx: f64, sy: f64, deg: f64) -> Tf {
    let (s, c) = deg.to_radians().sin_cos();
    let lin = [c * sx, -s * sy, 0.0, s * sx, c * sy, 0.0];
    let [px, py] = tf_apply(&lin, cx, cy);
    [lin[0], lin[1], cx - px, lin[3], lin[4], cy - py]
}

/// A point on the photo (fractions) in a layer's own coordinates (before its transform).
pub fn to_layer(l: &Value, x: f64, y: f64, ow: f64, oh: f64) -> [f64; 2] {
    match tf_of(&l["tf"]) {
        None => [x, y],
        Some(tf) => {
            let [lx, ly] = tf_apply(&tf_inv(&tf_px(&tf, ow, oh)), x * ow, y * oh);
            [lx / ow, ly / oh]
        }
    }
}

fn dist_to_seg(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((px - ax) * dx + (py - ay) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    ((px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)).sqrt()
}

/// Whether a point (fractions) is in the selection (its hard edge).
pub fn in_selection(sel: &Value, mut x: f64, mut y: f64, ow: f64, oh: f64) -> bool {
    if let Some(tf) = tf_of(&sel["tf"]) {
        let [lx, ly] = tf_apply(&tf_inv(&tf_px(&tf, ow, oh)), x * ow, y * oh);
        x = lx / ow;
        y = ly / oh;
    }
    let mut inside = false;
    for (i, sh) in shapes(sel).iter().enumerate() {
        let (x0, x1, y0, y1) = (n0(sh, "x0"), n0(sh, "x1"), n0(sh, "y0"), n0(sh, "y1"));
        let hit = match st(sh, "kind") {
            "rect" => x >= x0.min(x1) && x <= x0.max(x1) && y >= y0.min(y1) && y <= y0.max(y1),
            "ellipse" => {
                let (rx, ry) = ((x1 - x0).abs() / 2.0, (y1 - y0).abs() / 2.0);
                rx > 0.0 && ry > 0.0 && ((x - (x0 + x1) / 2.0) / rx).powi(2) + ((y - (y0 + y1) / 2.0) / ry).powi(2) <= 1.0
            }
            "bitmap" => {
                let (u, v) = ((x - x0) / (x1 - x0), (y - y0) / (y1 - y0));
                (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) && {
                    let a = selection_alpha(&json!({ "shapes": [sh], "invert": false, "feather": 0 }), 64.max((ow / 8.0) as u32), 64.max((oh / 8.0) as u32), ow, oh);
                    let (w, h) = (64.max((ow / 8.0) as u32) as f64, 64.max((oh / 8.0) as u32) as f64);
                    a[((y * h).floor().clamp(0.0, h - 1.0) * w + (x * w).floor().clamp(0.0, w - 1.0)) as usize] >= 128
                }
            }
            "stroke" => {
                let r = n0(sh, "size") * ow.max(oh);
                let p = pts(sh);
                p.iter().enumerate().any(|(j, a)| {
                    let b = p.get(j + 1).unwrap_or(a);
                    dist_to_seg(x * ow, y * oh, a[0] * ow, a[1] * oh, b[0] * ow, b[1] * oh) <= r
                })
            }
            _ => {
                let p = pts(sh);
                let mut hit = false;
                let mut b = p.len().wrapping_sub(1);
                for a in 0..p.len() {
                    let ([xa, ya], [xb, yb]) = (p[a], p[b]);
                    if (ya > y) != (yb > y) && x < (xb - xa) * (y - ya) / (yb - ya) + xa {
                        hit = !hit;
                    }
                    b = a;
                }
                hit
            }
        };
        let mode = st(sh, "mode");
        inside = if i == 0 || mode == "add" {
            inside || hit
        } else if mode == "sub" {
            inside && !hit
        } else {
            inside && hit
        };
    }
    if truthy(sel, "invert") {
        !inside
    } else {
        inside
    }
}

/// The selection moved by dx, dy (fractions).
pub fn move_selection(sel: &Value, dx: f64, dy: f64, ow: f64, oh: f64) -> Value {
    let l = ow.max(oh);
    let m = tf_mul(&[1.0, 0.0, dx * ow / l, 0.0, 1.0, dy * oh / l], &tf_of(&sel["tf"]).unwrap_or(IDENT));
    let mut s = sel.clone();
    s["tf"] = json!(m);
    s
}

/// The selection's outline as lines of fractions: exact for rectangles,
/// ellipses and lassos; traced from a picture of it otherwise (segments).
pub fn selection_outline(sel: &Value, ow: f64, oh: f64) -> Vec<Vec<[f64; 2]>> {
    let m = tf_of(&sel["tf"]).map(|t| tf_px(&t, ow, oh));
    let tf = |p: Vec<[f64; 2]>| -> Vec<[f64; 2]> {
        match &m {
            Some(m) => p.into_iter().map(|[x, y]| { let q = tf_apply(m, x * ow, y * oh); [q[0] / ow, q[1] / oh] }).collect(),
            None => p,
        }
    };
    let sh = shapes(sel);
    let vector = sh.iter().all(|s| matches!(st(s, "kind"), "rect" | "ellipse" | "poly"));
    if vector && !truthy(sel, "invert") && sh.iter().all(|s| st(s, "mode") == "add" || sh.len() == 1) {
        return sh
            .iter()
            .map(|s| {
                let (x0, x1, y0, y1) = (n0(s, "x0"), n0(s, "x1"), n0(s, "y0"), n0(s, "y1"));
                tf(match st(s, "kind") {
                    "poly" => {
                        let mut p = pts(s);
                        if let Some(f) = p.first().copied() {
                            p.push(f);
                        }
                        p
                    }
                    "rect" => vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]],
                    _ => (0..=64)
                        .map(|i| {
                            let a = i as f64 / 64.0 * std::f64::consts::TAU;
                            [(x0 + x1) / 2.0 + a.cos() * (x1 - x0).abs() / 2.0, (y0 + y1) / 2.0 + a.sin() * (y1 - y0).abs() / 2.0]
                        })
                        .collect(),
                })
            })
            .collect();
    }
    // Traced: the edges between pixels in and out.
    let k = 768.0 / ow.max(oh);
    let (w, h) = ((ow * k).round().max(8.0) as usize, (oh * k).round().max(8.0) as usize);
    let mut flat = sel.clone();
    flat["feather"] = json!(0);
    let a = selection_alpha(&flat, w as u32, h as u32, ow, oh);
    let at = |x: isize, y: isize| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && a[y as usize * w + x as usize] >= 128;
    let mut out = Vec::new();
    for y in 0..=h as isize {
        for x in 0..=w as isize {
            let here = at(x, y);
            if here != at(x - 1, y) {
                out.push(vec![[x as f64 / w as f64, y as f64 / h as f64], [x as f64 / w as f64, (y + 1) as f64 / h as f64]]);
            }
            if here != at(x, y - 1) {
                out.push(vec![[x as f64 / w as f64, y as f64 / h as f64], [(x + 1) as f64 / w as f64, y as f64 / h as f64]]);
            }
        }
    }
    out
}

/// Combines a new selection with the current one: "new", "add", "sub", "and".
pub fn combine_selection(cur: Option<&Value>, next: Value, mode: &str, ow: f64, oh: f64) -> Option<Value> {
    let Some(cur) = cur.filter(|_| mode != "new") else {
        return (mode != "sub").then_some(next);
    };
    let mixed = cur["tf"].is_array() || truthy(cur, "invert") || next["tf"].is_array() || truthy(&next, "invert") || n0(cur, "feather") != n0(&next, "feather");
    if mixed {
        // Worked out as a picture.
        let k = 2048.0 / ow.max(oh);
        let (w, h) = ((ow * k).round().max(8.0) as u32, (oh * k).round().max(8.0) as u32);
        let (a, b) = (selection_alpha(cur, w, h, ow, oh), selection_alpha(&next, w, h, ow, oh));
        let v: Vec<u8> = a
            .iter()
            .zip(&b)
            .map(|(&x, &y)| match mode {
                "add" => x.max(y),
                "sub" => x.min(255 - y),
                _ => x.min(y),
            })
            .collect();
        return bitmap_selection(&v, w, h);
    }
    let mut s = cur.clone();
    let mut add: Vec<Value> = shapes(&next).to_vec();
    if let Some(f) = add.first_mut() {
        f["mode"] = json!(mode);
    }
    if let Some(a) = s["shapes"].as_array_mut() {
        a.extend(add);
    }
    Some(s)
}

/// A selection made of one picture (W x H coverage over the photo), cropped to what's in it.
pub fn bitmap_selection(v: &[u8], w: u32, h: u32) -> Option<Value> {
    let (wu, hu) = (w as usize, h as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (wu, hu, 0usize, 0usize);
    for y in 0..hu {
        for x in 0..wu {
            if v[y * wu + x] > 0 {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    if x0 > x1 {
        return None;
    }
    let (cw, ch) = (x1 - x0 + 1, y1 - y0 + 1);
    let mut out = Vec::with_capacity(cw * ch);
    for y in y0..=y1 {
        out.extend_from_slice(&v[y * wu + x0..y * wu + x1 + 1]);
    }
    let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
    std::io::Write::write_all(&mut enc, &out).ok()?;
    let data = base64::engine::general_purpose::STANDARD.encode(enc.finish().ok()?);
    let (fx, fy) = (1.0 / w as f64, 1.0 / h as f64);
    Some(json!({ "shapes": [{
        "mode": "add", "kind": "bitmap", "w": cw, "h": ch, "data": data,
        "x0": x0 as f64 * fx, "y0": y0 as f64 * fy, "x1": (x1 + 1) as f64 * fx, "y1": (y1 + 1) as f64 * fy,
    }], "invert": false, "feather": 0 }))
}

/// Where a spot heal copies from (retouch.js findSpotSource): the nearby patch
/// whose surroundings best match the spot's own. `rgba`: the upright, uncropped
/// photo, w x h, top row first. Returns the offset as fractions.
pub fn find_spot_source(op: &Value, rgba: &[u8], w: u32, h: u32) -> (f64, f64) {
    let mut o = op.clone();
    o["t"] = json!("heal");
    let (wf, hf) = (w as f64, h as f64);
    let Some([bx0, by0, bx1, by1]) = op_bounds(&o, wf, hf) else {
        return (0.02, 0.0);
    };
    let (cx, cy) = ((bx0 + bx1) / 2.0, (by0 + by1) / 2.0);
    let rad = ((bx1 - bx0).max(by1 - by0) / 2.0).max(2.0);
    let px = |x: f64, y: f64| -> Option<[f64; 3]> {
        let (xi, yi) = (x.round(), y.round());
        if xi < 0.0 || yi < 0.0 || xi >= wf || yi >= hf {
            return None;
        }
        let i = (yi as usize * w as usize + xi as usize) * 4;
        Some([rgba[i] as f64, rgba[i + 1] as f64, rgba[i + 2] as f64])
    };
    let mut ring = Vec::new();
    let mut inner = Vec::new();
    for k in 0..32 {
        let a = k as f64 / 32.0 * std::f64::consts::TAU;
        ring.push([a.cos() * rad * 1.3, a.sin() * rad * 1.3]);
        if k % 2 == 0 {
            inner.push([a.cos() * rad * 0.6, a.sin() * rad * 0.6]);
        }
    }
    let ring_at: Vec<_> = ring.iter().map(|[dx, dy]| px(cx + dx, cy + dy)).collect();
    let mut best: Option<(f64, f64, f64)> = None;
    for dist in [2.2, 3.0, 4.2] {
        for k in 0..16 {
            let a = k as f64 / 16.0 * std::f64::consts::TAU;
            let (ox, oy) = (a.cos() * rad * dist, a.sin() * rad * dist);
            let (mut score, mut n, mut bad) = (0.0, 0, false);
            for (i, [dx, dy]) in ring.iter().enumerate() {
                let Some(s) = px(cx + ox + dx, cy + oy + dy) else {
                    bad = true;
                    break;
                };
                let Some(d) = ring_at[i] else { continue };
                score += (d[0] - s[0]).powi(2) + (d[1] - s[1]).powi(2) + (d[2] - s[2]).powi(2);
                n += 1;
            }
            if bad || n == 0 {
                continue;
            }
            let vals: Vec<[f64; 3]> = inner.iter().filter_map(|[dx, dy]| px(cx + ox + dx, cy + oy + dy)).collect();
            let nv = vals.len().max(1) as f64;
            let mean = vals.iter().map(|v| v[0] + v[1] + v[2]).sum::<f64>() / (nv * 3.0);
            let busy = vals.iter().map(|v| ((v[0] + v[1] + v[2]) / 3.0 - mean).powi(2)).sum::<f64>() / nv;
            let score = score / n as f64 + busy * 0.5 + dist * 20.0;
            if best.is_none_or(|b| score < b.0) {
                best = Some((score, ox, oy));
            }
        }
    }
    match best {
        Some((_, ox, oy)) => (ox / wf, oy / hf),
        None => (rad * 2.5 / wf, 0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dabs_are_spaced_a_quarter_brush_apart() {
        let op = json!({ "t": "paint", "size": 0.01, "pts": [[0.1, 0.1], [0.2, 0.1]] });
        let d = stroke_dabs(&op, 1000.0, 500.0);
        // r = 10 px, step 5 px, 100 px -> 20 dabs after the first
        assert_eq!(d.len(), 4 * 21);
        assert_eq!(&d[..4], &[100.0, 50.0, 10.0, 0.0]);
        assert_eq!(d[d.len() - 4], 200.0);
    }

    #[test]
    fn sidecar_text_goes_both_ways() {
        let sel = json!({ "shapes": [{ "mode": "add", "kind": "rect", "x0": 0.1, "y0": 0.1, "x1": 0.4, "y1": 0.3 }], "invert": false, "feather": 0 });
        let layers = vec![json!({ "id": "a", "name": "Layer 1", "kind": "pixel", "opacity": 100, "blend": "normal", "ops": [
            { "t": "paint", "size": 0.02, "pts": [[0.1, 0.2], [0.3, 0.4]], "clip": sel },
            { "t": "fill", "color": [1, 0, 0], "clip": sel },
        ] })];
        let text = layers_to_text(&layers);
        assert!(text.starts_with("z:"));
        let back = layers_from_text(&text);
        assert_eq!(back[0]["ops"][0]["pts"], json!([[0.1, 0.2], [0.3, 0.4]]));
        assert_eq!(back[0]["ops"][1]["clip"], sel);
    }

    #[test]
    fn curves_match_photoshops_spline() {
        let t = curve_table(&[[0.0, 0.0], [255.0, 255.0]]);
        assert!((t[128] - 128.0 / 255.0).abs() < 1e-6);
        let t = curve_table(&[[0.0, 0.0], [128.0, 160.0], [255.0, 255.0]]);
        assert!((t[128] - 160.0 / 255.0).abs() < 1e-6);
        assert!(t[64] > 64.0 / 255.0);
    }

    #[test]
    fn a_rectangle_selection_is_filled() {
        let sel = json!({ "shapes": [{ "mode": "add", "kind": "rect", "x0": 0.25, "y0": 0.25, "x1": 0.75, "y1": 0.75 }] });
        let a = selection_alpha(&sel, 8, 8, 8.0, 8.0);
        assert_eq!(a[0], 0);
        assert_eq!(a[3 * 8 + 3], 255);
        let inv = selection_alpha(&json!({ "shapes": sel["shapes"], "invert": true }), 8, 8, 8.0, 8.0);
        assert_eq!(inv[0], 255);
    }
}

#[cfg(test)]
mod chrome {
    /// FR4_SELCHK=dir with cases.json and chrome.json (canvas pictures from Chromium): how far apart.
    #[test]
    #[ignore]
    fn selections_match_chromes_canvas() {
        let dir = std::path::PathBuf::from(std::env::var("FR4_SELCHK").expect("FR4_SELCHK"));
        let cases: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("cases.json")).unwrap()).unwrap();
        let want: Vec<Vec<u8>> = serde_json::from_slice(&std::fs::read(dir.join("chrome.json")).unwrap()).unwrap();
        for (c, w) in cases.as_array().unwrap().iter().zip(&want) {
            let (ww, hh) = (c["W"].as_u64().unwrap() as u32, c["H"].as_u64().unwrap() as u32);
            let got = super::selection_alpha(&c["sel"], ww, hh, c["ow"].as_f64().unwrap(), c["oh"].as_f64().unwrap());
            let d: Vec<i32> = got.iter().zip(w).map(|(a, b)| (*a as i32 - *b as i32).abs()).collect();
            let max = d.iter().max().unwrap();
            let over = d.iter().filter(|v| **v > 2).count();
            let mean = d.iter().sum::<i32>() as f64 / d.len() as f64;
            eprintln!("max {max} over2 {over} mean {mean:.3}");
        }
    }
}
