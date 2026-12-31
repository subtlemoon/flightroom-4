//! Finds stars: where they are, how bright, how wide.

use crate::maths::{med_mad, median, Map};
use rayon::prelude::*;

#[derive(Clone, Copy, Debug)]
pub struct Star {
    /// Pixels, the middle of the first pixel at 0.
    pub x: f32,
    pub y: f32,
    /// Light above the sky, summed over the star.
    pub flux: f32,
    /// Its highest value above the sky.
    pub peak: f32,
    /// Width at half its height, pixels.
    pub fwhm: f32,
    /// How far its glow reaches before it's lost in the sky, pixels.
    pub reach: f32,
}

pub struct Found {
    /// Brightest first.
    pub stars: Vec<Star>,
    /// The noise of the sky.
    pub noise: f32,
}

impl Found {
    /// The usual star's width: the middle one of the clear, unclipped stars.
    pub fn fwhm(&self) -> f32 {
        let mut v: Vec<f32> = self.stars.iter().filter(|s| s.peak < 0.8 && s.peak > 12.0 * self.noise).take(400).map(|s| s.fwhm).collect();
        if v.len() < 5 {
            v = self.stars.iter().take(400).map(|s| s.fwhm).collect();
        }
        median(&mut v)
    }
}

/// The sky under the stars: medians of blocks (outliers cut), read smoothly between them.
pub fn sky(p: &[f32], w: usize, h: usize, block: usize) -> Map {
    let (gw, gh) = (w.div_ceil(block).max(1), h.div_ceil(block).max(1));
    let px: Vec<f32> = (0..gw * gh)
        .into_par_iter()
        .map(|i| {
            let (x0, x1) = (i % gw * w / gw, (i % gw + 1) * w / gw);
            let (y0, y1) = (i / gw * h / gh, (i / gw + 1) * h / gh);
            let step = (((x1 - x0) * (y1 - y0)) / 1500).max(1);
            let mut v: Vec<f32> = (y0..y1).flat_map(|y| p[y * w + x0..y * w + x1].iter().copied()).step_by(step).collect();
            let (m, s) = med_mad(&mut v.clone());
            v.retain(|x| *x < m + 2.0 * s.max(1e-7));
            median(&mut v)
        })
        .collect();
    // Each block evened with its neighbours, so one full of stars doesn't stand out.
    let med: Vec<f32> = (0..gw * gh)
        .map(|i| {
            let (x, y) = ((i % gw) as isize, (i / gw) as isize);
            let mut v: Vec<f32> = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (x + dx, y + dy))).filter(|(a, b)| *a >= 0 && *b >= 0 && *a < gw as isize && *b < gh as isize).map(|(a, b)| px[b as usize * gw + a as usize]).collect();
            median(&mut v)
        })
        .collect();
    Map::new(gw, gh, med)
}

