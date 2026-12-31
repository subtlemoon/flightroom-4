//! Small numeric helpers: medians, noise, blurs and maps.

use rayon::prelude::*;

/// The median (the vector's order changes). 0 for none.
pub fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let k = v.len() / 2;
    *v.select_nth_unstable_by(k, f32::total_cmp).1
}

/// Value at fraction `q` (0..1) of the sorted values.
pub fn quantile(v: &mut [f32], q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let k = ((v.len() - 1) as f32 * q.clamp(0.0, 1.0)).round() as usize;
    *v.select_nth_unstable_by(k, f32::total_cmp).1
}

/// Median and noise (1.4826 x the median distance from it: outliers don't count).
pub fn med_mad(v: &mut [f32]) -> (f32, f32) {
    let m = median(v);
    for x in v.iter_mut() {
        *x = (*x - m).abs();
    }
    (m, 1.4826 * median(v))
}

/// The Gaussian weights 0..=r (one side), summing to 1 over both.
fn kernel(sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).ceil().max(1.0) as usize;
    let mut k: Vec<f32> = (0..=r).map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp()).collect();
    let s = k[0] + 2.0 * k[1..].iter().sum::<f32>();
    k.iter_mut().for_each(|v| *v /= s);
    k
}

/// Convolves a plane with a symmetric kernel (`k[0]` the middle, taps `step` apart), rows then columns; edges repeat.
pub fn convolve(src: &[f32], w: usize, h: usize, k: &[f32], step: usize) -> Vec<f32> {
    let r = (k.len() - 1) * step;
    let mut tmp = vec![0f32; w * h];
    tmp.par_chunks_mut(w).zip(src.par_chunks(w)).for_each(|(o, s)| {
        for x in 0..w {
            let mut v = s[x] * k[0];
            if x >= r && x + r < w {
                for (i, &c) in k.iter().enumerate().skip(1) {
                    v += c * (s[x - i * step] + s[x + i * step]);
                }
            } else {
                for (i, &c) in k.iter().enumerate().skip(1) {
                    v += c * (s[x.saturating_sub(i * step)] + s[(x + i * step).min(w - 1)]);
                }
            }
            o[x] = v;
        }
    });
    let mut out = vec![0f32; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
        for (d, s) in o.iter_mut().zip(&tmp[y * w..]) {
            *d = s * k[0];
        }
        for (i, &c) in k.iter().enumerate().skip(1) {
            let a = &tmp[y.saturating_sub(i * step) * w..][..w];
            let b = &tmp[(y + i * step).min(h - 1) * w..][..w];
            for ((d, a), b) in o.iter_mut().zip(a).zip(b) {
                *d += c * (a + b);
            }
        }
    });
    out
}

pub fn blur(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma < 0.3 {
        return src.to_vec();
    }
    convolve(src, w, h, &kernel(sigma), 1)
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A small picture read at fractional places over the whole photo (0..1), smoothly.
#[derive(Clone, Default)]
pub struct Map {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Map {
    pub fn new(w: usize, h: usize, px: Vec<f32>) -> Map {
        debug_assert_eq!(px.len(), w * h);
        Map { w, h, px }
    }

    /// One row of samples: `out[i]` at u = u0 + i du, at height v.
    pub fn row(&self, v: f32, u0: f32, du: f32, out: &mut [f32]) {
        let y = (v * self.h as f32 - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (y0, fy) = (y as usize, y.fract());
        let y1 = (y0 + 1).min(self.h - 1);
        let (a, b) = (&self.px[y0 * self.w..][..self.w], &self.px[y1 * self.w..][..self.w]);
        for (i, o) in out.iter_mut().enumerate() {
            let x = ((u0 + i as f32 * du) * self.w as f32 - 0.5).clamp(0.0, (self.w - 1) as f32);
            let (x0, fx) = (x as usize, x.fract());
            let x1 = (x0 + 1).min(self.w - 1);
            let p = a[x0] + (a[x1] - a[x0]) * fx;
            let q = b[x0] + (b[x1] - b[x0]) * fx;
            *o = p + (q - p) * fy;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blurs_keep_the_light() {
        let mut p = vec![0f32; 41 * 31];
        p[15 * 41 + 20] = 1.0;
        for b in [blur(&p, 41, 31, 2.0)] {
            assert!((b.iter().sum::<f32>() - 1.0).abs() < 1e-4);
            assert!((b[15 * 41 + 18] - b[15 * 41 + 22]).abs() < 1e-7);
        }
        let (m, s) = med_mad(&mut [1.0, 1.1, 0.9, 1.0, 50.0]);
        assert!(m == 1.0 && s < 0.2);
    }
}
