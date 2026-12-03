//! Culling's auto-rate (3.x src/cull/analyze.js, subject.js and subjects.js):
//! scores every photo in a folder from its small embedded preview and suggests
//! star ratings. Everything runs on this PC; nothing is uploaded.
//!
//! What it looks at, per photo:
//!   subject     what the photo is of (a person, car, animal...), found by a small
//!               detection model, so focus is judged where it matters
//!   sharpness   how crisp the subject is; without a subject, the sharpest part of
//!               the frame, so a soft background never counts against a photo.
//!               Also as a share of its own contrast ("crispness"), which reads
//!               the same in a dark or hazy photo and shows heavy misfocus
//!   blur        how blurred the subject is at full size (on the big embedded
//!               preview), where missed focus and motion blur show. A person's
//!               at the head
//!   exposure    share of blown-out highlights and crushed shadows, overall brightness
//!   look        a tiny fingerprint of the picture, to find bursts and near-duplicates
//!   colours     what colours the subject is, so two karts (or people) shot one
//!               after the other at the same spot aren't taken for one burst
//! and then, across the folder: groups of similar shots taken within seconds of
//! each other, where only the best one keeps a good rating.
//!
//! The numbers and their JSON are 3.x's, so the two give the same suggestions.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Bumped when measurements change, so old ones are redone (3.x's VERSION).
pub const VERSION: u32 = 5;
/// The small preview is looked at at most this wide.
const MAX_W: usize = 640;
/// At most this many px of the full-size preview are looked at, each way.
const MAX_CROP: f64 = 1600.0;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The middle of the frame stands in for the subject when none is found.
pub const MIDDLE: Rect = Rect { x: 0.3, y: 0.3, w: 0.4, h: 0.4 };

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Subject {
    pub label: String,
    pub score: f64,
    #[serde(rename = "box")]
    pub rect: Rect,
}

/// One photo's measurements (3.x's measure(), with takenAt).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Measured {
    pub v: u32,
    pub sharp: f64,
    pub frame_sharp: f64,
    pub crisp: Option<f64>,
    pub frame_crisp: Option<f64>,
    pub subject: Option<Subject>,
    pub blur: Option<f64>,
    pub clip_hi: f64,
    pub clip_lo: f64,
    pub mean: f64,
    pub hash: String,
    pub colours: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<String>,
}

// --- the subject --------------------------------------------------------------

/// Things a photographer points the camera at. Furniture, cups, phones and so on
/// are ignored even when the model sees them.
const SUBJECTS: [&str; 26] = [
    "person", "bicycle", "car", "motorcycle", "airplane", "bus", "train", "truck", "boat", "bird", "cat", "dog", "horse", "sheep", "cow", "elephant", "bear", "zebra", "giraffe", "sports ball", "kite", "skateboard", "surfboard", "skis", "snowboard", "frisbee",
];

/// In a frame with a car, bike or boat, that's nearly always the subject (with its
/// driver inside), not the marshals and crowd around it.
const VEHICLES: [&str; 8] = ["bicycle", "car", "motorcycle", "airplane", "bus", "train", "truck", "boat"];

fn vehicle(label: &str) -> bool {
    VEHICLES.contains(&label)
}

/// One detection in the whole frame (fractions of it).
#[derive(Clone, Debug)]
pub struct Det {
    pub label: String,
    pub score: f64,
    pub cut: bool,
    pub rect: Rect,
}

fn overlap(a: &Rect, b: &Rect) -> f64 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if w > 0.0 && h > 0.0 {
        w * h
    } else {
        0.0
    }
}

fn union(a: &Rect, b: &Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect { x, y, w: (a.x + a.w).max(b.x + b.w) - x, h: (a.y + a.h).max(b.y + b.h) - y }
}

/// Detections in the whole frame (an upright RGB picture), then in its middle
/// seen larger (where the subject usually is, so a small one there is still
/// found); when neither finds anything convincing, also in two overlapping
/// halves. `detect` answers (label, score, box as fractions of the picture it's given).
pub fn detect_all(w: usize, h: usize, rgb: &[u8], mut detect: impl FnMut(usize, usize, &[u8]) -> Vec<(String, f64, Rect)>) -> Vec<Det> {
    let mut out: Vec<Det> = Vec::new();
    let mut look = |ox: f64, oy: f64, sw: f64, sh: f64, out: &mut Vec<Det>| {
        let (cw, ch) = (((sw * w as f64).round() as usize).max(1), ((sh * h as f64).round() as usize).max(1));
        let found = if sw < 1.0 || sh < 1.0 {
            let (x0, y0) = (((ox * w as f64).round() as usize).min(w - cw), ((oy * h as f64).round() as usize).min(h - ch));
            let mut part = Vec::with_capacity(cw * ch * 3);
            for row in rgb.chunks_exact(w * 3).skip(y0).take(ch) {
                part.extend_from_slice(&row[x0 * 3..(x0 + cw) * 3]);
            }
            detect(cw, ch, &part)
        } else {
            detect(w, h, rgb)
        };
        for (label, score, b) in found {
            if !SUBJECTS.contains(&label.as_str()) {
                continue;
            }
            let (x0, x1) = (b.x.max(0.0), (b.x + b.w).min(1.0));
            let (y0, y1) = (b.y.max(0.0), (b.y + b.h).min(1.0));
            // Touching an edge of a look that isn't the frame's edge: cut off there.
            let e = 0.03;
            let cut = (ox > 0.0 && x0 < e) || (ox + sw < 1.0 && x1 > 1.0 - e) || (oy > 0.0 && y0 < e) || (oy + sh < 1.0 && y1 > 1.0 - e);
            out.push(Det { label, score, cut, rect: Rect { x: ox + x0 * sw, y: oy + y0 * sh, w: (x1 - x0) * sw, h: (y1 - y0) * sh } });
        }
    };
    look(0.0, 0.0, 1.0, 1.0, &mut out);
    look(0.2, 0.2, 0.6, 0.6, &mut out);
    let convincing = |out: &Vec<Det>| out.iter().any(|d| d.score >= 0.4 && (vehicle(&d.label) || d.rect.w * d.rect.h >= 0.04));
    if !convincing(&out) {
        for ox in [0.0, 0.4] {
            look(ox, 0.0, 0.6, 1.0, &mut out);
        }
    }
    merge(out)
}