/// Finds the stars of a plane of light (at most `most`, the brightest).
pub fn find(p: &[f32], w: usize, h: usize, most: usize) -> Found {
    if w < 32 || h < 32 {
        return Found { stars: vec![], noise: 0.0 };
    }
    let bg = sky(p, w, h, 48);
    let mut flat = vec![0f32; w * h];
    flat.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
        bg.row((y as f32 + 0.5) / h as f32, 0.5 / w as f32, 1.0 / w as f32, o);
        o.iter_mut().zip(&p[y * w..]).for_each(|(o, p)| *o = p - *o);
    });
    let step = (w * h / 300_000).max(1);
    let noise = med_mad(&mut flat.iter().step_by(step).copied().collect::<Vec<_>>()).1.max(1e-7);
    // A little blur, so noise makes few false peaks.
    let soft = crate::maths::blur(&flat, w, h, 0.9);
    let soft_noise = med_mad(&mut soft.iter().step_by(step).copied().collect::<Vec<_>>()).1.max(1e-7);
    let least = 6.0 * soft_noise;
    const M: usize = 5;
    let mut stars: Vec<Star> = (M..h - M)
        .into_par_iter()
        .flat_map_iter(|y| {
            let (soft, flat) = (&soft, &flat);
            (M..w - M).filter_map(move |x| {
                let i = y * w + x;
                let v = soft[i];
                if v < least || v < soft[i - 1] || v < soft[i - w] || v < soft[i - w - 1] || v < soft[i - w + 1] || v <= soft[i + 1] || v <= soft[i + w] || v <= soft[i + w - 1] || v <= soft[i + w + 1] {
                    return None;
                }
                measure(flat, w, h, x, y, noise)
            })
        })
        .collect();
    stars.sort_unstable_by(|a, b| b.flux.total_cmp(&a.flux));
    // A burnt-out star's flat top gives several peaks: the first keeps the place.
    let cell = 16usize;
    let (gw, gh) = (w / cell + 1, h / cell + 1);
    let mut grid: Vec<Vec<u32>> = vec![Vec::new(); gw * gh];
    let mut kept: Vec<Star> = Vec::new();
    for s in stars {
        let (cx, cy) = (s.x as usize / cell, s.y as usize / cell);
        let near = (cy.saturating_sub(4)..=(cy + 4).min(gh - 1)).any(|b| {
            (cx.saturating_sub(4)..=(cx + 4).min(gw - 1)).any(|a| {
                grid[b * gw + a].iter().any(|&k| {
                    let o = &kept[k as usize];
                    (o.x - s.x).hypot(o.y - s.y) < (0.75 * o.fwhm).clamp(2.0, 60.0)
                })
            })
        });
        if !near {
            grid[cy * gw + cx].push(kept.len() as u32);
            kept.push(s);
            if kept.len() >= most {
                break;
            }
        }
    }
    // Stars are all about as wide as each other; only burnt-out ones spread.
    // Anything much wider is a bright patch of nebula.
    let mut found = Found { stars: kept, noise };
    let usual = found.fwhm().max(1.5);
    let burnt = 0.95 * p.iter().step_by(step).copied().fold(0.0, f32::max);
    found.stars.retain(|s| s.fwhm < 3.5 * usual || (s.fwhm < 10.0 * usual && p[(s.y.round() as usize).min(h - 1) * w + (s.x.round() as usize).min(w - 1)] >= burnt.max(0.9)));
    found
}

