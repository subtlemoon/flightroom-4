//! What the develop shader reads besides the photo, worked out on the
//! processor: the tone curve and colour mixer tables, colour grading,
//! calibration (3.x luts.js), the tone mappers' uniforms (tonemap.js), the
//! glow plan (glow.js) and the colour noise model (noise.js).

use crate::params::Settings;
use crate::profile::Spline;
use std::f64::consts::PI;

pub const CURVE_SIZE: usize = 1024;
pub const HUE_SIZE: usize = 360;

/// A point curve as Lightroom draws it (sorted, one point per input, Adobe's spline).
pub fn point_curve(points: &[[f64; 2]]) -> Spline {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
    let mut out: Vec<[f64; 2]> = Vec::new();
    for p in pts {
        if out.last().map_or(true, |l| p[0] > l[0]) {
            out.push(p);
        }
    }
    Spline::new(&out)
}

const REGIONS: [(&str, f64, f64); 4] = [("pShadows", 0.0, 0.5), ("pDarks", 0.0, 0.75), ("pLights", 0.25, 1.0), ("pHighlights", 0.5, 1.0)];

pub fn parametric(s: &Settings, x: f64) -> f64 {
    let a = s.or("pSplitS", 25.0) / 100.0;
    let b = (a + 0.01).max(s.or("pSplitM", 50.0) / 100.0);
    let c = (b + 0.01).max(s.or("pSplitH", 75.0) / 100.0);
    let t0 = if x < a {
        (x / a) * 0.25
    } else if x < b {
        0.25 + ((x - a) / (b - a)) * 0.25
    } else if x < c {
        0.5 + ((x - b) / (c - b)) * 0.25
    } else {
        0.75 + ((x - c) / (1.0 - c)) * 0.25
    };
    let mut y = x;
    for (k, lo, hi) in REGIONS {
        let v = s.g(k);
        if v == 0.0 || t0 <= lo || t0 >= hi {
            continue;
        }
        let t = (t0 - lo) / (hi - lo);
        y += (v / 100.0) * 0.11 * (PI * t).sin().powf(1.5);
    }
    y
}

fn clamp01(v: f64) -> f64 {
    v.max(0.0).min(1.0)
}

/// RGBA: the RGB curve with the region sliders (after `look`'s own curve), then red, green and blue.
pub fn curve_table(s: &Settings, look: Option<&[[f64; 2]]>) -> Vec<f32> {
    let fns: Vec<Spline> = (0..4).map(|i| point_curve(&s.curve(i).iter().map(|[x, y]| [x / 255.0, y / 255.0]).collect::<Vec<_>>())).collect();
    let pre = look.map(|l| point_curve(&l.iter().map(|[x, y]| [x / 255.0, y / 255.0]).collect::<Vec<_>>()));
    let mut out = vec![0f32; CURVE_SIZE * 4];
    for i in 0..CURVE_SIZE {
        let x = i as f64 / (CURVE_SIZE - 1) as f64;
        let p = match &pre {
            Some(p) => p.eval(x),
            None => x,
        };
        out[i * 4] = clamp01(fns[0].eval(parametric(s, clamp01(p)))) as f32;
        for c in 1..4 {
            out[i * 4 + c] = clamp01(fns[c].eval(x)) as f32;
        }
    }
    out
}

/// A mask's own curve (one channel set: its RGB curve, red, green, blue), without the region sliders.
pub fn curve_table_of(curves: &[Vec<[f64; 2]>; 4]) -> Vec<f32> {
    let mut s = Settings::defaults(crate::color::TempTint { temp: 5000.0, tint: 0.0 }, "adobe");
    for k in ["pShadows", "pDarks", "pLights", "pHighlights"] {
        s.set(k, 0.0);
    }
    s.curves = curves.clone();
    curve_table(&s, None)
}

pub const MIXER_HUES: [f64; 8] = [356.0, 33.3, 52.1, 86.0, 162.3, 229.3, 277.9, 336.3];

fn js_mod(a: f64, b: f64) -> f64 {
    a % b
}

