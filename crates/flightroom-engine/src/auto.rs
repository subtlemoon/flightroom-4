//! Auto white balance, the white balance selector and Auto tone (3.x develop.jsx
//! sampleGrid, wbFrom, autoTone and the stage's average/stats/colorAt).

use crate::color::js_round;
use crate::info::Info;
use crate::params::Settings;
use crate::render::{auto_exposure, camera_transform, temp_tint_for, Source};

/// A small copy of the photo's camera colours (rows top first), for Auto and the selector.
pub struct Grid {
    pub gw: usize,
    pub gh: usize,
    pub data: Vec<f32>,
}

/// sampleGrid: every `step`th pixel, four taps averaged, about `edge` on the long side.
pub fn sample_grid(src: &Source, edge: usize) -> Grid {
    let h2f = crate::luts::f16_table();
    let (w, h) = (src.w as usize, src.h as usize);
    let step = (w.max(h) as f64 / edge as f64).ceil().max(1.0) as usize;
    let (gw, gh) = (w / step, h / step);
    let half = (step >> 1).max(1);
    let d = &src.data;
    let mut out = vec![0f32; gw * gh * 3];
    for y in 0..gh {
        for x in 0..gw {
            let (mut r, mut g, mut b) = (0f64, 0f64, 0f64);
            for (dx, dy) in [(0, 0), (half, 0), (0, half), (half, half)] {
                let i = ((y * step + dy) * w + x * step + dx) * 3;
                if i + 2 >= d.len() {
                    continue;
                }
                r += h2f[d[i] as usize] as f64;
                g += h2f[d[i + 1] as usize] as f64;
                b += h2f[d[i + 2] as usize] as f64;
            }
            let o = (y * gw + x) * 3;
            out[o] = (r / 4.0) as f32;
            out[o + 1] = (g / 4.0) as f32;
            out[o + 2] = (b / 4.0) as f32;
        }
    }
    Grid { gw, gh, data: out }
}

pub struct Stats {
    pub median: f64,
    pub p99: f64,
    pub p02: f64,
    pub spread: f64,
}

impl Grid {
    /// Average camera colour of the parts that are neither clipped nor near black (grey world).
    pub fn average(&self) -> Option<[f64; 3]> {
        let mut sum = [0f64; 3];
        let mut n = 0;
        for p in self.data.chunks_exact(3) {
            let mx = p[0].max(p[1]).max(p[2]);
            if mx > 0.97 || mx < 0.01 {
                continue;
            }
            for j in 0..3 {
                sum[j] += p[j] as f64;
            }
            n += 1;
        }
        (n > 0).then(|| sum.map(|v| v / n as f64))
    }

    /// The camera colour at photo coordinates (0-1), 3x3 averaged.
    pub fn at(&self, u: f64, w: f64) -> Option<[f64; 3]> {
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&w) || self.gw == 0 || self.gh == 0 {
            return None;
        }
        let cx = js_round(u * (self.gw - 1) as f64) as isize;
        let cy = js_round(w * (self.gh - 1) as f64) as isize;
        let mut sum = [0f64; 3];
        let mut n = 0;
        for y in cy - 1..=cy + 1 {
            for x in cx - 1..=cx + 1 {
                if x < 0 || y < 0 || x >= self.gw as isize || y >= self.gh as isize {
                    continue;
                }
                let i = (y as usize * self.gw + x as usize) * 3;
                for j in 0..3 {
                    sum[j] += self.data[i + j] as f64;
                }
                n += 1;
            }
        }
        Some(sum.map(|c| c / n as f64))
    }

    /// Brightness spread at this white balance (linear, before the sliders).
    pub fn stats(&self, info: &Info, s: &Settings) -> Option<Stats> {
        let n = self.gw * self.gh;
        if n == 0 {
            return None;
        }
        let (wb, m, _) = camera_transform(info, s);
        let mut ys: Vec<f32> = (0..n)
            .map(|i| {
                let r = 1f64.min(self.data[i * 3] as f64 * wb[0]);
                let g = 1f64.min(self.data[i * 3 + 1] as f64 * wb[1]);
                let b = 1f64.min(self.data[i * 3 + 2] as f64 * wb[2]);
                let (lr, lg, lb) = (m[0] * r + m[1] * g + m[2] * b, m[3] * r + m[4] * g + m[5] * b, m[6] * r + m[7] * g + m[8] * b);
                1e-5f64.max(0.2126 * lr + 0.7152 * lg + 0.0722 * lb) as f32
            })
            .collect();
        ys.sort_by(|a, b| a.total_cmp(b));
        let at = |q: f64| ys[(ys.len() - 1).min((ys.len() as f64 * q).floor() as usize)] as f64;
        Some(Stats { median: at(0.5), p99: at(0.99), p02: at(0.02), spread: (at(0.99) / at(0.02)).log2() })
    }
}

