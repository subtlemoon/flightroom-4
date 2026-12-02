//! Checks 4.0's renderer against a recording of 3.x's (parity/rig.js): the
//! settings read from the sidecar, every draw's uniforms and every table sent
//! to the graphics card, then the finished picture.

use crate::color::as_shot_temp_tint;
use crate::gpu::{Fmt, Gpu};
use crate::info::Info;
use crate::params::Settings;
use crate::render::{export_size, mat, parse_frame, Geometry, LV, Logged, Renderer};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

pub struct Report {
    /// Differences found in what was drawn (empty: the same draws, uniforms and tables as 3.x).
    pub calls: Vec<String>,
    pub w: u32,
    pub h: u32,
    pub max: u32,
    pub changed: usize,
    pub over_one: usize,
    pub pixels: Vec<u8>,
    pub ms: u128,
    /// For grain, which comes from a sine hash that differs between graphics
    /// chips (in 3.x too): the largest difference in a channel's mean (levels),
    /// and in its fine detail (mean squared step to the next pixel), as a ratio - 1.
    pub mean: f64,
    pub detail: f64,
}

/// Grain's statistics: per channel mean and mean squared horizontal step.
fn stats(px: &[u8], w: usize, h: usize) -> [[f64; 2]; 3] {
    let mut out = [[0.0; 2]; 3];
    for c in 0..3 {
        let (mut sum, mut hf) = (0.0, 0.0);
        for y in 0..h {
            for x in 0..w {
                let v = px[(y * w + x) * 4 + c] as f64;
                sum += v;
                if x + 1 < w {
                    let d = px[(y * w + x + 1) * 4 + c] as f64 - v;
                    hf += d * d;
                }
            }
        }
        out[c] = [sum / (w * h) as f64, hf / ((w - 1) * h) as f64];
    }
    out
}

/// A table's floats; 8-bit data (mask images) as their values 0-255.
fn f32s(bin: &[u8], d: &Value) -> Option<Vec<f32>> {
    let off = d["off"].as_u64()? as usize;
    let len = d["len"].as_u64()? as usize;
    match d["type"].as_str()? {
        "f32" => Some(bin[off..off + len * 4].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()),
        "u8" => Some(bin[off..off + len].iter().map(|v| *v as f32).collect()),
        _ => None,
    }
}

/// Mask images may be off by this many levels (3.x draws them with a canvas,
/// whose gradients and brush blending round a little differently).
pub const MASK_LEVELS: f32 = 2.0;

/// 3.x's log in the renderer's terms: draws (textures by size and format) and float tables.
fn recorded(log: &[Value], bin: &[u8]) -> Vec<Logged> {
    let mut size: HashMap<u64, (u32, u32, Fmt)> = HashMap::new();
    let mut out = Vec::new();
    let n = |e: &Value, k: &str| e[k].as_u64().unwrap_or(0) as u32;
    for e in log {
        let id = e["id"].as_u64().unwrap_or(0);
        let fmt = || Fmt::parse(e["fmt"].as_str().unwrap_or("")).unwrap_or(Fmt::Rgba16f);
        match e["op"].as_str().unwrap_or("") {
            "tex" => {
                size.insert(id, (n(e, "w"), n(e, "h"), fmt()));
                if let Some(d) = f32s(bin, &e["data"]) {
                    out.push(Logged::Data { tex: (n(e, "w"), n(e, "h"), fmt()), rect: [0, 0, n(e, "w"), n(e, "h")], data: d });
                }
            }
            "target" => {
                size.insert(id, (n(e, "w"), n(e, "h"), fmt()));
            }
            "upload" => {
                if let Some(d) = f32s(bin, &e["data"]) {
                    out.push(Logged::Data { tex: size[&id], rect: [n(e, "x"), n(e, "y"), n(e, "w"), n(e, "h")], data: d });
                }
            }
            "draw" => {
                let target = size[&e["target"].as_u64().unwrap_or(0)];
                let mut u: Vec<(String, LV)> = Vec::new();
                for (k, v) in e["u"].as_object().unwrap() {
                    let lv = match v {
                        Value::Number(x) => LV::N(vec![x.as_f64().unwrap() as f32]),
                        Value::Array(a) => LV::N(a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect()),
                        Value::Object(o) => {
                            let (w, h, f) = size[&o["tex"].as_u64().unwrap()];
                            LV::T(w, h, f)
                        }
                        _ => continue,
                    };
                    u.push((k.clone(), lv));
                }
                out.push(Logged::Draw { name: e["name"].as_str().unwrap_or("").into(), target, u });
            }
            _ => {}
        }
    }
    out
}