pub fn hue_table(s: &Settings) -> Vec<f32> {
    let mut out = vec![0f32; HUE_SIZE * 4];
    let mut order: Vec<(f64, usize)> = MIXER_HUES.iter().enumerate().map(|(i, h)| (*h, i)).collect();
    order.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let n = order.len();
    for h in 0..HUE_SIZE {
        let hf = h as f64;
        let mut k = n - 1;
        for (t, o) in order.iter().enumerate() {
            if o.0 <= hf {
                k = t;
            }
        }
        let (a, i) = order[k];
        let (b0, j) = order[(k + 1) % n];
        let x = js_mod(hf - a + 360.0, 360.0);
        let span = js_mod(b0 - a + 360.0, 360.0);
        let w = 0.5 - 0.5 * (PI * (x / span).min(1.0)).cos();
        let mix = |kind: &str| (s.g(&format!("{kind}{i}")) * (1.0 - w) + s.g(&format!("{kind}{j}")) * w) / 100.0;
        out[h * 4] = mix("hue") as f32;
        out[h * 4 + 1] = mix("sat") as f32;
        out[h * 4 + 2] = mix("lum") as f32;
        out[h * 4 + 3] = mix("gray") as f32;
    }
    out
}

const GRADE_HUE: f64 = -13.55;
const GRADE_LUMA: f64 = -0.394;
const GRADE_K: [f64; 4] = [0.3108, 0.7623, 0.4859, 0.3055];

/// JavaScript's (+v.toFixed(5)): rounded to 5 decimals, half away from zero on the decimal digits.
fn fixed5(v: f64) -> f64 {
    format!("{:.5}", v).parse::<f64>().unwrap_or(v) + 0.0
}

/// Colour grading per region (shadows, midtones, highlights, global): the RGB tint the shader adds.
pub fn grade_tints(s: &Settings) -> [[f64; 3]; 4] {
    let keys = ["gShadow", "gMid", "gHigh", "gGlobal"];
    std::array::from_fn(|r| {
        let k = keys[r];
        let h = js_mod(js_mod(s.g(&format!("{k}Hue")) + GRADE_HUE, 360.0) + 360.0, 360.0) / 60.0;
        let x = 1.0 - (js_mod(h, 2.0) - 1.0).abs();
        let ts = [[1.0, x, 0.0], [x, 1.0, 0.0], [0.0, 1.0, x], [0.0, x, 1.0], [x, 0.0, 1.0], [1.0, 0.0, x]];
        let t = ts[(h.floor() as usize).min(5)];
        let mean = (t[0] + t[1] + t[2]) / 3.0;
        let luma = 0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2];
        let off = (1.0 - GRADE_LUMA) * mean + GRADE_LUMA * luma;
        let amt = (s.g(&format!("{k}Sat")) / 100.0).min(1.0) * GRADE_K[r];
        t.map(|v| fixed5((v - off) * amt))
    })
}

/// Calibration: turns and strengthens each primary, keeping grey grey (row-major).
pub fn calibration_matrix(s: &Settings) -> [f64; 9] {
    const Y: [f64; 3] = [0.2126, 0.7152, 0.0722];
    let cols: Vec<[f64; 3]> = [("red", 0), ("green", 1), ("blue", 2)]
        .iter()
        .map(|(k, i)| {
            let mut e = [0.0; 3];
            e[*i] = 1.0;
            let y = Y[*i];
            let mut v = e.map(|x| x - y);
            let a = ((s.g(&format!("{k}Hue")) / 100.0) * 30.0 * PI) / 180.0;
            let (c, sn, k3) = (a.cos(), a.sin(), 1.0 / 3f64.sqrt());
            let cr = [k3 * (v[2] - v[1]), k3 * (v[0] - v[2]), k3 * (v[1] - v[0])];
            v = std::array::from_fn(|j| v[j] * c + cr[j] * sn);
            let sat = 1.0 + (s.g(&format!("{k}Sat")) / 100.0) * 0.6;
            v.map(|x| y + x * sat)
        })
        .collect();
    let mut m: [f64; 9] = std::array::from_fn(|i| cols[i % 3][i / 3]);
    for r in 0..3 {
        let sum = m[r * 3] + m[r * 3 + 1] + m[r * 3 + 2];
        for c in 0..3 {
            m[r * 3 + c] /= sum;
        }
    }
    m
}

// --- Tone mappers (tonemap.js tonemapUniforms) ------------------------------

const MIDDLE_GRAY: f64 = 0.18;

fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    hi.min(lo.max(x))
}

pub fn active_tone_map(s: &Settings) -> &str {
    let m = s.tone_map.as_str();
    if !m.is_empty() && m != "none" && m != "standard" {
        return m;
    }
    if m == "none" || m == "standard" {
        return if s.profile == "agx" && m.is_empty() { "agx" } else { "none" };
    }
    if s.profile == "agx" {
        "agx"
    } else {
        "none"
    }
}