/// wbFrom: Temp and Tint (rounded as 3.x) that make camera colour `cam` neutral, or None for a
/// spot that's pure black or clipped.
pub fn wb_from(info: &Info, profile: &str, cam: Option<[f64; 3]>) -> Option<(f64, f64)> {
    let cam = cam?;
    if info.matrices.is_empty() || cam.iter().any(|v| !(*v > 0.0)) {
        return None;
    }
    let t = temp_tint_for(info, profile, cam);
    let temp = 50000f64.min(2000f64.max(js_round(t.temp / 50.0) * 50.0));
    let tint = 150f64.min((-150f64).max(js_round(t.tint)));
    Some((temp, tint))
}

/// autoTone: exposure for a good middle, then pull in clipping highlights and lift crushed shadows.
pub fn auto_tone(info: &Info, s: &Settings, st: &Stats) -> [(&'static str, f64); 6] {
    let base = auto_exposure(info, s);
    let exposure = js_round((-4f64).max(4f64.min((0.17 / st.median).log2() - base)) * 20.0) / 20.0;
    let k = 2f64.powf(exposure + base);
    let hi = (st.p99 * k).max(1e-4).log2();
    let lo = (st.p02 * k).max(1e-5).log2();
    let r = |v: f64| js_round(100f64.min((-100f64).max(v)));
    [
        ("exposure", exposure),
        ("contrast", r(if st.spread < 6.0 { 10.0 } else if st.spread > 9.0 { -10.0 } else { 0.0 })),
        ("highlights", r(if hi > -0.3 { -(hi + 0.3) * 35.0 } else { 0.0 })),
        ("shadows", r(if lo < -6.0 { (-6.0 - lo) * 12.0 } else { 0.0 })),
        ("whites", r(if hi < -0.8 { (-0.8 - hi) * 20.0 } else { 0.0 })),
        ("blacks", r(if lo > -5.0 { -(lo + 5.0) * 10.0 } else { -5.0 })),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // 3.x's photos' info.json (fr4 inputs) and tempTintFor's answers from 3.x's own code (node).
    const CANON: &str = r#"{
  "width": 6000,
  "height": 4000,
  "orientation": 8,
  "asShot": [
    1.6464844,
    1.0,
    1.7265625
  ],
  "matrices": [
    [
      2856.0,
      [
        0.832,
        -0.1998,
        -0.0078,
        -0.3476,
        1.0481,
        0.348,
        -0.0384,
        0.1349,
        0.5901
      ]
    ],
    [
      6504.0,
      [
        0.7457,
        -0.0671,
        -0.0937,
        -0.4849,
        1.2495,
        0.2643,
        -0.1213,
        0.2354,
        0.5492
      ]
    ]
  ],
  "camera": "Canon EOS 80D",
  "settings": {},
  "curves": {},
  "own": {},
  "look": null,
  "adobe": {
    "profiles": {},
    "looks": {}
  },
  "denoised": false,
  "lens": null,
  "rendered": false,
  "psd": null
}"#;
    const NIKON: &str = r#"{
  "width": 8256,
  "height": 5504,
  "orientation": 1,
  "asShot": [
    2.0292969,
    1.0,
    1.109375
  ],
  "matrices": [
    [
      2856.0,
      [
        1.4496,
        -0.8028,
        0.0682,
        -0.465,
        1.2681,
        0.2185,
        -0.021,
        0.0781,
        0.8334
      ]
    ],
    [
      6504.0,
      [
        1.3705,
        -0.6004,
        -0.14,
        -0.5464,
        1.3568,
        0.2062,
        -0.094,
        0.1706,
        0.7618
      ]
    ]
  ],
  "camera": "Nikon Z 7 2",
  "settings": {},
  "curves": {},
  "own": {},
  "look": null,
  "adobe": {
    "profiles": {},
    "looks": {}
  },
  "denoised": false,
  "lens": {
    "k": [
      0.05675792694091797,
      -0.010601043701171875,
      0.01681041717529297
    ],
    "q": 0.08830070495605469,
    "dx": 35.375,
    "dy": 59.9609375,
    "required": true
  },
  "rendered": false,
  "psd": null
}"#;

    #[test]
    fn temp_tint_for_matches_3x() {
        let cases = [
            (CANON, [0.5, 0.45, 0.3], 2000.0, -150.0),
            (CANON, [0.2, 0.3, 0.25], 6356.745923612452, -150.0),
            (NIKON, [0.5, 0.45, 0.3], 2041.5467971645512, -96.76993930186575),
            (NIKON, [0.2, 0.3, 0.25], 4438.209051949522, -42.00118409813369),
        ];
        for (json, n, temp, tint) in cases {
            let info = Info::parse(json).unwrap();
            let t = temp_tint_for(&info, "adobe", n);
            assert!((t.temp - temp).abs() < 1e-6 && (t.tint - tint).abs() < 1e-6, "{n:?}: {} {}", t.temp, t.tint);
        }
        let info = Info::parse(NIKON).unwrap();
        assert_eq!(wb_from(&info, "adobe", Some([0.2, 0.3, 0.25])), Some((4450.0, -42.0)));
        assert_eq!(wb_from(&info, "adobe", Some([0.0, 0.3, 0.25])), None);
    }

    /// The rig's photos (3.x's inputs), when they're here: grid, stats, Auto tone and Auto WB as 3.x's.
    #[test]
    fn auto_matches_3x_on_rig_photos() {
        use crate::color::as_shot_temp_tint;
        let cases = [
            ("IMG_9251", [0.026966260746121407, 0.25795993208885193, 0.000009999999747378752], [1.6, -10.0, -35.0, 96.0, 0.0, -5.0], (2000.0, 43.0)),
            ("JWL_7451", [0.06534437835216522, 0.2390192598104477, 0.0029062966350466013], [0.35, 0.0, 0.0, 12.0, 0.0, -5.0], (7850.0, 6.0)),
        ];
        for (ph, st3, tone3, wb3) in cases {
            let dir = std::path::Path::new("/tmp/rig/inputs").join(ph);
            let (Ok(json), Ok(frim)) = (std::fs::read_to_string(dir.join("info.json")), std::fs::read(dir.join("overview.frim"))) else { continue };
            let info = Info::parse(&json).unwrap();
            let g = sample_grid(&crate::render::parse_frame(&frim).unwrap(), 320);
            assert_eq!((g.gw, g.gh), (292, 195));
            let s = Settings::defaults(as_shot_temp_tint(info.as_shot, &info.matrices), "adobe");
            let st = g.stats(&info, &s).unwrap();
            assert_eq!([st.median as f32, st.p99 as f32, st.p02 as f32], st3.map(|v| v as f32), "{ph}");
            let tone: Vec<f64> = auto_tone(&info, &s, &st).iter().map(|x| x.1).collect();
            assert_eq!(tone, tone3.to_vec(), "{ph}");
            assert_eq!(wb_from(&info, "adobe", g.average()), Some(wb3), "{ph}");
        }
    }
}
