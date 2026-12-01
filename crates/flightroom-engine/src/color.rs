//! Colour science for RAW files (3.x src/develop/color.js): white balance as
//! temperature and tint (as Lightroom shows it) and the matrix from camera
//! colours to screen colours, following the DNG specification. Everything is
//! worked out in f64 exactly as the JavaScript does, so the numbers that
//! reach the graphics card are the same.

pub type M3 = [f64; 9];

pub fn mul3(a: &M3, b: &M3) -> M3 {
    let mut o = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            for k in 0..3 {
                o[r * 3 + c] += a[r * 3 + k] * b[k * 3 + c];
            }
        }
    }
    o
}

pub fn apply3(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r * 3] * v[0] + m[r * 3 + 1] * v[1] + m[r * 3 + 2] * v[2])
}

pub fn inv3(m: &M3) -> M3 {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let aa = e * i - f * h;
    let bb = -(d * i - f * g);
    let cc = d * h - e * g;
    let det = a * aa + b * bb + c * cc;
    [aa, -(b * i - c * h), b * f - c * e, bb, a * i - c * g, -(a * f - c * d), cc, -(a * h - b * g), a * e - b * d].map(|x| x / det)
}

pub fn diag(v: [f64; 3]) -> M3 {
    [v[0], 0.0, 0.0, 0.0, v[1], 0.0, 0.0, 0.0, v[2]]
}

/// JavaScript's Math.hypot for two values (not the same rounding as f64::hypot).
pub fn hypot2(a: f64, b: f64) -> f64 {
    js_hypot(&[a, b])
}

/// Math.hypot as V8 computes it: scaled by the largest value, summed with
/// Kahan compensation, then the square root, times the scale.
pub fn js_hypot(v: &[f64]) -> f64 {
    let mut max = 0f64;
    for x in v {
        let a = x.abs();
        if a.is_infinite() {
            return f64::INFINITY;
        }
        if a.is_nan() {
            return f64::NAN;
        }
        max = max.max(a);
    }
    if max == 0.0 {
        return 0.0;
    }
    let mut sum = 0f64;
    let mut comp = 0f64;
    for x in v {
        let r = x / max;
        let s = r * r - comp;
        let p = sum + s;
        comp = (p - sum) - s;
        sum = p;
    }
    sum.sqrt() * max
}

// Robertson's isotemperature lines (as in the DNG SDK): mired, u, v, slope.
const TABLE: [[f64; 4]; 31] = [
    [0.0, 0.18006, 0.26352, -0.24341], [10.0, 0.18066, 0.26589, -0.25479], [20.0, 0.18133, 0.26846, -0.26876],
    [30.0, 0.18208, 0.27119, -0.28539], [40.0, 0.18293, 0.27407, -0.30470], [50.0, 0.18388, 0.27709, -0.32675],
    [60.0, 0.18494, 0.28021, -0.35156], [70.0, 0.18611, 0.28342, -0.37915], [80.0, 0.18740, 0.28668, -0.40955],
    [90.0, 0.18880, 0.28997, -0.44278], [100.0, 0.19032, 0.29326, -0.47888], [125.0, 0.19462, 0.30141, -0.58204],
    [150.0, 0.19962, 0.30921, -0.70471], [175.0, 0.20525, 0.31647, -0.84901], [200.0, 0.21142, 0.32312, -1.0182],
    [225.0, 0.21807, 0.32909, -1.2168], [250.0, 0.22511, 0.33439, -1.4512], [275.0, 0.23247, 0.33904, -1.7298],
    [300.0, 0.24010, 0.34308, -2.0637], [325.0, 0.24792, 0.34655, -2.4681], [350.0, 0.25591, 0.34951, -2.9641],
    [375.0, 0.26400, 0.35200, -3.5814], [400.0, 0.27218, 0.35407, -4.3633], [425.0, 0.28039, 0.35577, -5.3762],
    [450.0, 0.28863, 0.35714, -6.7262], [475.0, 0.29685, 0.35823, -8.5955], [500.0, 0.30505, 0.35907, -11.324],
    [525.0, 0.31320, 0.35968, -15.628], [550.0, 0.32129, 0.36011, -23.325], [575.0, 0.32931, 0.36038, -40.770],
    [600.0, 0.33724, 0.36051, -116.45],
];
const TINT_SCALE: f64 = -3000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TempTint {
    pub temp: f64,
    pub tint: f64,
}

