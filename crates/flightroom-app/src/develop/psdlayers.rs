//! A Photoshop document's layers, as core's psd.rs describes them, made into
//! Retouch's own (3.x src/develop/psdlayers.js): type layers become text
//! layers (when this computer has the font), pixel layers become picture
//! layers whose pixels stay in the document ("psd:<layer>", raster.rs),
//! adjustment layers become Retouch's live ones, Solid Color fills become fill
//! layers, groups stay groups, and layer masks become masks. Blend mode,
//! opacity, fill, clipping, visibility and layer styles come along.

use super::retouch::{new_adjustment, ADJUSTMENTS};
use serde_json::{json, Value};
use std::collections::HashMap;

/// A layer mask's grey pixels: width, height, bytes.
pub type Grey = (usize, usize, Vec<u8>);

/// Retouch's text defaults (raster.js TEXT_DEFAULT).
fn text_default() -> Value {
    json!({ "text": "Text", "font": "Arial", "size": 0.05, "color": [1, 1, 1], "bold": false, "italic": false, "underline": false,
        "align": "left", "tracking": 0, "leading": 1.2, "x": 0.1, "y": 0.1 })
}

/// Whether a type layer drawn as Retouch's text would look like Photoshop's: the
/// font is here, and the widest line comes out about as wide as Photoshop drew it.
fn text_matches(t: &Value, rect: &Value, long: f64) -> bool {
    if !flightroom_engine::raster::has_font(t["font"].as_str().unwrap_or("")) {
        return false;
    }
    let size = t["size"].as_f64().unwrap_or(0.0);
    let Some(r) = rect.as_array().filter(|r| r.len() == 4) else { return true };
    if t["boxed"].as_bool() == Some(true) || size == 0.0 || long == 0.0 || !t["tf"].is_null() {
        return true;
    }
    let mut tt = t.clone();
    tt["x"] = json!(0);
    tt["y"] = json!(0);
    let lay = flightroom_engine::raster::text_layout(&tt, long, long);
    let w = lay.lines.iter().map(|l| l.2).fold(0f64, f64::max);
    let drawn = r[2].as_f64().unwrap_or(0.0) - r[0].as_f64().unwrap_or(0.0);
    !(drawn > 4.0 && w > 4.0) || (w / drawn - 1.0).abs() < 0.12
}

/// An adjustment's settings over Retouch's defaults for its kind (None: one Retouch doesn't have).
fn adjustment(a: &Value) -> Option<Value> {
    let t = a["type"].as_str()?;
    ADJUSTMENTS.iter().find(|x| x.0 == t)?;
    let mut out = new_adjustment(t);
    for (k, v) in a.as_object()? {
        out[k] = v.clone();
    }
    // Colorize's hue is 0-360 in Photoshop; Retouch's slider runs -180 to 180 (the same colours).
    if t == "hsl" {
        if let Some(h) = out["hue"].as_f64().filter(|h| *h > 180.0) {
            out["hue"] = json!(h - 360.0);
        }
    }
    Some(out)
}

/// A selection shape made of a grey picture over `rect` (selection.js bitmapShape).
fn bitmap_shape(px: &[u8], w: usize, h: usize, rect: [f64; 4]) -> Option<Value> {
    use base64::Engine;
    let (mut x0, mut y0, mut x1, mut y1) = (w as isize, h as isize, -1isize, -1isize);
    for y in 0..h {
        for x in 0..w {
            if px[y * w + x] > 2 {
                x0 = x0.min(x as isize);
                x1 = x1.max(x as isize);
                y0 = y0.min(y as isize);
                y1 = y1.max(y as isize);
            }
        }
    }
    if x1 < 0 {
        return None;
    }
    let (x0, y0) = ((x0 - 1).max(0) as usize, (y0 - 1).max(0) as usize);
    let (x1, y1) = ((x1 + 1).min(w as isize - 1) as usize, (y1 + 1).min(h as isize - 1) as usize);
    let (cw, ch) = (x1 - x0 + 1, y1 - y0 + 1);
    let mut out = Vec::with_capacity(cw * ch);
    for y in y0..=y1 {
        out.extend_from_slice(&px[y * w + x0..y * w + x1 + 1]);
    }
    let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
    std::io::Write::write_all(&mut enc, &out).ok()?;
    let data = base64::engine::general_purpose::STANDARD.encode(enc.finish().ok()?);
    let (fx, fy) = ((rect[2] - rect[0]) / w as f64, (rect[3] - rect[1]) / h as f64);
    Some(json!({
        "mode": "add", "kind": "bitmap", "w": cw, "h": ch, "data": data,
        "x0": rect[0] + x0 as f64 * fx, "y0": rect[1] + y0 as f64 * fy,
        "x1": rect[0] + (x1 + 1) as f64 * fx, "y1": rect[1] + (y1 + 1) as f64 * fy,
    }))
}