/// The same thing seen in more than one look is one detection, the most certain
/// one, unless that look cut it off at its edge. A kart can be "truck" in one
/// look and "boat" in another, so vehicles count as one kind.
fn merge(mut all: Vec<Det>) -> Vec<Det> {
    let kind = |l: &str| if vehicle(l) { "vehicle".to_string() } else { l.to_string() };
    all.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut out: Vec<Det> = Vec::new();
    for d in all {
        let same = out.iter_mut().find(|o| kind(&o.label) == kind(&d.label) && overlap(&o.rect, &d.rect) > 0.5 * (o.rect.w * o.rect.h).min(d.rect.w * d.rect.h));
        match same {
            None => out.push(d),
            Some(s) => {
                if s.cut && !d.cut {
                    s.rect = d.rect;
                    s.cut = false;
                }
            }
        }
    }
    out
}

/// How much nearer the middle counts: 1 at the centre, about 0.7 on a third line, 0.3 near an edge.
fn central(b: &Rect) -> f64 {
    const SPREAD: f64 = 0.28;
    let (dx, dy) = (b.x + b.w / 2.0 - 0.5, b.y + b.h / 2.0 - 0.5);
    (-(dx * dx + dy * dy) / (2.0 * SPREAD * SPREAD)).exp()
}

/// The main subject among the detections, or None. Bigger, more certain and
/// above all more central detections win. Tiny detections are background, and
/// a small person or animal is more likely a bystander, so neither counts. A
/// person in or on the chosen vehicle (the driver, the rider) is part of the subject.
pub fn find_subject(all: &[Det]) -> Option<Subject> {
    let mut best: Option<&Det> = None;
    let mut best_rank = 0.0;
    for d in all {
        let area = d.rect.w * d.rect.h;
        if area < if vehicle(&d.label) { 0.006 } else { 0.03 } {
            continue;
        }
        // Past a third of the frame, bigger doesn't mean more likely the subject.
        let rank = d.score * area.min(0.33).sqrt() * central(&d.rect) * if vehicle(&d.label) { 2.0 } else { 1.0 };
        if rank > best_rank {
            best_rank = rank;
            best = Some(d);
        }
    }
    let best = best?;
    let mut rect = best.rect;
    if vehicle(&best.label) {
        for p in all {
            if p.label == "person" && overlap(&p.rect, &best.rect) > 0.5 * p.rect.w * p.rect.h {
                rect = union(&rect, &p.rect);
            }
        }
    }
    Some(Subject { label: best.label.clone(), score: (best.score * 100.0).round() / 100.0, rect })
}

// --- measuring -----------------------------------------------------------------

/// A box in the upright photo, as fractions of the preview as stored (sensor orientation).
pub fn stored(b: Rect, rot: u32) -> Rect {
    match rot {
        90 => Rect { x: b.y, y: 1.0 - b.x - b.w, w: b.h, h: b.w },
        180 => Rect { x: 1.0 - b.x - b.w, y: 1.0 - b.y - b.h, w: b.w, h: b.h },
        270 => Rect { x: 1.0 - b.y - b.h, y: b.x, w: b.h, h: b.w },
        _ => b,
    }
}

/// The part of a W x H upright photo (px) whose focus is judged: the box, at most
/// MAX_CROP across. Around its middle, but a person's from the top of the box:
/// focus belongs on the face, and the middle of someone filling the frame is their chest.
pub fn focus_area(b: Rect, ww: f64, hh: f64, person: bool) -> Rect {
    let (mut x, mut y, mut w, mut h) = (b.x * ww, b.y * hh, b.w * ww, b.h * hh);
    if w > MAX_CROP {
        x += (w - MAX_CROP) / 2.0;
        w = MAX_CROP;
    }
    if h > MAX_CROP {
        if !person {
            y += (h - MAX_CROP) / 2.0;
        }
        h = MAX_CROP;
    }
    Rect { x: x / ww, y: y / hh, w: w / ww, h: h / hh }
}

