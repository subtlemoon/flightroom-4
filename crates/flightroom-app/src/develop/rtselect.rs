//! Selections made from the picture's colours (3.x selection.js): Magic Wand,
//! Quick Selection, Grow, Similar, Color Range, the Paint Bucket's area, and
//! Select > Modify. Pictures are plain RGBA, top row first.

/// Pixels like the seeds' colours (each channel within `tol`, 0-255), as a
/// 0/255 picture: joined to a seed when `contiguous`, anywhere otherwise.
pub fn color_select(rgba: &[u8], w: usize, h: usize, seeds: &[(i64, i64)], tol: f64, contiguous: bool) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let inside: Vec<usize> = seeds.iter().filter(|(x, y)| *x >= 0 && *y >= 0 && (*x as usize) < w && (*y as usize) < h).map(|(x, y)| *y as usize * w + *x as usize).collect();
    if inside.is_empty() {
        return out;
    }
    // A few colours stand for many seeds (a quick selection stroke).
    let step = (inside.len() / 24).max(1);
    let refs: Vec<[f64; 3]> = inside.iter().step_by(step).map(|&i| [0, 1, 2].map(|c| rgba[i * 4 + c] as f64)).collect();
    let like = |i: usize| refs.iter().any(|r| (0..3).all(|c| (rgba[i * 4 + c] as f64 - r[c]).abs() <= tol));
    if !contiguous {
        for (i, o) in out.iter_mut().enumerate() {
            if like(i) {
                *o = 255;
            }
        }
        return out;
    }
    let mut stack = Vec::new();
    for i in inside {
        if out[i] == 0 {
            out[i] = 255;
            stack.push(i);
        }
    }
    while let Some(i) = stack.pop() {
        let x = i % w;
        let next = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), i.checked_sub(w), Some(i + w).filter(|j| *j < w * h)];
        for j in next.into_iter().flatten() {
            if out[j] == 0 && like(j) {
                out[j] = 255;
                stack.push(j);
            }
        }
    }
    out
}

pub const COLOR_RANGES: &[(&str, &str)] = &[
    ("sampled", "Foreground Colour"),
    ("reds", "Reds"),
    ("yellows", "Yellows"),
    ("greens", "Greens"),
    ("cyans", "Cyans"),
    ("blues", "Blues"),
    ("magentas", "Magentas"),
    ("highlights", "Highlights"),
    ("midtones", "Midtones"),
    ("shadows", "Shadows"),
    ("skin", "Skin Tones"),
];

/// Color Range: how much each pixel is like what's asked for, 0-255.
/// `color`: the sampled colour (0-255 a channel).
pub fn color_range(rgba: &[u8], range: &str, color: [f64; 3], fuzz: f64) -> Vec<u8> {
    const SKIN: [[f64; 3]; 4] = [[224.0, 172.0, 140.0], [198.0, 134.0, 103.0], [141.0, 85.0, 60.0], [241.0, 194.0, 167.0]];
    let f = fuzz.max(1.0);
    let hue_of = match range {
        "reds" => 0.0,
        "yellows" => 60.0,
        "greens" => 120.0,
        "cyans" => 180.0,
        "blues" => 240.0,
        _ => 300.0,
    };
    let one = [color];
    let refs: &[[f64; 3]] = if range == "skin" { &SKIN } else { &one };
    rgba.chunks_exact(4)
        .map(|p| {
            let (r, g, b) = (p[0] as f64, p[1] as f64, p[2] as f64);
            let l = (0.3 * r + 0.59 * g + 0.11 * b) / 255.0;
            let a = match range {
                "sampled" | "skin" => {
                    let d = refs.iter().map(|c| ((r - c[0]).powi(2) + (g - c[1]).powi(2) + (b - c[2]).powi(2)).sqrt()).fold(f64::INFINITY, f64::min);
                    1.0 - (d - f * 0.5) / (f * 0.75)
                }
                "highlights" => (l - 0.6) / 0.15,
                "shadows" => (0.4 - l) / 0.15,
                "midtones" => 1.0 - (l - 0.5).abs() / 0.2,
                _ => {
                    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
                    let d = mx - mn;
                    if d < 8.0 {
                        return 0;
                    }
                    let hue = 60.0
                        * if mx == r {
                            ((g - b) / d + 6.0) % 6.0
                        } else if mx == g {
                            (b - r) / d + 2.0
                        } else {
                            (r - g) / d + 4.0
                        };
                    let dh = (hue - hue_of).abs();
                    let dh = dh.min(360.0 - dh);
                    ((30.0 - dh) / 15.0 + 0.5).min(1.0) * (d / 60.0).min(1.0)
                }
            };
            (a.clamp(0.0, 1.0) * 255.0).round() as u8
        })
        .collect()
}