pub fn xy_to_temp_tint([x, y]: [f64; 2]) -> TempTint {
    let u = (2.0 * x) / (1.5 - x + 6.0 * y);
    let v = (3.0 * y) / (1.5 - x + 6.0 * y);
    let (mut last_dt, mut last_du, mut last_dv) = (0.0, 0.0, 0.0);
    for i in 1..=30 {
        let (mut du, mut dv) = (1.0, TABLE[i][3]);
        let len = hypot2(du, dv);
        du /= len;
        dv /= len;
        let mut uu = u - TABLE[i][1];
        let mut vv = v - TABLE[i][2];
        let mut dt = -uu * dv + vv * du;
        if dt <= 0.0 || i == 30 {
            if dt > 0.0 {
                dt = 0.0;
            }
            dt = -dt;
            let f = if i == 1 { 0.0 } else { dt / (last_dt + dt) };
            let temp = 1e6 / (TABLE[i - 1][0] * f + TABLE[i][0] * (1.0 - f));
            uu = u - (TABLE[i - 1][1] * f + TABLE[i][1] * (1.0 - f));
            vv = v - (TABLE[i - 1][2] * f + TABLE[i][2] * (1.0 - f));
            du = du * (1.0 - f) + last_du * f;
            dv = dv * (1.0 - f) + last_dv * f;
            let l2 = hypot2(du, dv);
            du /= l2;
            dv /= l2;
            return TempTint { temp, tint: (uu * du + vv * dv) * TINT_SCALE };
        }
        last_dt = dt;
        last_du = du;
        last_dv = dv;
    }
    TempTint { temp: 5000.0, tint: 0.0 }
}

pub fn temp_tint_to_xy(temp: f64, tint: f64) -> [f64; 2] {
    let r = 1e6 / temp;
    let offset = tint * (1.0 / TINT_SCALE);
    for i in 0..30 {
        if r < TABLE[i + 1][0] || i == 29 {
            let f = (TABLE[i + 1][0] - r) / (TABLE[i + 1][0] - TABLE[i][0]);
            let mut u = TABLE[i][1] * f + TABLE[i + 1][1] * (1.0 - f);
            let mut v = TABLE[i][2] * f + TABLE[i + 1][2] * (1.0 - f);
            let (mut uu1, mut vv1) = (1.0, TABLE[i][3]);
            let mut l = hypot2(uu1, vv1);
            uu1 /= l;
            vv1 /= l;
            let (mut uu2, mut vv2) = (1.0, TABLE[i + 1][3]);
            l = hypot2(uu2, vv2);
            uu2 /= l;
            vv2 /= l;
            let mut uu3 = uu1 * f + uu2 * (1.0 - f);
            let mut vv3 = vv1 * f + vv2 * (1.0 - f);
            l = hypot2(uu3, vv3);
            uu3 /= l;
            vv3 /= l;
            u += uu3 * offset;
            v += vv3 * offset;
            return [(1.5 * u) / (u - 4.0 * v + 2.0), v / (u - 4.0 * v + 2.0)];
        }
    }
    [0.3457, 0.3585]
}