/// An RGB picture at most MAX_W wide (bilinear, as a canvas draws it smaller).
fn at_most(w: usize, h: usize, rgb: &[u8]) -> (usize, usize, Vec<u8>) {
    if w <= MAX_W {
        return (w, h, rgb[..w * h * 3].to_vec());
    }
    let nw = MAX_W;
    let nh = ((h as f64 / w as f64) * nw as f64).round().max(1.0) as usize;
    let mut out = vec![0u8; nw * nh * 3];
    for y in 0..nh {
        let sy = ((y as f64 + 0.5) * h as f64 / nh as f64 - 0.5).clamp(0.0, (h - 1) as f64);
        let (y0, fy) = (sy as usize, sy.fract());
        let y1 = (y0 + 1).min(h - 1);
        for x in 0..nw {
            let sx = ((x as f64 + 0.5) * w as f64 / nw as f64 - 0.5).clamp(0.0, (w - 1) as f64);
            let (x0, fx) = (sx as usize, sx.fract());
            let x1 = (x0 + 1).min(w - 1);
            for c in 0..3 {
                let p = |xx: usize, yy: usize| rgb[(yy * w + xx) * 3 + c] as f64;
                let v = (p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx) * (1.0 - fy) + (p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx) * fy;
                out[(y * nw + x) * 3 + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    (nw, nh, out)
}

/// Grayscale (0-255) of RGB pixels.
fn to_gray(rgb: &[u8]) -> Vec<u8> {
    rgb.chunks_exact(3).map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8).collect()
}

/// Detail in a grid of tiles over `area` (fractions of the frame). Sharpness:
/// the variance of the Laplacian (edge strength), averaged over the 3 sharpest
/// tiles. Crispness: that as a share of each tile's own variance (its
/// contrast), averaged over the 3 crispest tiles that have some contrast; None
/// when none has. Crispness is the same for a dark or hazy copy of a photo, so
/// it falls with misfocus alone.
pub fn detail(gray: &[u8], w: usize, h: usize, cols: usize, rows: usize, area: Rect) -> (f64, Option<f64>) {
    let (wi, hi) = (w as i64, h as i64);
    let x0 = ((area.x * w as f64).floor() as i64).max(1);
    let x1 = (((area.x + area.w) * w as f64).ceil() as i64).min(wi - 1);
    let y0 = ((area.y * h as f64).floor() as i64).max(1);
    let y1 = (((area.y + area.h) * h as f64).ceil() as i64).min(hi - 1);
    let n = cols * rows;
    let (mut sum, mut sq, mut cnt, mut gs, mut gq) = (vec![0f64; n], vec![0f64; n], vec![0f64; n], vec![0f64; n], vec![0f64; n]);
    for y in y0..y1 {
        let ty = (rows - 1).min((((y - y0) * rows as i64) / (y1 - y0)) as usize);
        for x in x0..x1 {
            let i = (y * wi + x) as usize;
            let g = gray[i] as f64;
            let lap = 4.0 * g - gray[i - 1] as f64 - gray[i + 1] as f64 - gray[i - w] as f64 - gray[i + w] as f64;
            let t = ty * cols + (cols - 1).min((((x - x0) * cols as i64) / (x1 - x0)) as usize);
            sum[t] += lap;
            sq[t] += lap * lap;
            cnt[t] += 1.0;
            gs[t] += g;
            gq[t] += g * g;
        }
    }
    let (mut sharp, mut crisp) = (Vec::new(), Vec::new());
    for t in 0..n {
        if cnt[t] == 0.0 {
            continue;
        }
        let lv = sq[t] / cnt[t] - (sum[t] / cnt[t]).powi(2);
        let gv = gq[t] / cnt[t] - (gs[t] / cnt[t]).powi(2);
        sharp.push(lv);
        if gv > 16.0 {
            crisp.push(lv / gv);
        }
    }
    let top3 = |mut v: Vec<f64>| {
        v.sort_by(|a, b| b.total_cmp(a));
        v.truncate(3);
        v.iter().sum::<f64>() / v.len().max(1) as f64
    };
    let has_crisp = !crisp.is_empty();
    (top3(sharp), has_crisp.then(|| top3(crisp)))
}

/// Blur at pixel level (Crété-Roffet et al., "The blur effect", 2007): how much
/// of the image's fine detail survives blurring it again. About 0.6 for a sharp
/// 45 MP photo, 0.7 slightly soft, 0.8 and up blurry. Taken over the tiles with
/// the most detail, so plain sky or tarmac in the box don't count.
pub fn blur_of(gray: &[u8], w: usize, h: usize) -> Option<f64> {
    let n = 4;
    let mut scores: Vec<(f64, f64)> = Vec::new();
    let g = |i: usize| gray[i] as f64;
    for ty in 0..n {
        for tx in 0..n {
            let (x0, x1) = (tx * w / n, (tx + 1) * w / n);
            let (y0, y1) = (ty * h / n, (ty + 1) * h / n);
            let (tw, th) = (x1 - x0, y1 - y0);
            if tw < 12 || th < 12 {
                continue;
            }
            // Along rows.
            let (mut sf, mut sv) = (0.0, 0.0);
            for y in y0..y1 {
                let row = y * w + x0;
                for i in 1..tw {
                    let df = (g(row + i) - g(row + i - 1)).abs();
                    let db = (g(row + (tw - 1).min(i + 4)) - g(row + i.saturating_sub(5))).abs() / 9.0;
                    sf += df;
                    if df > db {
                        sv += df - db;
                    }
                }
            }
            let mut worst = if sf > 0.0 { (sf - sv) / sf } else { 1.0 };
            let mut det = sf / (th * tw) as f64;
            // Along columns.
            sf = 0.0;
            sv = 0.0;
            for j in 1..th {
                let at = (y0 + j) * w;
                let up = at - w;
                let enter = (y0 + (th - 1).min(j + 4)) * w;
                let leave = (y0 + j.saturating_sub(5)) * w;
                for x in x0..x1 {
                    let df = (g(at + x) - g(up + x)).abs();
                    let db = (g(enter + x) - g(leave + x)).abs() / 9.0;
                    sf += df;
                    if df > db {
                        sv += df - db;
                    }
                }
            }
            worst = worst.max(if sf > 0.0 { (sf - sv) / sf } else { 1.0 });
            det += sf / (tw * th) as f64;
            scores.push((det, worst));
        }
    }
    if scores.is_empty() {
        return None;
    }
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    let keep = 3.max((scores.len() as f64 * 0.4).ceil() as usize);
    let mut top: Vec<f64> = scores.iter().take(keep).map(|t| t.1).collect();
    top.sort_by(|a, b| a.total_cmp(b));
    top.truncate(3);
    Some(top.iter().sum::<f64>() / top.len() as f64)
}

/// Share of blown highlights and crushed shadows, and the mean.
fn exposure(gray: &[u8]) -> (f64, f64, f64) {
    let (mut hi, mut lo, mut total) = (0usize, 0usize, 0f64);
    for &v in gray {
        if v >= 250 {
            hi += 1;
        } else if v <= 5 {
            lo += 1;
        }
        total += v as f64;
    }
    let n = gray.len().max(1) as f64;
    (hi as f64 / n, lo as f64 / n, total / n)
}

/// 64-bit difference hash (9x8 grid), as a string of 0/1.
pub fn fingerprint(gray: &[u8], w: usize, h: usize) -> String {
    let cell = |cx: usize, cy: usize| {
        let (x0, x1) = (cx * w / 9, (cx + 1) * w / 9);
        let (y0, y1) = (cy * h / 8, (cy + 1) * h / 8);
        let (mut s, mut c) = (0f64, 0f64);
        for y in y0..y1 {
            for x in x0..x1 {
                s += gray[y * w + x] as f64;
                c += 1.0;
            }
        }
        s / c.max(1.0)
    };
    let mut bits = String::with_capacity(64);
    for y in 0..8 {
        for x in 0..8 {
            bits.push(if cell(x, y) < cell(x + 1, y) { '1' } else { '0' });
        }
    }
    bits
}

fn distance(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).filter(|(x, y)| x != y).count() + a.len().abs_diff(b.len())
}

const HUES: usize = 12;

/// The colours in the middle of `b` (less of the background there): 12 hue
/// bins and one for greys, white and black, as shares that add up to 1.
pub fn palette(rgb: &[u8], w: usize, h: usize, b: Rect) -> Vec<f64> {
    let x0 = ((b.x + b.w * 0.2) * w as f64).floor() as i64;
    let x1 = ((b.x + b.w * 0.8) * w as f64).ceil() as i64;
    let y0 = ((b.y + b.h * 0.2) * h as f64).floor() as i64;
    let y1 = ((b.y + b.h * 0.8) * h as f64).ceil() as i64;
    let mut bins = [0f64; HUES + 1];
    let mut n = 0f64;
    for y in y0.max(0)..y1.min(h as i64) {
        for x in x0.max(0)..x1.min(w as i64) {
            let i = (y as usize * w + x as usize) * 3;
            let (r, g, bl) = (rgb[i] as f64, rgb[i + 1] as f64, rgb[i + 2] as f64);
            let max = r.max(g).max(bl);
            let c = max - r.min(g).min(bl);
            let colour = if max < 40.0 { 0.0 } else { (c / 80.0).min(1.0) };
            n += 1.0;
            bins[HUES] += 1.0 - colour;
            if colour == 0.0 {
                continue;
            }
            let hue = if max == r {
                (g - bl) / c + 6.0
            } else if max == g {
                (bl - r) / c + 2.0
            } else {
                (r - g) / c + 4.0
            };
            let at = (hue % 6.0) * (HUES as f64 / 6.0);
            let k = at.floor();
            let f = at - k;
            let k = k as usize;
            bins[k % HUES] += colour * (1.0 - f);
            bins[(k + 1) % HUES] += colour * f;
        }
    }
    bins.iter().map(|v| (v / n.max(1.0) * 100.0).round() / 100.0).collect()
}

/// How different two subjects' colours are, from 0 (the same) to 1 (none in common).
pub fn palette_distance(a: &[f64], b: &[f64]) -> f64 {
    if a.len() < HUES || b.len() < HUES {
        return 0.0;
    }
    let ca: f64 = a[..HUES].iter().sum();
    let cb: f64 = b[..HUES].iter().sum();
    if ca.max(cb) < 0.15 {
        return 0.0;
    }
    if ca.min(cb) < 0.05 {
        return 1.0;
    }
    let common: f64 = (0..HUES).map(|i| (a[i] / ca).min(b[i] / cb)).sum();
    (1.0 - common).max(0.0)
}

/// Measurements for one photo from its upright preview (RGB) and the subject
/// found in it. `blur` is the full-size blur (full_blur), when there is one.
pub fn measure(w: usize, h: usize, rgb: &[u8], subject: Option<Subject>, blur: Option<f64>) -> Measured {
    let (w, h, rgb) = at_most(w, h, rgb);
    let gray = to_gray(&rgb);
    let whole = Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
    let frame = detail(&gray, w, h, 8, 6, whole);
    // Up to 4x4 tiles on the subject, each at least 16 pixels across.
    let tiles = |frac: f64, size: usize| ((frac * size as f64 / 16.0).floor() as usize).clamp(1, 4);
    let main = match &subject {
        Some(s) => detail(&gray, w, h, tiles(s.rect.w, w), tiles(s.rect.h, h), s.rect),
        None => frame,
    };
    let r2 = |v: Option<f64>| v.map(|v| (v * 100.0).round() / 100.0);
    let (clip_hi, clip_lo, mean) = exposure(&gray);
    let colours = palette(&rgb, w, h, subject.as_ref().map_or(MIDDLE, |s| s.rect));
    Measured {
        v: VERSION,
        sharp: main.0.round(),
        frame_sharp: frame.0.round(),
        crisp: r2(main.1),
        frame_crisp: r2(frame.1),
        subject,
        blur,
        clip_hi,
        clip_lo,
        mean,
        hash: fingerprint(&gray, w, h),
        colours,
        taken_at: None,
    }
}

/// Where on the full-size preview (pw x ph as stored, turned `rot` degrees to
/// stand upright) the subject's blur is judged, in its pixels: x, y, w, h. None when too small.
pub fn full_area(pw: u32, ph: u32, rot: u32, subject: Option<&Subject>) -> Option<(usize, usize, usize, usize)> {
    let (ww, hh) = if rot % 180 == 90 { (ph, pw) } else { (pw, ph) };
    let b = stored(focus_area(subject.map_or(MIDDLE, |s| s.rect), ww as f64, hh as f64, subject.is_some_and(|s| s.label == "person")), rot);
    let r = |v: f64| v.round().max(0.0) as usize;
    let (x, y, w, h) = (r(b.x * pw as f64), r(b.y * ph as f64), r(b.w * pw as f64), r(b.h * ph as f64));
    (w >= 48 && h >= 48).then_some((x, y, w, h))
}

/// Part of a JPEG in grey (3.x photos.rs jpeg_gray): w x h bytes, clipped to the picture.
pub fn jpeg_gray(jpg: &[u8], x: usize, y: usize, w: usize, h: usize) -> Option<(usize, usize, Vec<u8>)> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::Luma).set_max_width(1 << 15).set_max_height(1 << 15);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(jpg), opts);
    d.decode_headers().ok()?;
    let (pw, ph) = d.dimensions()?;
    if pw.checked_mul(ph).is_none_or(|n| n == 0 || n > 200_000_000) {
        return None;
    }
    let px = d.decode().ok()?;
    if px.len() < pw * ph {
        return None;
    }
    let (x, y) = (x.min(pw), y.min(ph));
    let (w, h) = (w.min(pw - x), h.min(ph - y));
    let mut out = Vec::with_capacity(w * h);
    for row in px.chunks_exact(pw).skip(y).take(h) {
        out.extend_from_slice(&row[x..x + w]);
    }
    Some((w, h, out))
}