fn ulps(a: f32, b: f32) -> u32 {
    if a == b {
        return 0;
    }
    if a.is_nan() || b.is_nan() || a.signum() != b.signum() {
        return u32::MAX;
    }
    (a.to_bits() as i64 - b.to_bits() as i64).unsigned_abs() as u32
}

/// How far apart two float lists are: the largest difference in f32 steps, and where.
fn worst(a: &[f32], b: &[f32]) -> Option<(u32, usize)> {
    if a.len() != b.len() {
        return Some((u32::MAX, usize::MAX));
    }
    let mut w: Option<(u32, usize)> = None;
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        // Values within 1e-7 of zero count as equal (a sum that lands at 0 one way and 1e-9 the other).
        if (x - y).abs() < 1e-7 {
            continue;
        }
        let u = ulps(*x, *y);
        if u > 0 && w.map_or(true, |(m, _)| u > m) {
            w = Some((u, i));
        }
    }
    w
}

/// Differences in what was drawn; `tol` = f32 steps a value may be off.
pub fn compare(mine: &[Logged], theirs: &[Logged], tol: u32) -> Vec<String> {
    let mut out = Vec::new();
    let draws = |l: &[Logged]| -> Vec<Logged> { l.iter().filter(|x| matches!(x, Logged::Draw { .. })).cloned().collect() };
    let datas = |l: &[Logged]| -> Vec<Logged> { l.iter().filter(|x| matches!(x, Logged::Data { .. })).cloned().collect() };
    let (a, b) = (draws(mine), draws(theirs));
    if a.len() != b.len() {
        let names = |l: &[Logged]| l.iter().map(|x| if let Logged::Draw { name, .. } = x { name.clone() } else { String::new() }).collect::<Vec<_>>().join(" ");
        out.push(format!("{} draws, 3.x made {}: {} / {}", a.len(), b.len(), names(&a), names(&b)));
    }
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        let (Logged::Draw { name: n1, target: t1, u: u1 }, Logged::Draw { name: n2, target: t2, u: u2 }) = (x, y) else { continue };
        if n1 != n2 || t1 != t2 {
            out.push(format!("draw {i}: {n1} into {t1:?}, 3.x drew {n2} into {t2:?}"));
            continue;
        }
        let mine: HashMap<&str, &LV> = u1.iter().map(|(k, v)| (k.as_str(), v)).collect();
        for (k, v) in u2 {
            match (mine.get(k.as_str()), v) {
                (None, _) => out.push(format!("draw {i} {n1}: no {k}")),
                (Some(LV::N(p)), LV::N(q)) => {
                    if let Some((d, at)) = worst(p, q) {
                        if d > tol {
                            out.push(format!("draw {i} {n1}: {k} {p:?}, 3.x {q:?} ({d} steps at {at})"));
                        }
                    }
                }
                (Some(p), q) if *p != q => out.push(format!("draw {i} {n1}: {k} {p:?}, 3.x {q:?}")),
                _ => {}
            }
        }
        for (k, _) in u1 {
            if !u2.iter().any(|(j, _)| j == k) {
                out.push(format!("draw {i} {n1}: {k} given, 3.x didn't"));
            }
        }
    }
    let (a, b) = (datas(mine), datas(theirs));
    if a.len() != b.len() {
        out.push(format!("{} tables sent, 3.x sent {}", a.len(), b.len()));
    }
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        let (Logged::Data { tex: t1, rect: r1, data: d1 }, Logged::Data { tex: t2, rect: r2, data: d2 }) = (x, y) else { continue };
        if t1 != t2 || r1 != r2 {
            out.push(format!("table {i}: {t1:?} {r1:?}, 3.x {t2:?} {r2:?}"));
            continue;
        }
        if t1.2 == Fmt::Rgba8 {
            // Mask images: how many levels apart, and how many pixels are more than MASK_LEVELS off.
            let (mut most, mut over) = (0f32, 0usize);
            for (a, b) in d1.iter().zip(d2) {
                let d = (a - b).abs();
                most = most.max(d);
                over += (d > MASK_LEVELS) as usize;
            }
            if d1.len() != d2.len() || over * 1000 > d1.len() {
                out.push(format!("mask image {i} {t1:?}: up to {most} levels apart, {over} of {} values over {MASK_LEVELS}", d1.len()));
            }
            continue;
        }
        if let Some((d, at)) = worst(d1, d2) {
            if d > tol {
                out.push(format!("table {i} {t1:?}: {} vs 3.x {} at {at} ({d} steps)", d1.get(at).copied().unwrap_or(f32::NAN), d2.get(at).copied().unwrap_or(f32::NAN)));
            }
        }
    }
    out
}

