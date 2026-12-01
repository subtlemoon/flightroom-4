//! Lightroom's colour for RAW files (3.x src/develop/adobe.js), ported from
//! Adobe's DNG SDK (dng_color_spec, dng_render, dng_reference, dng_spline;
//! portions Copyright Adobe, used under the DNG SDK license): a camera profile
//! turns camera colours into ProPhoto RGB, then its hue/saturation map, the
//! exposure, its look table (and Adobe Color's), and the tone curve.

use crate::acr3::ACR3;
use crate::color::{apply3, diag, inv3, mul3, reachable_white, xy_to_temp_tint, xy_to_xyz, M3};
use crate::info::{Dcp, HueSat, Info};
use std::sync::{Arc, OnceLock};

fn acr3_table() -> &'static [f32] {
    static T: OnceLock<Vec<f32>> = OnceLock::new();
    T.get_or_init(|| ACR3.iter().map(|v| (*v as f64 / 1e5) as f32).collect())
}

pub fn acr3(x: f64) -> f64 {
    let t = acr3_table();
    let y = x.max(0.0).min(1.0) * (t.len() - 1) as f64;
    let i = (y.floor() as usize).min(t.len() - 2);
    let f = y - i as f64;
    t[i] as f64 * (1.0 - f) + t[i + 1] as f64 * f
}

/// dng_spline_solver: the C2 cubic spline through points, flat beyond the ends.
#[derive(Clone, Debug)]
pub struct Spline {
    x: Vec<f64>,
    y: Vec<f64>,
    s: Vec<f64>,
}

impl Spline {
    pub fn new(points: &[[f64; 2]]) -> Spline {
        let x: Vec<f64> = points.iter().map(|p| p[0]).collect();
        let y: Vec<f64> = points.iter().map(|p| p[1]).collect();
        let n = x.len();
        let mut s = vec![0.0; n];
        if n < 2 {
            return Spline { x, y, s };
        }
        let mut a = x[1] - x[0];
        let mut b = (y[1] - y[0]) / a;
        s[0] = b;
        for j in 2..n {
            let c = x[j] - x[j - 1];
            let d = (y[j] - y[j - 1]) / c;
            s[j - 1] = (b * c + d * a) / (a + c);
            a = c;
            b = d;
        }
        s[n - 1] = 2.0 * b - s[n - 2];
        s[0] = 2.0 * s[0] - s[1];
        if n > 2 {
            let (mut e, mut f, mut g) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
            f[0] = 0.5;
            e[n - 1] = 0.5;
            g[0] = 0.75 * (s[0] + s[1]);
            g[n - 1] = 0.75 * (s[n - 2] + s[n - 1]);
            for j in 1..n - 1 {
                a = (x[j + 1] - x[j - 1]) * 2.0;
                e[j] = (x[j + 1] - x[j]) / a;
                f[j] = (x[j] - x[j - 1]) / a;
                g[j] = 1.5 * s[j];
            }
            for j in 1..n {
                a = 1.0 - f[j - 1] * e[j];
                if j != n - 1 {
                    f[j] /= a;
                }
                g[j] = (g[j] - g[j - 1] * e[j]) / a;
            }
            for j in (0..n - 1).rev() {
                g[j] -= f[j] * g[j + 1];
            }
            s.copy_from_slice(&g);
        }
        Spline { x, y, s }
    }

    pub fn eval(&self, x: f64) -> f64 {
        let n = self.x.len();
        if n < 2 {
            return x;
        }
        let (xs, ys, s) = (&self.x, &self.y, &self.s);
        if x <= xs[0] {
            return ys[0];
        }
        if x >= xs[n - 1] {
            return ys[n - 1];
        }
        let mut j = 1;
        while x > xs[j] {
            j += 1;
        }
        let a = xs[j] - xs[j - 1];
        let b = (x - xs[j - 1]) / a;
        let c = (xs[j] - x) / a;
        (ys[j - 1] * (2.0 - c + b) + s[j - 1] * a * b) * c * c + (ys[j] * (2.0 - b + c) - s[j] * a * c) * b * b
    }
}

pub const TONE_SIZE: usize = 4096;