fn rect4(v: &Value) -> [f64; 4] {
    let a = |i: usize, d: f64| v.get(i).and_then(Value::as_f64).unwrap_or(d);
    [a(0, 0.0), a(1, 0.0), a(2, 1.0), a(3, 1.0)]
}

/// A layer mask from its grey pixels (psdlayers.js maskFrom): Photoshop's mask is a
/// picture over a rectangle with everything outside shown or hidden; Retouch's
/// starts all shown or hidden and fills the rest through a selection of the picture.
fn mask_from(m: &Value, grey: Option<&Grey>, id: &mut dyn FnMut() -> String) -> Value {
    let off = m["off"].as_bool().unwrap_or(false);
    let def = m["default"].as_f64().unwrap_or(0.0);
    let Some((w, h, px)) = grey else { return json!({ "base": if def >= 128.0 { 1 } else { 0 }, "ops": [], "off": off }) };
    let hide_inside = def >= 128.0;
    let vals: Vec<u8> = if hide_inside { px.iter().map(|v| 255 - v).collect() } else { px.clone() };
    let ops = match bitmap_shape(&vals, *w, *h, rect4(&m["rect"])) {
        Some(sh) => json!([{ "id": id(), "t": "fill", "color": if hide_inside { [0, 0, 0] } else { [1, 1, 1] }, "opacity": 100,
            "clip": { "shapes": [sh], "invert": false, "feather": 0 } }]),
        None => json!([]),
    };
    json!({ "base": if hide_inside { 1 } else { 0 }, "ops": ops, "off": off })
}

/// A vector mask (shape layers' outline): the shape shown, through a selection of its outlines.
fn vector_mask(v: &Value, id: &mut dyn FnMut() -> String) -> Value {
    let invert = v["invert"].as_bool().unwrap_or(false);
    let shapes: Vec<Value> = v["paths"]
        .as_array()
        .map(|ps| ps.iter().filter(|p| p.as_array().is_some_and(|a| a.len() >= 3)).map(|p| json!({ "mode": "add", "kind": "poly", "pts": p })).collect())
        .unwrap_or_default();
    let ops = if shapes.is_empty() {
        json!([])
    } else {
        json!([{ "id": id(), "t": "fill", "color": if invert { [0, 0, 0] } else { [1, 1, 1] }, "opacity": 100,
            "clip": { "shapes": shapes, "invert": false, "feather": 0 } }])
    };
    json!({ "base": if invert { 1 } else { 0 }, "ops": ops })
}