/// 3.x's settings object (the recording's `s`) as 4.0's.
pub fn settings_of(s: &Value, as_shot: crate::color::TempTint) -> Result<Settings, String> {
    let mut out = Settings::defaults(as_shot, "adobe");
    out.apply(s)?;
    Ok(out)
}

fn same_settings(a: &Settings, b: &Settings) -> Vec<String> {
    let mut out = Vec::new();
    let mut keys: Vec<&String> = a.n.keys().chain(b.n.keys()).collect();
    keys.sort();
    keys.dedup();
    for k in keys {
        let (x, y) = (a.n.get(k), b.n.get(k));
        if x != y {
            out.push(format!("setting {k}: {x:?}, 3.x {y:?}"));
        }
    }
    for (k, x, y) in [("wb", &a.wb, &b.wb), ("profile", &a.profile, &b.profile), ("look", &a.look, &b.look), ("toneMap", &a.tone_map, &b.tone_map)] {
        if x != y {
            out.push(format!("setting {k}: {x}, 3.x {y}"));
        }
    }
    if a.curves != b.curves || a.crop != b.crop || (a.bw, a.remove_ca, a.lens_profile, a.constrain_crop) != (b.bw, b.remove_ca, b.lens_profile, b.constrain_crop) {
        out.push(format!("curves, crop or switches differ: {:?} {:?}, 3.x {:?} {:?}", a.curves, a.crop, b.curves, b.crop));
    }
    out
}