/// The profile's tone curve over 0-1 (TONE_SIZE samples, linear light in and out).
pub fn tone_table(dcp: &Dcp) -> Vec<f32> {
    let spline = dcp.tone.as_ref().filter(|t| t.len() >= 4).map(|t| {
        let pts: Vec<[f64; 2]> = t.chunks_exact(2).map(|p| [p[0], p[1]]).collect();
        Spline::new(&pts)
    });
    (0..TONE_SIZE)
        .map(|i| {
            let x = i as f64 / (TONE_SIZE - 1) as f64;
            let y = match &spline {
                Some(s) => s.eval(x),
                None => acr3(x),
            };
            y.max(0.0).min(1.0) as f32
        })
        .collect()
}

const D50_XY: [f64; 2] = [0.3457, 0.3585];
const SRGB_TO_PCS: M3 = [0.4361, 0.3851, 0.1431, 0.2225, 0.7169, 0.0606, 0.0139, 0.0971, 0.7141];
const PROPHOTO_TO_PCS: M3 = [0.7977, 0.1352, 0.0313, 0.2880, 0.7119, 0.0001, 0.0, 0.0, 0.8249];
const BRADFORD: M3 = [0.8951, 0.2664, -0.1614, -0.7502, 1.7135, 0.0367, 0.0389, -0.0685, 1.0296];

pub fn pcs() -> [f64; 3] {
    xy_to_xyz(D50_XY)
}
pub fn pcs_to_srgb() -> M3 {
    inv3(&SRGB_TO_PCS)
}
/// Linear sRGB -> linear ProPhoto RGB.
pub fn srgb_to_pp() -> M3 {
    mul3(&inv3(&PROPHOTO_TO_PCS), &SRGB_TO_PCS)
}
pub fn pp_to_srgb() -> M3 {
    inv3(&srgb_to_pp())
}

fn map_white(w1: [f64; 2], w2: [f64; 2]) -> M3 {
    let a = apply3(&BRADFORD, xy_to_xyz(w1)).map(|v| v.max(0.0));
    let b = apply3(&BRADFORD, xy_to_xyz(w2)).map(|v| v.max(0.0));
    let s: [f64; 3] = std::array::from_fn(|i| 0.1f64.max((if a[i] > 0.0 { b[i] / a[i] } else { 10.0 }).min(10.0)));
    mul3(&mul3(&inv3(&BRADFORD), &diag(s)), &BRADFORD)
}

/// How much the first (warmer) illuminant counts at a white point.
pub fn illuminant_weight(dcp: &Dcp, xy: [f64; 2]) -> f64 {
    let ill = &dcp.illuminants;
    if ill.len() < 2 {
        return 1.0;
    }
    let t = xy_to_temp_tint(xy).temp;
    let (t1, t2) = (ill[0].temp, ill[1].temp);
    if t <= t1 {
        return 1.0;
    }
    if t >= t2 {
        return 0.0;
    }
    (1.0 / t - 1.0 / t2) / (1.0 / t1 - 1.0 / t2)
}

fn blend(a: &M3, b: Option<&M3>, g: f64) -> M3 {
    match b {
        Some(b) => std::array::from_fn(|i| g * a[i] + (1.0 - g) * b[i]),
        None => *a,
    }
}

fn norm_forward(m: &M3) -> M3 {
    let xyz = apply3(m, [1.0, 1.0, 1.0]);
    let p = pcs();
    mul3(&diag(std::array::from_fn(|i| p[i] / xyz[i])), m)
}

pub struct DcpTransform {
    pub wb: [f64; 3],
    pub matrix: M3,
    pub g: f64,
}

/// dng_color_spec::SetWhiteXY for a white point: the per-channel multipliers
/// and the matrix from balanced camera RGB to linear sRGB.
pub fn dcp_transform(dcp: &Dcp, asked: [f64; 2]) -> DcpTransform {
    let i1 = &dcp.illuminants[0];
    let i2 = dcp.illuminants.get(1);
    let xy = reachable_white(asked, &|p| blend(&i1.color, i2.map(|i| &i.color), illuminant_weight(dcp, p)));
    let g = illuminant_weight(dcp, xy);
    let cm = blend(&i1.color, i2.map(|i| &i.color), g);
    let mut white = apply3(&cm, xy_to_xyz(xy));
    let mx = white[0].max(white[1]).max(white[2]);
    white = white.map(|v| 1f64.min(0.001f64.max(v / mx)));
    let f1 = i1.forward.as_ref().map(norm_forward);
    let f2 = i2.and_then(|i| i.forward.as_ref()).map(norm_forward);
    let fm = match (&f1, &f2) {
        (Some(a), Some(b)) => Some(blend(a, Some(b), g)),
        (Some(a), None) => Some(*a),
        (None, Some(b)) => Some(*b),
        (None, None) => None,
    };
    let cam_to_pcs = match fm {
        Some(fm) => mul3(&fm, &diag(white.map(|w| 1.0 / w))),
        None => {
            let mut pcs_to_cam = mul3(&cm, &map_white(D50_XY, xy));
            let v = apply3(&pcs_to_cam, pcs());
            let scale = v[0].max(v[1]).max(v[2]);
            for x in &mut pcs_to_cam {
                *x /= scale;
            }
            inv3(&pcs_to_cam)
        }
    };
    DcpTransform { wb: white.map(|w| 1.0 / w), matrix: mul3(&pcs_to_srgb(), &mul3(&cam_to_pcs, &diag(white))), g }
}

