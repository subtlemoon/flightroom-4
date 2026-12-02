//! Masks (3.x src/develop/masks.js): each mask's shape drawn as a greyscale
//! image of the upright, uncropped photo (MASK_EDGE on the long side), and the
//! numbers the develop pass needs for it (renderer.js maskUniforms).
//!
//! 3.x draws the shapes with a 2D canvas; this draws them the same way by hand:
//! 8-bit pixels sampled at their centres, gradients between colour stops,
//! brush dabs blended one at a time, and parts joined with lighten / multiply.

use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

pub const MAX_MASKS: usize = 16;
/// Long edge of the mask images the renderer uses.
pub const MASK_EDGE: f64 = 2048.0;

/// Lightroom's mask sliders (masks.js LOCAL_SECTIONS): key, section, default.
pub const LOCAL: [(&str, &str, f64); 21] = [
    ("exposure", "tone", 0.0),
    ("contrast", "tone", 0.0),
    ("highlights", "tone", 0.0),
    ("shadows", "tone", 0.0),
    ("whites", "tone", 0.0),
    ("blacks", "tone", 0.0),
    ("temp", "color", 0.0),
    ("tint", "color", 0.0),
    ("hue", "color", 0.0),
    ("saturation", "color", 0.0),
    ("texture", "effects", 0.0),
    ("clarity", "effects", 0.0),
    ("dehaze", "effects", 0.0),
    ("glow", "effects", 0.0),
    ("grain", "effects", 0.0),
    ("grainSize", "effects", 25.0),
    ("grainRough", "effects", 50.0),
    ("sharpness", "detail", 0.0),
    ("noise", "detail", 0.0),
    ("moire", "detail", 0.0),
    ("defringe", "detail", 0.0),
];

fn local(k: &str) -> (&'static str, f64) {
    LOCAL.iter().find(|l| l.0 == k).map_or(("", 0.0), |l| (l.1, l.2))
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// A mask's slider value, the default when its section's eye is off (`adjOf`).
pub fn adj_of(m: &Value, k: &str) -> f64 {
    let (section, def) = local(k);
    if truthy(&m["off"][section]) {
        return def;
    }
    num(&m["adj"][k]).unwrap_or(def)
}

/// The masks drawn: the shown ones, at most 16.
pub fn shown(masks: &[Value]) -> Vec<&Value> {
    masks.iter().filter(|m| !truthy(&m["hidden"])).take(MAX_MASKS).collect()
}

/// The mask's luminance range part, if any.
pub fn lum_range(m: &Value) -> Option<&Value> {
    m["parts"].as_array()?.iter().find(|p| p["type"] == "luminance")
}

/// A fully saturated colour of this hue (degrees), components summing to 1 (renderer.js hueRgb).
pub fn hue_rgb(h: f64) -> [f64; 3] {
    let f = |n: f64| {
        let k = (n + h / 60.0) % 6.0;
        1.0 - 0f64.max(k.min(4.0 - k).min(1.0))
    };
    let c = [f(5.0), f(3.0), f(1.0)];
    let sum = c[0] + c[1] + c[2];
    c.map(|v| v / sum)
}

/// A mask's shape: W x H greyscale.
#[derive(Clone)]
pub struct Raster {
    pub w: u32,
    pub h: u32,
    pub data: Arc<Vec<u8>>,
}

/// The size of the mask images for a photo of this (oriented) size.
pub fn raster_size(ow: f64, oh: f64) -> (u32, u32) {
    let s = MASK_EDGE / ow.max(oh);
    (8f64.max((ow * s).round()) as u32, 8f64.max((oh * s).round()) as u32)
}

/// Mask images made before, by mask id, with the parts they were made from.
#[derive(Default)]
pub struct Rasters {
    made: HashMap<String, (String, Raster)>,
    ai: HashMap<String, Arc<Vec<u8>>>,
}

impl Rasters {
    pub fn get(&mut self, m: &Value, ow: f64, oh: f64) -> Raster {
        let (w, h) = raster_size(ow, oh);
        let id = m["id"].as_str().unwrap_or("").to_string();
        let key = format!("{w}x{h}|{}", m["parts"]);
        if let Some((k, r)) = self.made.get(&id) {
            if *k == key {
                return r.clone();
            }
        }
        let empty = Vec::new();
        let parts = m["parts"].as_array().unwrap_or(&empty);
        let data = composite(parts, w as usize, h as usize, &mut self.ai);
        let r = Raster { w, h, data: Arc::new(data) };
        if self.made.len() > 24 {
            self.made.clear();
        }
        if self.ai.len() > 16 {
            self.ai.clear();
        }
        self.made.insert(id, (key, r.clone()));
        r
    }

    pub fn clear(&mut self) {
        self.made.clear();
        self.ai.clear();
    }
}

fn f(p: &Value, k: &str, d: f64) -> f64 {
    num(&p[k]).unwrap_or(d)
}

/// To 8 bits as the canvas stores it.
fn q(v: f64) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

fn draw_linear(p: &Value, w: usize, h: usize) -> Vec<u8> {
    let (x0, y0) = (f(p, "x0", 0.5) * w as f64, f(p, "y0", 0.3) * h as f64);
    let (x1, y1) = (f(p, "x1", 0.5) * w as f64, f(p, "y1", 0.7) * h as f64);
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len2 = dx * dx + dy * dy;
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            // A gradient of no length: the last colour everywhere.
            let t = if len2 > 0.0 { (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0) } else { 1.0 };
            out[y * w + x] = q(1.0 - t);
        }
    }
    out
}