pub struct ToneMap {
    pub mode: f64,
    pub a: [f64; 4],
    pub b: [f64; 4],
    pub hue: f64,
}

pub fn tonemap_uniforms(s: &Settings) -> ToneMap {
    match active_tone_map(s) {
        "sigmoid" => {
            let contrast = clamp(s.or("sigmoidContrast", 1.5), 0.2, 10.0);
            let skew = clamp(s.or("sigmoidSkew", 0.0), -1.0, 1.0);
            let preserve = clamp(s.n.get("sigmoidHue").map_or(0.0, |v| v / 100.0), 0.0, 1.0);
            let pp = 3f64.powf(-skew);
            let k = MIDDLE_GRAY.powf(-1.0 / pp) - 1.0;
            let pf = (contrast * (1.0 - MIDDLE_GRAY)) / (pp * (1.0 - MIDDLE_GRAY.powf(1.0 / pp)));
            ToneMap { mode: 1.0, a: [pf, pp, k, preserve], b: [0.0; 4], hue: preserve }
        }
        "agx" => {
            let contrast = clamp(s.or("agxContrast", 1.0), 0.2, 4.0);
            let saturation = clamp(s.or("agxSat", 1.0), 0.0, 3.0);
            let desat = clamp(s.n.get("agxDesat").map_or(0.35, |v| v / 100.0), 0.0, 1.0);
            ToneMap { mode: 2.0, a: [contrast, saturation, desat, 0.0], b: [0.0; 4], hue: 0.0 }
        }
        "filmic" => {
            let white = clamp(s.or("filmicWhiteEv", 4.0), 0.5, 16.0);
            let black = clamp(s.or("filmicBlackEv", -8.0), -20.0, -0.5);
            let contrast = clamp(s.or("filmicContrast", 1.3), 0.2, 5.0);
            let preserve = clamp(s.n.get("filmicHue").map_or(1.0, |v| v / 100.0), 0.0, 1.0);
            let span = white - black;
            let t0 = -black / span;
            let t1 = t0 * 0.65;
            let t2 = t0 + (1.0 - t0) * 0.35;
            let raw = contrast * (span / 12.0) * 0.85;
            let max_toe = (3.0 * MIDDLE_GRAY) / (3.0 * t0 - 2.0 * t1);
            let max_sh = (3.0 * (1.0 - MIDDLE_GRAY)) / (3.0 * (1.0 - t0) - 2.0 * (1.0 - t2));
            let slope = raw.min(0.95 * max_toe.min(max_sh));
            let y1 = MIDDLE_GRAY - slope * (t0 - t1);
            let y2 = MIDDLE_GRAY + slope * (t2 - t0);
            ToneMap { mode: 3.0, a: [black, 1.0 / span, t0, slope], b: [t1, y1, t2, y2], hue: preserve }
        }
        _ => ToneMap { mode: 0.0, a: [0.0; 4], b: [0.0; 4], hue: 0.0 },
    }
}

// --- Glow (glow.js glowPlan) -------------------------------------------------

pub const GLOW_EDGE: f64 = 1024.0;
pub const LEVELS: usize = 7;
pub const DIRECTIONAL: [f64; 2] = [4.0, 5.0];

fn log_lerp3([a, b, c]: [f64; 3], t: f64) -> f64 {
    let (la, lb, lc) = (a.ln(), b.ln(), c.ln());
    (la * 2.0 * (t - 0.5) * (t - 1.0) - lb * 4.0 * t * (t - 1.0) + lc * 2.0 * t * (t - 0.5)).exp()
}
const RANGE_E: [f64; 3] = [0.0742, 0.02305, 0.0005];
const RANGE_N: [f64; 3] = [4.24, 1.043, 0.3445];
const RANGE_K: [f64; 3] = [6.157, 11.48, 12.64];
const SPREAD_SIGMA: [f64; 3] = [0.006235, 0.01606, 0.1118];
const SPREAD_GAIN: [f64; 3] = [0.791, 1.0, 1.032];
const GATE: [f64; 2] = [0.031, 1.105];
const WARM: [f64; 3] = [2.018, 1.037, 0.516];
const COOL: [f64; 3] = [0.421, 0.942, 1.408];
const HAL_COOL: [f64; 5] = [0.2187, 0.0, 0.0, 0.084, 0.8608];
const HAL_MID: [f64; 5] = [0.1268, 0.0078, 0.0004, 0.0844, 0.7081];
const HAL_WARM: [f64; 5] = [0.0, 0.0356, 0.0965, 0.06, 1.0083];
const SOFT_SIGMA: [f64; 3] = [0.000691, 0.00177, 0.003381];