// --- suggestions ------------------------------------------------------------------

/// Full-size blur for 4 stars, 3 stars, and past which a photo is soft.
const BLUR_SHARP: f64 = 0.63;
const BLUR_OK: f64 = 0.68;
const BLUR_SOFT: f64 = 0.72;
/// Seconds between shots in one burst.
const BURST_GAP: i64 = 2;
/// Max fingerprint difference (of 64) for "the same shot".
const SIMILAR: usize = 22;
/// Palette distance past which a subject is another kart or person.
const OTHER_SUBJECT: f64 = 0.5;

/// Auto-rate's suggestion for one photo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Suggestion {
    /// 4 among the best, 3 good, 2 keeper, 1 likely reject. 5 is left for you to give.
    pub stars: i32,
    pub reasons: Vec<String>,
    pub soft: bool,
    pub duplicate: bool,
    pub group: usize,
    pub group_size: usize,
}

/// "2026:10:17 13:05:45" -> seconds.
fn seconds(t: Option<&str>) -> Option<i64> {
    crate::catalog::exif_time_ms(t?).map(|ms| ms / 1000)
}

/// Turns measurements into suggestions. `items` are in folder order: (id, name, measurements).
pub fn suggest(items: &[(&str, &str, &Measured)]) -> HashMap<String, Suggestion> {
    let mut out: HashMap<String, Suggestion> = HashMap::new();
    if items.is_empty() {
        return out;
    }
    let mut sharps: Vec<f64> = items.iter().map(|i| i.2.sharp).collect();
    sharps.sort_by(|a, b| a.total_cmp(b));
    let pct = |v: f64| sharps.iter().take_while(|&&s| s <= v).count() as f64 / sharps.len() as f64;
    let median = sharps[sharps.len() / 2];
    let mut crisps: Vec<f64> = items.iter().filter_map(|i| i.2.crisp).collect();
    crisps.sort_by(|a, b| a.total_cmp(b));
    let crisp_median = crisps.get(crisps.len() / 2).copied().filter(|&v| v != 0.0);
    // Far less crisp than the folder's typical photo, even in the small preview.
    let blurred = |crisp: Option<f64>, sharp: f64| match (crisp, crisp_median) {
        (Some(c), Some(m)) => c < m * 0.3,
        _ => sharp < median * 0.3,
    };
    let crisp_enough = |crisp: Option<f64>, sharp: f64| match (crisp, crisp_median) {
        (Some(c), Some(m)) => c >= m * 0.7,
        _ => sharp >= median * 0.7,
    };

    let mut quality: HashMap<&str, f64> = HashMap::new();
    let mut cap: HashMap<&str, i32> = HashMap::new();
    for &(id, _, m) in items {
        let mut reasons = Vec::new();
        let mut q = pct(m.sharp);
        // Blurred that much, the full-size measure can't be trusted.
        let gross = blurred(m.crisp, m.sharp);
        let mut soft = gross;
        let mut c = 4;
        if let Some(b) = m.blur.filter(|_| !gross) {
            q = 0.65 * ((BLUR_SOFT + 0.04 - b) / 0.2).clamp(0.0, 1.0) + 0.35 * q;
            soft = b > BLUR_SOFT;
            c = if b <= BLUR_SHARP {
                4
            } else if b <= BLUR_OK {
                3
            } else {
                2
            };
        }
        if gross && m.subject.is_some() && crisp_enough(m.frame_crisp, m.frame_sharp) {
            reasons.push("Focus missed the subject".to_string());
        } else if soft {
            reasons.push(if m.subject.is_some() { "Subject is soft or blurry" } else { "Soft or blurry" }.to_string());
        } else if c < 4 {
            reasons.push(format!("{} {} at full size", if m.subject.is_some() { "Subject is" } else { "Photo is" }, if c == 3 { "a little soft" } else { "soft" }));
        }
        if m.clip_hi > 0.12 {
            q -= 0.15;
            reasons.push(format!("Blown highlights ({}%)", (m.clip_hi * 100.0).round()));
        }
        if m.clip_lo > 0.3 {
            q -= 0.15;
            reasons.push("Very dark shadows".to_string());
        }
        if m.mean < 35.0 {
            q -= 0.2;
            reasons.push("Very dark".to_string());
        } else if m.mean > 225.0 {
            q -= 0.2;
            reasons.push("Very bright".to_string());
        }
        quality.insert(id, q);
        cap.insert(id, c);
        out.insert(id.to_string(), Suggestion { soft, reasons, ..Default::default() });
    }

    // Bursts: neighbours taken within a couple of seconds that look alike, of the same subject.
    let kind = |s: &Subject| if s.label == "person" { "person" } else { "other" };
    let other_subject = |a: &Measured, b: &Measured| match (&a.subject, &b.subject) {
        (Some(sa), Some(sb)) => !a.colours.is_empty() && !b.colours.is_empty() && kind(sa) == kind(sb) && palette_distance(&a.colours, &b.colours) > OTHER_SUBJECT,
        _ => false,
    };
    let mut group = 0;
    let mut groups: Vec<Vec<&str>> = vec![Vec::new()];
    let mut prev: Option<(&Measured, Option<i64>)> = None;
    for &(id, _, m) in items {
        let t = seconds(m.taken_at.as_deref());
        let same = prev.is_some_and(|(pm, pt)| {
            distance(&pm.hash, &m.hash) <= SIMILAR && !other_subject(pm, m) && match (t, pt) {
                (Some(a), Some(b)) => (a - b).abs() <= BURST_GAP,
                _ => true,
            }
        });
        if !same {
            group += 1;
            groups.push(Vec::new());
        }
        out.get_mut(id).unwrap().group = group;
        groups[group].push(id);
        prev = Some((m, t));
    }
    let name_of: HashMap<&str, &str> = items.iter().map(|i| (i.0, i.1)).collect();
    for ids in groups.iter().filter(|g| g.len() >= 2) {
        // A soft frame is never the best of a burst that has a sharp one.
        let sharp: Vec<&str> = ids.iter().copied().filter(|id| !out[*id].soft).collect();
        let pool = if sharp.is_empty() { ids.clone() } else { sharp };
        let best = pool.iter().copied().reduce(|a, b| if quality[b] > quality[a] { b } else { a }).unwrap();
        for &id in ids {
            let s = out.get_mut(id).unwrap();
            s.group_size = ids.len();
            if id == best {
                s.reasons.insert(0, format!("Best of {} similar shots", ids.len()));
            } else {
                s.duplicate = true;
                s.reasons.insert(0, format!("Similar to {}, which scored better", name_of[best]));
            }
        }
    }

    // Stars: soft photos are rejects; the rest ranked against each other, where only
    // the bottom fifth drops to 2. A near-copy of a better shot in its burst is still
    // a keeper (2), one below that shot.
    let mut keepers: Vec<&str> = items.iter().map(|i| i.0).filter(|id| !out[*id].soft && !out[*id].duplicate).collect();
    keepers.sort_by(|a, b| quality[b].total_cmp(&quality[a]));
    let n = keepers.len().max(1) as f64;
    for (i, id) in keepers.iter().enumerate() {
        let rank = i as f64 / n;
        out.get_mut(*id).unwrap().stars = cap[id].min(if rank < 0.35 {
            4
        } else if rank < 0.8 {
            3
        } else {
            2
        });
    }
    for &(id, _, _) in items {
        let (dup, soft, g) = (out[id].duplicate, out[id].soft, out[id].group);
        if dup && !soft {
            let best = groups[g].iter().find(|b| !out[**b].duplicate).copied();
            let best_stars = best.map(|b| out[b].stars).filter(|&s| s > 0).unwrap_or(2);
            out.get_mut(id).unwrap().stars = cap[id].min((best_stars - 1).max(2));
        }
    }
    for &(id, _, m) in items {
        let s = out.get_mut(id).unwrap();
        if s.stars == 0 {
            s.stars = 1;
        }
        if s.reasons.is_empty() {
            s.reasons.push(
                if s.stars >= 3 {
                    if m.subject.is_some() {
                        "Sharp subject, well exposed"
                    } else {
                        "Sharp and well exposed"
                    }
                } else {
                    "Fine, nothing stands out"
                }
                .to_string(),
            );
        }
    }
    out
}