fn draw_radial(p: &Value, w: usize, h: usize) -> Vec<u8> {
    let (cx, cy) = (f(p, "cx", 0.5) * w as f64, f(p, "cy", 0.5) * h as f64);
    let rx = 1e-3f64.max(f(p, "rx", 0.2) * w as f64);
    let ry = 1e-3f64.max(f(p, "ry", 0.2) * h as f64);
    let a = f(p, "angle", 0.0).to_radians();
    let (sin, cos) = a.sin_cos();
    let inner = 0.999f64.min(1.0 - f(p, "feather", 50.0) / 100.0);
    let (c0, c1) = if truthy(&p["invert"]) { (0.0, 1.0) } else { (1.0, 0.0) };
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
            // Back through the rotation, then the scale.
            let (u, v) = ((dx * cos + dy * sin) / rx, (-dx * sin + dy * cos) / ry);
            let t = (u * u + v * v).sqrt();
            let c = if t <= inner {
                c0
            } else if t >= 1.0 {
                c1
            } else {
                c0 + (c1 - c0) * (t - inner) / (1.0 - inner)
            };
            out[y * w + x] = q(c);
        }
    }
    out
}

/// Brush dabs along each stroke, a quarter of the brush size apart (masks.js drawStroke).
fn draw_brush(p: &Value, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let (wf, hf) = (w as f64, h as f64);
    for st in p["strokes"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let r = 0.5f64.max(f(st, "size", 0.02) * wf.max(hf));
        let hard = 0.99f64.min(1.0 - f(st, "feather", 50.0) / 100.0);
        let a = f(st, "flow", 100.0) / 100.0;
        let color: f64 = if truthy(&st["erase"]) { 0.0 } else { 255.0 };
        let mut dab = |x: f64, y: f64| {
            let (x0, y0) = ((x - r).floor().max(0.0) as usize, (y - r).floor().max(0.0) as usize);
            let (x1, y1) = (((x + r).ceil() as usize).min(w), ((y + r).ceil() as usize).min(h));
            for j in y0..y1 {
                for i in x0..x1 {
                    let (px, py) = (i as f64 + 0.5, j as f64 + 0.5);
                    // fillRect covers the dab's square only.
                    if px < x - r || px >= x + r || py < y - r || py >= y + r {
                        continue;
                    }
                    let t = ((px - x).hypot(py - y) / r).min(1.0);
                    let al = if t <= hard { a } else { a * (1.0 - (t - hard) / (1.0 - hard)) };
                    let al8 = (al * 255.0).round();
                    if al8 <= 0.0 {
                        continue;
                    }
                    let d = &mut out[j * w + i];
                    *d = ((color * al8 + *d as f64 * (255.0 - al8)) / 255.0).round() as u8;
                }
            }
        };
        let pts: Vec<[f64; 2]> = st["pts"]
            .as_array()
            .map(|a| a.iter().map(|q| [num(&q[0]).unwrap_or(0.0) * wf, num(&q[1]).unwrap_or(0.0) * hf]).collect())
            .unwrap_or_default();
        let step = 1f64.max(r * 0.25);
        for (i, &[x, y]) in pts.iter().enumerate() {
            if i == 0 {
                dab(x, y);
                continue;
            }
            let [px, py] = pts[i - 1];
            let n = 1f64.max(((x - px).hypot(y - py) / step).ceil()) as usize;
            for k in 1..=n {
                let t = k as f64 / n as f64;
                dab(px + (x - px) * t, py + (y - py) * t);
            }
        }
    }
    out
}