/// The hue/saturation map for a white point (blended between the illuminants' maps).
pub fn hue_sat_for(dcp: &Dcp, g: f64) -> Option<HueSat> {
    let a = dcp.illuminants[0].hue_sat.as_ref();
    let b = dcp.illuminants.get(1).and_then(|i| i.hue_sat.as_ref());
    if a.is_none() && b.is_none() {
        return None;
    }
    match (a, b) {
        (Some(a), Some(b)) if g < 1.0 && g > 0.0 && a.data.len() == b.data.len() => Some(HueSat {
            dims: a.dims,
            srgb: a.srgb,
            data: a.data.iter().zip(&b.data).map(|(v, w)| (g * *v as f64 + (1.0 - g) * *w as f64) as f32).collect(),
        }),
        _ => {
            let m = if a.is_some() && (g > 0.0 || b.is_none()) { a } else { b };
            m.cloned()
        }
    }
}

/// Adobe Color's own point curve, used when Lightroom's copy of the look isn't on this computer.
pub const ADOBE_COLOR_CURVE: [[f64; 2]; 7] = [[0.0, 0.0], [22.0, 16.0], [40.0, 35.0], [127.0, 127.0], [224.0, 230.0], [240.0, 246.0], [255.0, 255.0]];

/// Lightroom's brightness for these profiles (the camera's baseline exposure NEF files don't carry).
pub const BASELINE_EXPOSURE: f64 = 0.072;

/// What renders a profile the way Lightroom does.
#[derive(Clone)]
pub struct Rendering {
    pub dcp: Arc<Dcp>,
    pub tables: Vec<HueSat>,
    pub curve: Option<Vec<[f64; 2]>>,
    pub exposure: f64,
}

/// Lightroom's own profile for the camera when it's on this computer, else
/// (Adobe Standard and Adobe Color) the built-in one; None for profiles with neither.
pub fn adobe_rendering(info: &Info, profile: &str) -> Option<Rendering> {
    if info.rendered {
        return None;
    }
    let name = match profile {
        "camera" => "Camera Standard",
        "adobe" | "standard" => "Adobe Standard",
        _ => return None,
    };
    let dcp = info.profile(name).or_else(|| if name == "Adobe Standard" { info.built_in() } else { None })?;
    let mut tables: Vec<HueSat> = dcp.look.iter().cloned().collect();
    let mut curve = None;
    if profile == "adobe" {
        let look = info.adobe.looks.get("Adobe Color");
        if let Some(t) = look.and_then(|l| l.table.as_ref()) {
            tables.push(t.clone());
        }
        curve = Some(match look {
            Some(l) if l.curve.len() >= 2 => l.curve.clone(),
            _ => ADOBE_COLOR_CURVE.to_vec(),
        });
    }
    let exposure = BASELINE_EXPOSURE + dcp.exposure_offset;
    Some(Rendering { dcp, tables, curve, exposure })
}

/// A hue/sat map as an RGBA float texture's pixels: a column per saturation
/// division, a row per hue division within each value division.
pub fn hue_sat_pixels(map: &HueSat) -> (u32, u32, Vec<f32>) {
    let [h, s, v] = map.dims;
    let n = (s * h * v) as usize;
    let mut out = vec![0f32; n * 4];
    for k in 0..n {
        out[k * 4..k * 4 + 3].copy_from_slice(&map.data[k * 3..k * 3 + 3]);
    }
    (s, h * v, out)
}