// --- subjects (3.x subjects.js) -------------------------------------------------------

/// In the order groups are shown when sorted.
pub const SUBJECT_GROUPS: [(&str, &str); 5] = [("people", "People"), ("vehicles", "Vehicles"), ("animals", "Animals"), ("sports", "Sports gear"), ("none", "No clear subject")];

/// A photo's group from its measurements: "unknown" until analyzed.
pub fn subject_group(m: Option<&Measured>) -> &'static str {
    let Some(m) = m else { return "unknown" };
    let Some(s) = &m.subject else { return "none" };
    match s.label.as_str() {
        "person" => "people",
        "bicycle" | "car" | "motorcycle" | "airplane" | "bus" | "train" | "truck" | "boat" => "vehicles",
        "bird" | "cat" | "dog" | "horse" | "sheep" | "cow" | "elephant" | "bear" | "zebra" | "giraffe" => "animals",
        "sports ball" | "kite" | "skateboard" | "surfboard" | "skis" | "snowboard" | "frisbee" => "sports",
        _ => "none",
    }
}

pub fn subject_name(g: &str) -> &'static str {
    SUBJECT_GROUPS.iter().find(|(k, _)| *k == g).map_or("Not analyzed yet", |(_, l)| l)
}

/// A group's place when sorted (not analyzed last).
pub fn subject_order(g: &str) -> usize {
    SUBJECT_GROUPS.iter().position(|(k, _)| *k == g).unwrap_or(SUBJECT_GROUPS.len())
}