/// Renders a recorded case with 4.0's renderer; `inputs` holds `<photo>/info.json` and `overview.frim`.
pub fn check(gpu: &Gpu, rec: &Value, bin: &[u8], want: &[u8], inputs: &Path, tol: u32) -> Result<Report, String> {
    let rgba;
    let want = if rec["export"].as_bool().unwrap_or(false) {
        rgba = want.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect::<Vec<u8>>();
        &rgba[..]
    } else {
        want
    };
    let photo = rec["photo"].as_str().ok_or("no photo")?;
    let dir = inputs.join(photo);
    let info = Info::parse(&std::fs::read_to_string(dir.join("info.json")).map_err(|e| format!("{photo}: {e}"))?)?;
    let frame = parse_frame(&std::fs::read(dir.join("overview.frim")).map_err(|e| format!("{photo}: {e}"))?)?;
    let as_shot = as_shot_temp_tint(info.as_shot, &info.matrices);
    let mut calls = Vec::new();
    if (as_shot.temp, as_shot.tint) != (rec["asShot"]["temp"].as_f64().unwrap_or(0.0), rec["asShot"]["tint"].as_f64().unwrap_or(0.0)) {
        calls.push(format!("As Shot {as_shot:?}, 3.x {}", rec["asShot"]));
    }
    let sv = &info.saved;
    let mut s = Settings::from_xmp(&sv.settings, &sv.curves, as_shot, &sv.own, sv.look.as_deref());
    s.apply(&rec["set"])?;
    calls.extend(same_settings(&s, &settings_of(&rec["s"], as_shot)?));

    let t0 = std::time::Instant::now();
    let mut r = Renderer::new(gpu, true);
    // The adaptive sliders measure the guide, which each graphics chip draws a
    // half-float step apart: 3.x's own read-back is used, so the rest is compared exactly.
    r.guide_read = rec["log"].as_array().and_then(|l| l.iter().find(|e| e["op"] == "read" && e["kind"] == "f32")).and_then(|e| f32s(bin, &e["data"]));
    let (ew, eh, px);
    if rec["export"].as_bool().unwrap_or(false) {
        // The photo itself, from <inputs>/../photos, for the full-resolution parts.
        let photos = inputs.join("../photos");
        let file = std::fs::read_dir(&photos)
            .map_err(|e| format!("{}: {e}", photos.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.file_stem().is_some_and(|s| s == photo))
            .ok_or(format!("{photo} not in {}", photos.display()))?;
        let raw = flightroom_core::raw::Raw::decode_raw(&file, String::new())?;
        r.set_source(frame);
        let pic = crate::export::export(&mut r, &info, &s, rec["edge"].as_f64().unwrap_or(0.0), gpu.max_tex, &mut &raw, |_, _| {})?;
        // As RGBA, so the comparison below reads it the same way.
        (ew, eh) = (pic.w, pic.h);
        px = pic.rgb.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect::<Vec<u8>>();
    } else {
        r.set_source(frame);
        r.prepare(&info, &s)?;
        let geo = Geometry::new(info.width as f64, info.height as f64, info.orientation, info.lens.clone());
        let f = geo.frame(s.crop.as_ref());
        let (k, w, h) = export_size(&f, rec["edge"].as_f64().unwrap_or(1024.0));
        let (ewf, ehf) = (w as f64, h as f64);
        let out2frame = mat(1.0 / (k * f.hw), 0.0, (0.0 - ewf / 2.0) / (k * f.hw), 0.0, -1.0 / (k * f.hh), (ehf - ehf / 2.0) / (k * f.hh));
        px = r.render_tile(&info, &s, &geo, &f, &out2frame, w, h)?;
        (ew, eh) = (w, h);
    }
    let ms = t0.elapsed().as_millis();
    let mine = r.log.take().map(|l| l.into_inner()).unwrap_or_default();
    let theirs = recorded(rec["log"].as_array().ok_or("no log")?, bin);
    calls.extend(compare(&mine, &theirs, tol));

    let mut rep = Report { calls, w: ew, h: eh, max: 0, changed: 0, over_one: 0, pixels: Vec::new(), ms, mean: 0.0, detail: 0.0 };
    if want.len() != px.len() {
        rep.calls.push(format!("picture {}x{}, 3.x's has {} bytes", ew, eh, want.len()));
    } else {
        for (a, b) in px.iter().zip(want) {
            let d = (*a as i32 - *b as i32).unsigned_abs();
            rep.max = rep.max.max(d);
            rep.changed += (d > 0) as usize;
            rep.over_one += (d > 1) as usize;
        }
        let (a, b) = (stats(&px, ew as usize, eh as usize), stats(want, ew as usize, eh as usize));
        for c in 0..3 {
            rep.mean = rep.mean.max((a[c][0] - b[c][0]).abs());
            rep.detail = rep.detail.max((a[c][1] / b[c][1] - 1.0).abs());
        }
    }
    rep.pixels = px;
    Ok(rep)
}