/// Retouch layers (bottom first) for a described document, and what didn't come
/// along. `mask(index)` gives a layer's mask pixels.
pub fn psd_layers(psd: &Value, mask: &dyn Fn(usize) -> Option<Grey>, id: &mut dyn FnMut() -> String) -> (Vec<Value>, Vec<String>) {
    let mut groups: HashMap<String, String> = HashMap::new();
    let mut group_id = |g: &Value, id: &mut dyn FnMut() -> String| -> Option<String> {
        if g.is_null() {
            return None;
        }
        let k = g.to_string();
        Some(groups.entry(k).or_insert_with(id).clone())
    };
    let long = psd["w"].as_f64().unwrap_or(0.0).max(psd["h"].as_f64().unwrap_or(0.0));
    let mut out = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let mut notes: Vec<String> = psd["notes"].as_array().map(|n| n.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default();
    for e in psd["layers"].as_array().into_iter().flatten() {
        let kind = e["kind"].as_str().unwrap_or("image");
        let lid = if kind == "group" { group_id(&e["id"], id).unwrap_or_else(|| id()) } else { id() };
        let mut l = json!({
            "id": lid, "name": e["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("Layer"), "kind": kind,
            "hidden": e["hidden"].as_bool().unwrap_or(false),
            "opacity": e["opacity"].as_f64().unwrap_or(100.0), "fill": e["fill"].as_f64().unwrap_or(100.0),
            "blend": e["blend"].as_str().unwrap_or(if kind == "group" { "pass" } else { "normal" }), "ops": [],
        });
        if let Some(p) = group_id(&e["parent"], id) {
            l["parent"] = json!(p);
        }
        if e["clip"].as_bool() == Some(true) {
            l["clip"] = json!(true);
        }
        let text = e.get("text").filter(|t| t.is_object());
        if kind == "adjust" {
            match adjustment(&e["adj"]) {
                Some(a) => l["adj"] = a,
                None => {
                    let what = e["adj"]["type"].as_str().unwrap_or("an adjustment");
                    notes.push(format!("{what} adjustment layer \"{}\"", l["name"].as_str().unwrap_or("")));
                    continue;
                }
            }
        } else if kind == "fill" {
            l["fillDef"] = json!({ "type": "solid", "color": e["color"] });
        } else if let Some(t) = text.filter(|t| text_matches(t, &e["rect"], long)) {
            // A type layer: editable text again.
            let mut tx = text_default();
            for (k, v) in t.as_object().unwrap() {
                if k != "tf" && k != "boxed" {
                    tx[k] = v.clone();
                }
            }
            l["kind"] = json!("text");
            l["text"] = tx;
            if !t["tf"].is_null() {
                l["tf"] = t["tf"].clone();
            }
        } else if kind == "image" {
            if let Some(f) = text.and_then(|t| t["font"].as_str()) {
                if !missing.iter().any(|m| m == f) {
                    missing.push(f.to_string());
                }
            }
            let r = rect4(&e["rect"]);
            let size = &e["size"];
            l["image"] = json!({ "src": format!("psd:{}", e["index"]), "w": size[0], "h": size[1], "x0": r[0], "y0": r[1], "x1": r[2], "y1": r[3] });
        }
        if e["mask"].is_object() {
            let grey = e["index"].as_u64().and_then(|i| mask(i as usize));
            l["mask"] = mask_from(&e["mask"], grey.as_ref(), id);
        } else if e["vector"].is_object() {
            l["mask"] = vector_mask(&e["vector"], id);
        }
        if !e["style"].is_null() {
            l["style"] = e["style"].clone();
        }
        out.push(l);
    }
    if !missing.is_empty() {
        notes.insert(0, format!("editable type in {} (not installed on this computer, so it stays exactly as Photoshop drew it)", missing.join(", ")));
    }
    (out, notes)
}

/// A layer's mask from the document, at most `edge` px on its long side (3.x develop.rs psd_part).
pub fn mask_grey(bytes: &[u8], i: usize, edge: usize) -> Option<Grey> {
    let doc = flightroom_core::psd::Doc::parse(bytes).ok()?;
    let l = doc.layers.get(i)?;
    let (w, h, grey) = doc.mask_grey(l).ok()??;
    let (dw, dh) = flightroom_core::raw::shrunk_size(w, h, edge);
    if (dw, dh) == (w, h) {
        return Some((w, h, grey));
    }
    let (xw, yw) = (flightroom_core::raw::weights(w, dw), flightroom_core::raw::weights(h, dh));
    let mut out = vec![0u8; dw * dh];
    for (oy, row) in out.chunks_exact_mut(dw).enumerate() {
        for (ox, o) in row.iter_mut().enumerate() {
            let mut a = 0f32;
            for &(sy, wy) in &yw[oy] {
                for &(sx, wx) in &xw[ox] {
                    a += grey[sy * w + sx] as f32 * wx * wy;
                }
            }
            *o = a.round().clamp(0.0, 255.0) as u8;
        }
    }
    Some((dw, dh, out))
}

/// New layer ids, as masking's: the time in base 36 and a count.
pub fn ids() -> impl FnMut() -> String {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let mut n = 0u64;
    let b36 = |mut v: u64| {
        let mut s = Vec::new();
        loop {
            s.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(v % 36) as usize]);
            v /= 36;
            if v == 0 {
                break;
            }
        }
        s.reverse();
        String::from_utf8(s).unwrap()
    };
    move || {
        n += 1;
        format!("{}p{}", b36(ms), b36(n))
    }
}