/// Distance (px) from each pixel to the nearest one that is `want`.
fn distance(v: &[u8], w: usize, h: usize, want: bool) -> Vec<f32> {
    let s2 = std::f32::consts::SQRT_2;
    let mut d: Vec<f32> = v.iter().map(|&x| if (x >= 128) == want { 0.0 } else { 1e9 }).collect();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut m = d[i];
            if x > 0 {
                m = m.min(d[i - 1] + 1.0);
            }
            if y > 0 {
                m = m.min(d[i - w] + 1.0);
                if x > 0 {
                    m = m.min(d[i - w - 1] + s2);
                }
                if x + 1 < w {
                    m = m.min(d[i - w + 1] + s2);
                }
            }
            d[i] = m;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut m = d[i];
            if x + 1 < w {
                m = m.min(d[i + 1] + 1.0);
            }
            if y + 1 < h {
                m = m.min(d[i + w] + 1.0);
                if x + 1 < w {
                    m = m.min(d[i + w + 1] + s2);
                }
                if x > 0 {
                    m = m.min(d[i + w - 1] + s2);
                }
            }
            d[i] = m;
        }
    }
    d
}

fn box_blur(v: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    let n = (2 * r + 1) as f32;
    let r = r as isize;
    let mut tmp = vec![0f32; w * h];
    let cx = |x: isize| x.clamp(0, w as isize - 1) as usize;
    let cy = |y: isize| y.clamp(0, h as isize - 1) as usize;
    for y in 0..h {
        let mut s: i32 = (-r..=r).map(|x| v[y * w + cx(x)] as i32).sum();
        for x in 0..w {
            tmp[y * w + x] = s as f32 / n;
            s += v[y * w + cx(x as isize + r + 1)] as i32 - v[y * w + cx(x as isize - r)] as i32;
        }
    }
    let mut out = vec![0u8; w * h];
    for x in 0..w {
        let mut s: f64 = (-r..=r).map(|y| tmp[cy(y) * w + x] as f64).sum();
        for y in 0..h {
            out[y * w + x] = (s / n as f64).round() as u8;
            s += (tmp[cy(y as isize + r + 1) * w + x] - tmp[cy(y as isize - r) * w + x]) as f64;
        }
    }
    out
}

/// Select > Modify on a picture of a selection: "expand" or "contract" by `r`
/// px, "border" `r` px wide, "smooth" with radius `r`.
pub fn modify(v: &[u8], w: usize, h: usize, how: &str, r: f64) -> Vec<u8> {
    let bit = |b: bool| if b { 255u8 } else { 0 };
    let rf = r as f32;
    let hard: Vec<u8> = match how {
        "smooth" => box_blur(v, w, h, (r.round() as usize).max(1)).into_iter().map(|x| bit(x >= 128)).collect(),
        "expand" => distance(v, w, h, true).into_iter().map(|d| bit(d <= rf)).collect(),
        "contract" => distance(v, w, h, false).into_iter().map(|d| bit(d > rf)).collect(),
        _ => {
            let (a, b) = (distance(v, w, h, true), distance(v, w, h, false));
            (0..v.len()).map(|i| bit(if v[i] >= 128 { b[i] <= rf / 2.0 } else { a[i] <= rf / 2.0 })).collect()
        }
    };
    box_blur(&hard, w, h, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 20 x 10 grey picture with two separate red squares, 4 x 4.
    fn pic() -> Vec<u8> {
        let mut p = [90u8, 90, 90, 255].repeat(200);
        for (x0, y0) in [(2usize, 3usize), (12, 3)] {
            for y in y0..y0 + 4 {
                for x in x0..x0 + 4 {
                    p[(y * 20 + x) * 4..][..3].copy_from_slice(&[220, 20, 20]);
                }
            }
        }
        p
    }

    fn count(v: &[u8]) -> usize {
        v.iter().filter(|x| **x >= 128).count()
    }

    #[test]
    fn the_wand_takes_the_joined_area_or_all_alike() {
        let p = pic();
        assert_eq!(count(&color_select(&p, 20, 10, &[(3, 4)], 32.0, true)), 16);
        assert_eq!(count(&color_select(&p, 20, 10, &[(3, 4)], 32.0, false)), 32);
        assert_eq!(count(&color_select(&p, 20, 10, &[(0, 0)], 32.0, true)), 200 - 32);
        assert_eq!(count(&color_select(&p, 20, 10, &[(-1, 4), (50, 50)], 32.0, true)), 0);
    }

    #[test]
    fn colour_ranges_find_their_colours() {
        let p = pic();
        assert_eq!(count(&color_range(&p, "reds", [0.0; 3], 40.0)), 32);
        assert_eq!(count(&color_range(&p, "blues", [0.0; 3], 40.0)), 0);
        assert_eq!(count(&color_range(&p, "sampled", [220.0, 20.0, 20.0], 40.0)), 32);
    }

    #[test]
    fn modify_grows_and_shrinks() {
        let mut v = vec![0u8; 40 * 40];
        for y in 10..30 {
            for x in 10..30 {
                v[y * 40 + x] = 255;
            }
        }
        let wide = |v: &[u8]| v[20 * 40..21 * 40].iter().filter(|x| **x >= 128).count();
        assert_eq!(wide(&modify(&v, 40, 40, "expand", 3.0)), 26);
        assert_eq!(wide(&modify(&v, 40, 40, "contract", 3.0)), 14);
        let b = modify(&v, 40, 40, "border", 4.0);
        assert!(b[20 * 40 + 20] == 0 && b[20 * 40 + 10] > 128);
        assert_eq!(wide(&modify(&v, 40, 40, "smooth", 2.0)), 20);
    }
}