pub fn xy_to_xyz([x, y]: [f64; 2]) -> [f64; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

fn xyz_to_xy([x, y, z]: [f64; 3]) -> [f64; 2] {
    let s = x + y + z;
    if s > 0.0 {
        [x / s, y / s]
    } else {
        [0.3457, 0.3585]
    }
}

/// XYZ->camera matrix for a white point, blended between the measured ones.
pub fn camera_matrix(matrices: &[(f64, M3)], xy: [f64; 2]) -> M3 {
    if matrices.is_empty() {
        return [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    }
    if matrices.len() == 1 {
        return matrices[0].1;
    }
    let temp = xy_to_temp_tint(xy).temp;
    let (lo, hi) = (&matrices[0], &matrices[matrices.len() - 1]);
    let g = js_clamp01((1.0 / temp - 1.0 / hi.0) / (1.0 / lo.0 - 1.0 / hi.0));
    std::array::from_fn(|k| g * lo.1[k] + (1.0 - g) * hi.1[k])
}

/// Math.min(1, Math.max(0, x)).
pub fn js_clamp01(x: f64) -> f64 {
    1f64.min(0f64.max(x))
}

/// The white point a camera neutral (1/multipliers) corresponds to.
pub fn neutral_to_xy(matrices: &[(f64, M3)], neutral: [f64; 3]) -> [f64; 2] {
    let mut xy = [0.3457, 0.3585];
    for _ in 0..30 {
        let next = xyz_to_xy(apply3(&inv3(&camera_matrix(matrices, xy)), neutral));
        if (next[0] - xy[0]).abs() + (next[1] - xy[1]).abs() < 1e-7 {
            return next;
        }
        xy = next;
    }
    xy
}

/// The camera's As Shot white as Temp and Tint, rounded as the panel shows them.
pub fn as_shot_temp_tint(as_shot: [f64; 3], matrices: &[(f64, M3)]) -> TempTint {
    let neutral = as_shot.map(|m| 1.0 / m);
    let t = xy_to_temp_tint(neutral_to_xy(matrices, neutral));
    TempTint { temp: js_round(t.temp / 50.0) * 50.0, tint: js_round(t.tint) }
}

/// Math.round: halves go up (toward +infinity).
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

const MIN_WHITE: f64 = 1.0 / 16.0;
const D50_XY: [f64; 2] = [0.3457, 0.3585];
const BRADFORD: M3 = [0.8951, 0.2664, -0.1614, -0.7502, 1.7135, 0.0367, 0.0389, -0.0685, 1.0296];
const D65: [f64; 3] = [0.95047, 1.0, 1.08883];
const XYZ_TO_SRGB: M3 = [3.2404542, -1.5371385, -0.4985314, -0.969266, 1.8760108, 0.041556, 0.0556434, -0.2040259, 1.0572252];

fn reachable(cm: &dyn Fn([f64; 2]) -> M3, xy: [f64; 2]) -> bool {
    let n = apply3(&cm(xy), xy_to_xyz(xy));
    let (mn, mx) = (n[0].min(n[1]).min(n[2]), n[0].max(n[1]).max(n[2]));
    if mn / mx < MIN_WHITE {
        return false;
    }
    let c = apply3(&BRADFORD, xy_to_xyz(xy));
    let d = apply3(&BRADFORD, D65);
    c.iter().zip(&d).all(|(v, d)| *v > 0.0 && d / v <= 10.0 && d / v >= 0.1)
}

/// The white asked for, or where the line from D50 toward it leaves what the sensor can see.
pub fn reachable_white(xy: [f64; 2], cm: &dyn Fn([f64; 2]) -> M3) -> [f64; 2] {
    if reachable(cm, xy) {
        return xy;
    }
    let at = |t: f64| [D50_XY[0] + (xy[0] - D50_XY[0]) * t, D50_XY[1] + (xy[1] - D50_XY[1]) * t];
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let m = (lo + hi) / 2.0;
        if reachable(cm, at(m)) {
            lo = m;
        } else {
            hi = m;
        }
    }
    at(lo)
}

fn adapt(from: [f64; 3], to: [f64; 3]) -> M3 {
    let a = apply3(&BRADFORD, from).map(|v| v.max(0.0));
    let b = apply3(&BRADFORD, to).map(|v| v.max(0.0));
    let s: [f64; 3] = std::array::from_fn(|i| 0.1f64.max((if a[i] > 0.0 { b[i] / a[i] } else { 10.0 }).min(10.0)));
    mul3(&inv3(&BRADFORD), &mul3(&diag(s), &BRADFORD))
}

/// Multipliers (smallest = 1) and the matrix from balanced camera RGB to linear sRGB, for a white balance.
pub fn color_transform(matrices: &[(f64, M3)], temp: f64, tint: f64) -> ([f64; 3], M3) {
    let xy = reachable_white(temp_tint_to_xy(temp, tint), &|p| camera_matrix(matrices, p));
    let m = camera_matrix(matrices, xy);
    let white = xy_to_xyz(xy);
    let neutral = apply3(&m, white);
    let mul = neutral.map(|n| 1.0 / n);
    let lo = mul[0].min(mul[1]).min(mul[2]);
    let wb = mul.map(|m| m / lo);
    let cam_to_xyz = mul3(&inv3(&m), &diag(neutral.map(|n| n * lo)));
    let mut to_srgb = mul3(&XYZ_TO_SRGB, &mul3(&adapt(white, D65), &cam_to_xyz));
    let w = apply3(&to_srgb, [1.0, 1.0, 1.0]);
    let floor = w[0].max(w[1]).max(w[2]) / 4.0;
    for k in 0..9 {
        to_srgb[k] /= w[k / 3].max(floor);
    }
    (wb, to_srgb)
}