/// An AI selection's own image (deflated, base64), unpacked.
fn ai_image(p: &Value, cache: &mut HashMap<String, Arc<Vec<u8>>>) -> Option<Arc<Vec<u8>>> {
    let text = p["data"].as_str()?;
    if let Some(d) = cache.get(text) {
        return Some(d.clone());
    }
    let packed = b64(text)?;
    let mut px = Vec::new();
    if flate2::read::DeflateDecoder::new(&packed[..]).read_to_end(&mut px).is_err() {
        px.clear();
        flate2::read::ZlibDecoder::new(&packed[..]).read_to_end(&mut px).ok()?;
    }
    let d = Arc::new(px);
    cache.insert(text.to_string(), d.clone());
    Some(d)
}

fn b64(t: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let s: Vec<u8> = t.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for ch in s.chunks(4) {
        let mut n = 0u32;
        for (i, c) in ch.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if ch.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if ch.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// The AI image drawn at w x h (as drawImage does: the same pixels at the same
/// size, else bilinear from pixel centres).
fn draw_ai(p: &Value, w: usize, h: usize, cache: &mut HashMap<String, Arc<Vec<u8>>>) -> Vec<u8> {
    let (sw, sh) = (f(p, "w", 0.0) as usize, f(p, "h", 0.0) as usize);
    let Some(src) = ai_image(p, cache).filter(|d| sw > 0 && sh > 0 && d.len() >= sw * sh) else {
        return vec![0; w * h];
    };
    if sw == w && sh == h {
        return src[..w * h].to_vec();
    }
    let mut out = vec![0u8; w * h];
    let (kx, ky) = (sw as f64 / w as f64, sh as f64 / h as f64);
    for y in 0..h {
        let fy = ((y as f64 + 0.5) * ky - 0.5).clamp(0.0, (sh - 1) as f64);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..w {
            let fx = ((x as f64 + 0.5) * kx - 0.5).clamp(0.0, (sw - 1) as f64);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            let g = |xx: usize, yy: usize| src[yy * sw + xx] as f64;
            let top = g(x0, y0) + (g(x1, y0) - g(x0, y0)) * tx;
            let bot = g(x0, y1) + (g(x1, y1) - g(x0, y1)) * tx;
            out[y * w + x] = (top + (bot - top) * ty).round() as u8;
        }
    }
    out
}

/// The mask's parts joined (masks.js composite): added parts lighten, subtracted
/// ones multiply by their inverse, intersected ones multiply. A mask of only a
/// luminance range is the whole photo (the range narrows it when drawn).
pub fn composite(parts: &[Value], w: usize, h: usize, ai: &mut HashMap<String, Arc<Vec<u8>>>) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let mut any = false;
    for p in parts {
        let ty = p["type"].as_str().unwrap_or("");
        if ty == "luminance" || p["placed"] == Value::Bool(false) {
            continue;
        }
        let layer = match ty {
            "brush" => draw_brush(p, w, h),
            "ai" => draw_ai(p, w, h, ai),
            "linear" => draw_linear(p, w, h),
            "radial" => draw_radial(p, w, h),
            _ => vec![0; w * h],
        };
        let mode = p["mode"].as_str().unwrap_or("add");
        let mul = |a: u8, b: u8| ((a as u32 * b as u32) as f64 / 255.0).round() as u8;
        for (d, s) in out.iter_mut().zip(&layer) {
            *d = match mode {
                "subtract" => mul(*d, 255 - *s),
                "intersect" if any => mul(*d, *s),
                _ => (*d).max(*s),
            };
        }
        any = true;
    }
    if !any && parts.iter().any(|p| p["type"] == "luminance") {
        out.fill(255);
    }
    out
}

/// What the develop pass needs for each mask (renderer.js maskUniforms), as
/// 16 vec4s per name: uMA..uMF, uMP, uMQ, uMR, uMS.
pub fn uniforms(masks: &[&Value], ow: f64, oh: f64) -> Vec<(&'static str, Vec<f32>)> {
    let names = ["uMA", "uMB", "uMC", "uMD", "uME", "uMF", "uMP", "uMQ", "uMR", "uMS"];
    let mut arr: Vec<Vec<f32>> = names.iter().map(|_| vec![0f32; MAX_MASKS * 4]).collect();
    let grain_px = |size: f64| (0.5 + (size / 100.0) * 3.5) * 1f64.max(ow.max(oh) / 4000.0);
    for (i, m) in masks.iter().enumerate() {
        let a = |k: &str| adj_of(m, k);
        let g = |k: &str| a(k) / 100.0;
        let mut set = |n: usize, v: [f64; 4]| {
            for (c, x) in v.iter().enumerate() {
                arr[n][i * 4 + c] = *x as f32;
            }
        };
        set(0, [a("exposure"), g("contrast"), g("highlights"), g("shadows")]);
        set(1, [g("whites"), g("blacks"), g("texture"), g("clarity")]);
        set(2, [g("dehaze"), g("saturation"), g("temp"), g("tint")]);
        set(3, [g("hue"), g("sharpness"), g("noise"), num(&m["amount"]).unwrap_or(100.0) / 100.0]);
        set(4, [g("grain"), g("grain") * grain_px(a("grainSize")), g("grain") * g("grainRough"), 0f64.max(g("moire"))]);
        let tint = if m["tint"].is_object() && !truthy(&m["off"]["color"]) {
            let t = &m["tint"];
            let sat = f(t, "sat", 0.0) / 100.0;
            hue_rgb(f(t, "hue", 0.0)).map(|c| (c - 1.0 / 3.0) * sat)
        } else {
            [0.0; 3]
        };
        set(5, [g("defringe"), tint[0], tint[1], tint[2]]);
        let point = m["point"].is_object() && !truthy(&m["off"]["point"]);
        if point {
            let pc = &m["point"];
            let d = |k: &str, def: f64| num(&pc[k]).unwrap_or(def);
            set(6, [d("h", f64::NAN), d("s", f64::NAN), d("v", f64::NAN), 1.0]);
            set(7, [d("hue", 0.0) * 0.6, d("sat", 0.0) / 100.0, d("lum", 0.0) / 100.0, 0.04 + (d("range", 50.0) / 100.0) * 0.4]);
        }
        let curve = m["curve"].is_object() && !truthy(&m["off"]["curve"]);
        let variance = if point { num(&m["point"]["variance"]).unwrap_or(50.0) / 100.0 } else { 0.0 };
        set(9, [variance, if curve { 1.0 } else { 0.0 }, num(&m["refineSat"]).unwrap_or(100.0) / 100.0, g("glow")]);
        let inv = if truthy(&m["invert"]) { 2.0 } else { 0.0 };
        set(8, match lum_range(m) {
            Some(lr) => [f(lr, "lo", 0.0) / 100.0, f(lr, "hi", 50.0) / 100.0, f(lr, "smooth", 20.0) / 100.0, 1.0 + inv],
            None => [0.0, 1.0, 0.0, inv],
        });
    }
    names.into_iter().zip(arr).collect()
}

/// A mask's own curves (fr Curve section) as the four channels, or none.
pub fn curves(m: &Value) -> Option<[Vec<[f64; 2]>; 4]> {
    if !m["curve"].is_object() || truthy(&m["off"]["curve"]) {
        return None;
    }
    let c = &m["curve"];
    Some(["curve", "curveR", "curveG", "curveB"].map(|k| {
        c[k].as_array()
            .map(|a| a.iter().map(|q| [num(&q[0]).unwrap_or(0.0), num(&q[1]).unwrap_or(0.0)]).collect())
            .unwrap_or_else(|| vec![[0.0, 0.0], [255.0, 255.0]])
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sizes_follow_3x() {
        assert_eq!(raster_size(8256.0, 5504.0), (2048, 1365));
        assert_eq!(raster_size(10.0, 10.0), (2048, 2048));
    }

    #[test]
    fn parts_join_like_the_canvas() {
        let mut ai = HashMap::new();
        let lin = json!({"type": "linear", "mode": "add", "x0": 0.0, "y0": 0.5, "x1": 1.0, "y1": 0.5});
        let out = composite(&[lin.clone()], 16, 8, &mut ai);
        assert!(out[0] > 240 && out[15] < 15);
        let sub = json!({"type": "radial", "mode": "subtract", "cx": 0.0, "cy": 0.5, "rx": 0.3, "ry": 0.6, "feather": 0});
        let out2 = composite(&[lin, sub], 16, 8, &mut ai);
        assert_eq!(out2[4 * 16], 0);
        let only = composite(&[json!({"type": "luminance", "mode": "intersect", "lo": 0, "hi": 50, "smooth": 20})], 4, 4, &mut ai);
        assert!(only.iter().all(|v| *v == 255));
    }

    #[test]
    fn off_sections_use_defaults() {
        let m = json!({"adj": {"exposure": 1.5, "grainSize": 60}, "off": {"tone": true}});
        assert_eq!(adj_of(&m, "exposure"), 0.0);
        assert_eq!(adj_of(&m, "grainSize"), 60.0);
        assert_eq!(adj_of(&json!({}), "grainRough"), 50.0);
    }

    #[test]
    fn hue_rgb_sums_to_one() {
        let c = hue_rgb(40.0);
        assert!((c.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        assert_eq!(hue_rgb(0.0), [1.0, 0.0, 0.0]);
    }
}