fn lerp<const N: usize>(a: [f64; N], b: [f64; N], t: f64) -> [f64; N] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

pub fn glow_tint(warmth: f64) -> [f64; 3] {
    let w = (-1f64).max(1f64.min(warmth / 100.0));
    if w >= 0.0 {
        lerp([1.0; 3], WARM, w)
    } else {
        lerp([1.0; 3], COOL, -w)
    }
}

pub fn halation_color(warmth: f64) -> [f64; 5] {
    let w = (-1f64).max(1f64.min(warmth / 100.0));
    if w >= 0.0 {
        lerp(HAL_MID, HAL_WARM, w)
    } else {
        lerp(HAL_MID, HAL_COOL, -w)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlowPlan {
    pub style: f64,
    pub gain: f64,
    pub amount: f64,
    pub mode: f64,
    pub w: [f64; 4],
    pub pre: f64,
    pub blur: [f64; 2],
    pub mix: [f64; 2],
    pub tint: [f64; 3],
    pub fin: [f64; 4],
    pub fin2: [f64; 4],
    /// Motion and Streak: direction (photo units per oriented px), trail length, one-sided, width across.
    pub dir: Option<[f64; 2]>,
    pub len: f64,
    pub one: f64,
    pub across: f64,
}

/// Whether any glow is drawn (masks aren't drawn by 4.0 yet: the renderer refuses them).
pub fn glow_used(s: &Settings) -> bool {
    s.g("glow") > 0.0
}

pub fn glow_plan(s: &Settings, exposure: f64, o2p: &[f64; 9]) -> GlowPlan {
    let gs = s.g("glowStyle");
    let st = if [1.0, 2.0, 3.0, 4.0, 5.0].contains(&gs) { gs } else { 2.0 };
    let range = clamp01(s.or("glowRange", 50.0) / 100.0);
    let spread = clamp01(s.or("glowSpread", 50.0) / 100.0);
    let r_e = log_lerp3(RANGE_E, range) / RANGE_E[1];
    let r_n = log_lerp3(RANGE_N, range) / RANGE_N[1];
    let r_k = log_lerp3(RANGE_K, range) / RANGE_K[1];
    let size = log_lerp3(SPREAD_SIGMA, spread) / SPREAD_SIGMA[1];
    let gain = log_lerp3(SPREAD_GAIN, spread);
    let shift = (range - 0.5) * 0.5;
    let mut p = GlowPlan {
        style: st,
        gain: 2f64.powf(exposure),
        amount: 0f64.max(s.g("glow") / 100.0),
        mode: 0.0,
        w: [0.0; 4],
        pre: 0.0,
        blur: [0.0; 2],
        mix: [1.0, 0.0],
        tint: [1.0; 3],
        fin: [0.0; 4],
        fin2: [0.0; 4],
        dir: None,
        len: 0.0,
        one: 0.0,
        across: 0.0,
    };
    let warmth = s.g("glowWarmth");
    if st == 3.0 {
        let [g, b, cg, cb, h] = halation_color(warmth);
        p.mode = 1.0;
        p.w = [0.02f64.max(0.97f64.min(0.5204 - shift)), 10.0, 0.0, 0.0];
        p.pre = 0.000758;
        p.blur = [0.0005 * size, 0.00662 * size];
        p.mix = [1.0 - 0.7619, 0.7619];
        p.fin = [27.28 * gain, g, b, 0.0];
        p.fin2 = [cg, cb, h, 0.0];
        return p;
    }
    if st == 1.0 {
        p.mode = 2.0;
        p.blur = [0.004266 * size, 0.0];
        p.tint = glow_tint(warmth);
        p.fin = [0.5342, 0.46, 0f64.max(0.3303 - shift), 0.05f64.max(0.6109 - shift)];
        return p;
    }
    let (e, n, k, pre, len, one) = match st as u32 {
        4 => (0.00437, 0.5526, 11.53, 0.00029, 0.0685, 1.0),
        5 => (0.03201, 0.8234, 19.87, 0.00029, 0.08125, 0.0),
        _ => (0.02305, 1.043, 11.48, 0.000836, 0.0, 0.0),
    };
    p.w = [e * r_e, n * r_n, k * r_k * gain, 0.0];
    p.pre = pre;
    p.tint = glow_tint(warmth);
    p.fin = [GATE[0], GATE[1], 0.0, 0.0];
    if !DIRECTIONAL.contains(&st) {
        p.blur = [SPREAD_SIGMA[1] * size, 0.0];
        return p;
    }
    let a = (s.g("glowDirection") * PI) / 180.0;
    let (dx, dy) = (a.cos(), a.sin());
    p.dir = Some([o2p[0] * dx + o2p[1] * dy, o2p[3] * dx + o2p[4] * dy]);
    p.len = len * size;
    p.one = one;
    p.across = log_lerp3(SOFT_SIGMA, clamp01(s.or("glowSoftness", 50.0) / 100.0));
    p
}

// --- Colour noise (noise.js noiseModel) ----------------------------------------

pub const NOISE_BINS: usize = 8;
const NOISE_LO: f64 = -10.0;
const NOISE_STEP: f64 = 1.25;

pub(crate) fn f16_table() -> &'static [f32] {
    use std::sync::OnceLock;
    static T: OnceLock<Vec<f32>> = OnceLock::new();
    T.get_or_init(|| (0..65536u32).map(|h| half::f16::from_bits(h as u16).to_f32()).collect())
}

/// How noisy the photo's colour is per brightness. `frame`: half floats (camera
/// RGB), `wb` multipliers and `cam` (column-major, as the shaders get it: f32).
pub fn noise_model(w: usize, h: usize, data: &[u16], wb: [f64; 3], cam: [f32; 9]) -> [f32; 12] {
    let f16 = f16_table();
    let step = 1usize.max(((w * h) as f64 / 60000.0).sqrt().floor() as usize);
    let mut bins: Vec<Vec<f32>> = vec![Vec::new(); NOISE_BINS];
    let m: [f64; 9] = cam.map(|v| v as f64);
    let [w0, w1, w2] = wb;
    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x + 1 < w {
            let i = (y * w + x) * 3;
            let px = |o: usize| -> (f64, f64, f64) {
                let r = (f16[data[i + o] as usize] as f64 * w0).min(1.0);
                let g = (f16[data[i + o + 1] as usize] as f64 * w1).min(1.0);
                let b = (f16[data[i + o + 2] as usize] as f64 * w2).min(1.0);
                (m[0] * r + m[3] * g + m[6] * b, m[1] * r + m[4] * g + m[7] * b, m[2] * r + m[5] * g + m[8] * b)
            };
            let (ar, ag, ab) = px(0);
            let (cr, cg, cb) = px(3);
            let ya = 0.2126 * ar + 0.7152 * ag + 0.0722 * ab;
            let yc = 0.2126 * cr + 0.7152 * cg + 0.0722 * cb;
            let k = crate::color::js_round((((ya + yc) / 2.0).max(1e-4).log2() - NOISE_LO) / NOISE_STEP);
            if k >= 0.0 && k < NOISE_BINS as f64 {
                let dr = ar - ya - (cr - yc);
                let db = ab - ya - (cb - yc);
                let d = dr * dr + db * db;
                if !d.is_nan() && d != f64::INFINITY {
                    bins[k as usize].push(d as f32);
                }
            }
            x += step;
        }
        y += step;
    }
    let mut out = [0f32; 12];
    for k in 0..NOISE_BINS {
        if bins[k].len() < 200 {
            continue;
        }
        let a = &mut bins[k];
        a.sort_by(|x, y| x.partial_cmp(y).unwrap());
        out[k] = (a[a.len() >> 1] as f64 / (4.0 * std::f64::consts::LN_2)) as f32;
    }
    let known: Vec<usize> = (0..NOISE_BINS).filter(|k| out[*k] > 0.0).collect();
    for k in 0..NOISE_BINS {
        if out[k] > 0.0 {
            continue;
        }
        out[k] = if known.is_empty() {
            1e-8
        } else {
            let mut best = known[0];
            for &j in &known[1..] {
                if (j as i64 - k as i64).abs() < (best as i64 - k as i64).abs() {
                    best = j;
                }
            }
            out[best]
        };
    }
    out
}