/// Measures the star whose top is at x, y; None when it isn't shaped like one.
fn measure(f: &[f32], w: usize, h: usize, x: usize, y: usize, noise: f32) -> Option<Star> {
    let at = |x: isize, y: isize| if x >= 0 && y >= 0 && x < w as isize && y < h as isize { f[y as usize * w + x as usize] } else { 0.0 };
    let (xi, yi) = (x as isize, y as isize);
    let peak = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))).map(|(dx, dy)| at(xi + dx, yi + dy)).fold(0.0, f32::max);
    if peak < 4.0 * noise {
        return None;
    }
    // Rings outward: the middle value of each, until the glow is lost or rises again.
    let ring = |r: f32| -> f32 {
        let n = ((r * 6.3) as usize).clamp(8, 32);
        let mut v = [0f32; 32];
        for (i, o) in v[..n].iter_mut().enumerate() {
            let (s, c) = (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
            *o = at(xi + (r * c).round() as isize, yi + (r * s).round() as isize);
        }
        median(&mut v[..n])
    };
    let floor = (1.0 * noise).max(0.004 * peak.min(0.25));
    let most = (w.min(h) as f32 / 12.0).clamp(12.0, 90.0);
    let (mut half, mut reach, mut last) = (0.0, 0.0, peak);
    let mut r = 1.0;
    while r < most {
        let v = ring(r);
        if half == 0.0 && v < 0.5 * peak {
            half = r - (0.5 * peak - v) / (last - v).max(1e-9) * if r > 1.0 { ring_step(r) } else { 1.0 };
        }
        // A star's glow keeps falling off; what levels out is the nebula behind it.
        if half > 0.0 && r > 2.5 * half && v > last * 0.94 {
            break;
        }
        reach = r;
        if v < floor {
            break;
        }
        last = v;
        r += ring_step(r + ring_step(r));
    }
    if half == 0.0 || half > 0.6 * most {
        return None;
    }
    // Its middle and light, within twice its half width.
    let n = (2.0 * half).ceil().clamp(2.0, 40.0) as isize;
    let (mut sx, mut sy, mut s, mut sxx, mut syy, mut sxy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for dy in -n..=n {
        for dx in -n..=n {
            if dx * dx + dy * dy <= n * n {
                let v = (at(xi + dx, yi + dy) as f64).max(0.0);
                s += v;
                sx += v * dx as f64;
                sy += v * dy as f64;
                sxx += v * (dx * dx) as f64;
                syy += v * (dy * dy) as f64;
                sxy += v * (dx * dy) as f64;
            }
        }
    }
    if s <= 0.0 {
        return None;
    }
    let (mx, my) = (sx / s, sy / s);
    if mx.hypot(my) > (half as f64).max(1.2) {
        return None;
    }
    // Long and thin: a satellite's trail, a wire, a ridge of nebula.
    let (a, b, c) = (sxx / s - mx * mx, syy / s - my * my, sxy / s - mx * my);
    let d = ((a - b).powi(2) / 4.0 + c * c).sqrt();
    let (big, small) = ((a + b) / 2.0 + d, (a + b) / 2.0 - d);
    if small <= 0.0 || (big / small).sqrt() > 2.4 {
        return None;
    }
    // Wider than anything sharp for its brightness: a patch of nebula, not a star.
    let mid = ring((3.0 * half).max(3.0));
    if mid > 0.45 * peak {
        return None;
    }
    Some(Star { x: x as f32 + mx as f32, y: y as f32 + my as f32, flux: s as f32, peak, fwhm: (2.0 * half).max(1.0), reach })
}

fn ring_step(r: f32) -> f32 {
    if r < 8.0 {
        1.0
    } else {
        (r * 0.12).max(1.0)
    }
}

/// Made-up skies for the tests: noise that's the same each time.
#[cfg(test)]
pub mod fake {
    pub struct Rng(pub u64);
    impl Rng {
        pub fn f(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) as f64 / (1u64 << 31) as f64) as f32
        }
        pub fn normal(&mut self) -> f32 {
            let u = self.f().max(1e-9);
            (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * self.f()).cos()
        }
    }

    /// Stars: x, y, height.
    pub fn places(n: usize, w: usize, h: usize, seed: u64) -> Vec<[f32; 3]> {
        let mut r = Rng(seed);
        (0..n).map(|_| [r.f() * w as f32, r.f() * h as f32, 0.02 * (1.0 / (r.f() + 0.01)).powf(0.8)]).collect()
    }

    pub fn draw(p: &mut [f32], w: usize, h: usize, stars: &[[f32; 3]], sigma: f32) {
        for s in stars {
            let n = (sigma * 5.0).ceil() as isize;
            let (cx, cy) = (s[0].round() as isize, s[1].round() as isize);
            for y in (cy - n).max(0)..=(cy + n).min(h as isize - 1) {
                for x in (cx - n).max(0)..=(cx + n).min(w as isize - 1) {
                    let d = (x as f32 - s[0]).powi(2) + (y as f32 - s[1]).powi(2);
                    p[y as usize * w + x as usize] += s[2] * (-d / (2.0 * sigma * sigma)).exp();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_was_drawn() {
        let (w, h) = (500, 400);
        let mut r = fake::Rng(5);
        // A sky brighter to one side, with noise.
        let mut p: Vec<f32> = (0..w * h).map(|i| 0.05 + 0.03 * (i % w) as f32 / w as f32 + 0.002 * r.normal()).collect();
        let stars = fake::places(60, w - 40, h - 40, 9).into_iter().map(|s| [s[0] + 20.0, s[1] + 20.0, s[2] + 0.03]).collect::<Vec<_>>();
        fake::draw(&mut p, w, h, &stars, 1.5);
        let f = find(&p, w, h, 500);
        let hit = stars.iter().filter(|s| f.stars.iter().any(|t| (t.x - s[0]).hypot(t.y - s[1]) < 0.4)).count();
        assert!(hit >= 52, "found {hit} of 60");
        assert!(f.stars.len() <= 63, "{} stars from 60", f.stars.len());
        assert!((f.fwhm() - 3.53).abs() < 0.6, "fwhm {}", f.fwhm());
    }

    #[test]
    fn noise_has_no_stars() {
        let mut r = fake::Rng(1);
        let p: Vec<f32> = (0..300 * 300).map(|_| 0.1 + 0.01 * r.normal()).collect();
        assert!(find(&p, 300, 300, 100).stars.len() < 3);
    }
}