// --- saved per folder ------------------------------------------------------------------

/// A folder's results, so suggestions survive closing the app: measurements,
/// and the stars auto-rating wrote (to tell them apart from your own).
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Analysis {
    #[serde(default)]
    pub measured: HashMap<String, Measured>,
    #[serde(default)]
    pub applied: HashMap<String, i32>,
}

fn analysis_file(dir: &Path, folder: &str) -> PathBuf {
    use sha1::Digest;
    let mut h = sha1::Sha1::new();
    h.update(folder.to_lowercase().as_bytes());
    dir.join(format!("{}.json", hex::encode(h.finalize())))
}

/// A folder's saved results (in `dir`, one file per folder). Measurements from an
/// older version are dropped, so they're redone the new way.
pub fn load_analysis(dir: &Path, folder: &str) -> Analysis {
    let mut a: Analysis = std::fs::read(analysis_file(dir, folder)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    a.measured.retain(|_, m| m.v == VERSION);
    a
}

pub fn save_analysis(dir: &Path, folder: &str, a: &Analysis) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_vec(a).map_err(|e| e.to_string())?;
    crate::library::atomic_write(&analysis_file(dir, folder), &text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(sharp: f64, crisp: f64, hash: &str, taken: &str) -> Measured {
        Measured {
            v: VERSION,
            sharp,
            frame_sharp: sharp,
            crisp: Some(crisp),
            frame_crisp: Some(crisp),
            subject: None,
            blur: None,
            clip_hi: 0.0,
            clip_lo: 0.0,
            mean: 120.0,
            hash: hash.to_string(),
            colours: vec![0.0; 13],
            taken_at: Some(taken.to_string()),
        }
    }

    #[test]
    fn a_person_is_judged_at_the_head() {
        let b = Rect { x: 0.1, y: 0.0, w: 0.5, h: 1.0 };
        let a = focus_area(b, 8000.0, 5000.0, true);
        assert_eq!(a.y, 0.0);
        assert!((a.h * 5000.0 - 1600.0).abs() < 1e-6);
        let car = focus_area(b, 8000.0, 5000.0, false);
        assert!((car.y * 5000.0 - 1700.0).abs() < 1e-6);
        // Back to the sensor's frame and round again.
        for rot in [0, 90, 180, 270] {
            let s = stored(b, rot);
            let back = (0..(4 - rot / 90) % 4).fold(s, |r, _| stored(r, 90));
            assert!((back.x - b.x).abs() < 1e-9 && (back.w - b.w).abs() < 1e-9, "{rot}");
        }
    }

    #[test]
    fn blur_goes_up_when_blurred() {
        let (w, h) = (200, 200);
        let sharp: Vec<u8> = (0..w * h).map(|i| if ((i % w) / 4 + (i / w) / 4) % 2 == 0 { 30 } else { 220 }).collect();
        let mut soft = sharp.clone();
        for _ in 0..3 {
            let s = soft.clone();
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let i = y * w + x;
                    soft[i] = ((s[i - 1] as u32 + s[i + 1] as u32 + s[i - w] as u32 + s[i + w] as u32 + s[i] as u32 * 4) / 8) as u8;
                }
            }
        }
        let (a, b) = (blur_of(&sharp, w, h).unwrap(), blur_of(&soft, w, h).unwrap());
        assert!(a < b, "{a} {b}");
        let (sa, ca) = detail(&sharp, w, h, 8, 6, Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 });
        let (sb, cb) = detail(&soft, w, h, 8, 6, Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 });
        assert!(sa > sb && ca.unwrap() > cb.unwrap());
    }

    #[test]
    fn bursts_keep_one_best_shot() {
        let h = "0101".repeat(16);
        let a = m(900.0, 1.0, &h, "2026:10:17 13:05:45");
        let b = m(300.0, 0.9, &h, "2026:10:17 13:05:46");
        let c = m(800.0, 1.0, &"1".repeat(64), "2026:10:17 13:09:00");
        let d = m(20.0, 0.1, &"0".repeat(64), "2026:10:17 13:12:00");
        let s = suggest(&[("a", "A", &a), ("b", "B", &b), ("c", "C", &c), ("d", "D", &d)]);
        assert_eq!(s["a"].group, s["b"].group);
        assert!(s["b"].duplicate && !s["a"].duplicate);
        assert_eq!(s["b"].reasons[0], "Similar to A, which scored better");
        assert!(s["a"].stars > s["b"].stars);
        assert_eq!(s["d"].stars, 1);
        assert!(s["d"].soft);
    }

    #[test]
    fn subjects_group_and_merge() {
        let car = Det { label: "car".into(), score: 0.6, cut: false, rect: Rect { x: 0.3, y: 0.4, w: 0.3, h: 0.2 } };
        let truck = Det { label: "truck".into(), score: 0.7, cut: true, rect: Rect { x: 0.31, y: 0.41, w: 0.28, h: 0.19 } };
        let driver = Det { label: "person".into(), score: 0.5, cut: false, rect: Rect { x: 0.4, y: 0.35, w: 0.1, h: 0.15 } };
        let all = merge(vec![car, truck, driver]);
        assert_eq!(all.len(), 2);
        // The truck was more certain, but cut off: the car's box is kept.
        assert_eq!(all[0].rect.w, 0.3);
        let s = find_subject(&all).unwrap();
        assert_eq!(s.label, "truck");
        assert!(s.rect.y < 0.4, "the driver is part of the subject");
        let mm = Measured { subject: Some(s), ..m(1.0, 1.0, "", "") };
        assert_eq!(subject_group(Some(&mm)), "vehicles");
        assert_eq!(subject_group(None), "unknown");
        assert!(subject_order("people") < subject_order("none") && subject_order("none") < subject_order("unknown"));
    }

    #[test]
    fn palettes_tell_red_from_blue() {
        let red: Vec<u8> = [200u8, 20, 20].repeat(100);
        let blue: Vec<u8> = [20u8, 20, 200].repeat(100);
        let all = Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        let (a, b) = (palette(&red, 10, 10, all), palette(&blue, 10, 10, all));
        assert_eq!(a[0], 1.0);
        assert!(palette_distance(&a, &b) > 0.9);
        assert_eq!(palette_distance(&a, &a), 0.0);
    }

    #[test]
    fn measurements_read_3x_json() {
        let j = r#"{"v":5,"sharp":812,"frameSharp":900,"crisp":0.41,"frameCrisp":0.5,"subject":{"label":"person","score":0.71,"box":{"x":0.5,"y":0.4,"w":0.2,"h":0.5}},"blur":0.642,"clipHi":0,"clipLo":0.01,"mean":101.2,"hash":"01","colours":[0,0,0,0,0,0,0,0,0,0,0,0,1],"takenAt":"2026:10:17 13:05:45"}"#;
        let m: Measured = serde_json::from_str(j).unwrap();
        assert_eq!(m.subject.as_ref().unwrap().rect.h, 0.5);
        assert_eq!(subject_group(Some(&m)), "people");
    }
}

#[cfg(test)]
mod parity {
    /// FR4_PAR=<640x427 RGB file> cargo test -p flightroom-core parity -- --ignored --nocapture (compare with 3.x's analyze.js)
    #[test]
    #[ignore]
    fn prints_measures() {
        use super::*;
        let rgb = std::fs::read(std::env::var("FR4_PAR").unwrap()).unwrap();
        let (w, h) = (640, 427);
        let gray = to_gray(&rgb);
        let b = Rect { x: 0.54, y: 0.42, w: 0.17, h: 0.49 };
        eprintln!("frame {:?}", detail(&gray, w, h, 8, 6, Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }));
        eprintln!("sub {:?}", detail(&gray, w, h, 4, 4, b));
        eprintln!("blur {:?}", blur_of(&gray, w, h));
        eprintln!("fp {}", fingerprint(&gray, w, h));
        eprintln!("pal {:?}", palette(&rgb, w, h, b));
        eprintln!("exp {:?}", exposure(&gray));
    }
}

#[cfg(test)]
mod suggest_parity {
    /// FR4_SUG=<folder with 3.x's items.json and sug.json> cargo test -p flightroom-core same_suggestions -- --ignored
    #[test]
    #[ignore]
    fn same_suggestions() {
        use super::*;
        let dir = std::path::PathBuf::from(std::env::var("FR4_SUG").unwrap());
        let items: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(dir.join("items.json")).unwrap()).unwrap();
        let want: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("sug.json")).unwrap()).unwrap();
        let ms: Vec<(String, String, Measured)> = items.iter().map(|i| (i["id"].as_str().unwrap().into(), i["name"].as_str().unwrap().into(), serde_json::from_value(i["m"].clone()).unwrap())).collect();
        let refs: Vec<(&str, &str, &Measured)> = ms.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c)).collect();
        let got = suggest(&refs);
        for (id, _, _) in &refs {
            let w = &want[*id];
            let g = &got[*id];
            assert_eq!(g.stars as i64, w["stars"].as_i64().unwrap(), "{id}");
            assert_eq!(g.group as i64, w["group"].as_i64().unwrap(), "{id}");
            let reasons: Vec<String> = w["reasons"].as_array().unwrap().iter().map(|r| r.as_str().unwrap().to_string()).collect();
            assert_eq!(g.reasons, reasons, "{id}");
        }
    }
}
