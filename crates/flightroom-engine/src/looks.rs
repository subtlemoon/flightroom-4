//! Looks (3.x src/develop/looks.js): 3D tables applied to the finished colours
//! in Develop (Basic > Look, with an Amount). The built-in film looks are made
//! here; your own .cube files live in the looks folder and a photo names one as
//! "user:<file>" in its sidecar (fr:Look).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// Row 0 of the hue texture is the colour mixer; rows 1+ a look (up to 65³ colours, 360 a row).
pub const LOOK_W: usize = 360;
const BUILT_N: usize = 33;
const MAX_CUBE: u64 = 32 * 1024 * 1024;

/// A look's table: n³ colours (red fastest), 0-1.
pub struct LookTable {
    pub name: String,
    pub n: usize,
    pub values: Vec<f32>,
}

type Rgb = [f64; 3];
fn clamp(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}
fn luma(c: Rgb) -> f64 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}
fn sat(c: Rgb, k: f64) -> Rgb {
    let y = luma(c);
    c.map(|v| y + (v - y) * k)
}
/// A soft S around the middle: k > 0 adds contrast.
fn scurve(x: f64, k: f64) -> f64 {
    let t = clamp(x);
    let s = t * t * (3.0 - 2.0 * t);
    t + (s - t) * k
}
fn range(x: f64, lo: f64, hi: f64) -> f64 {
    lo + x * (hi - lo)
}
/// Adds a tint to the shadows and another to the highlights.
fn split(c: Rgb, sh: Rgb, hi: Rgb) -> Rgb {
    let y = clamp(luma(c));
    let (ws, wh) = ((1.0 - y).powi(2), y * y);
    [0, 1, 2].map(|i| c[i] + sh[i] * ws + hi[i] * wh)
}
fn mono(c: Rgb, w: Rgb) -> f64 {
    c[0] * w[0] + c[1] * w[1] + c[2] * w[2]
}
fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

type LookFn = fn(Rgb) -> Rgb;

/// The built-in looks: id, name, group, colour -> colour on display (sRGB) values 0-1.
pub const BUILTIN_LOOKS: &[(&str, &str, &str, LookFn)] = &[
    ("fr:soft-fade", "Soft Fade", "Color", |c| sat(c, 0.85).map(|v| range(scurve(v, 0.1), 0.06, 0.95))),
    ("fr:warm-film", "Warm Film", "Color", |c| {
        let d = c.map(|v| range(scurve(v, 0.25), 0.03, 0.98));
        sat(split(d, [0.0, 0.005, 0.02], [0.035, 0.01, -0.03]), 0.9)
    }),
    ("fr:cool-film", "Cool Film", "Color", |c| {
        let d = c.map(|v| range(scurve(v, 0.2), 0.025, 0.98));
        sat(split(d, [-0.02, 0.005, 0.035], [0.005, 0.005, -0.005]), 0.88)
    }),
    ("fr:teal-orange", "Teal & Orange", "Color", |c| {
        let d = c.map(|v| scurve(v, 0.2));
        sat(split(d, [-0.035, 0.015, 0.04], [0.04, 0.012, -0.04]), 1.1)
    }),
    ("fr:golden", "Golden Hour", "Color", |c| {
        let d = c.map(|v| v.powf(0.94));
        let d = [d[0] * 1.04 + 0.01, d[1] * 1.01, d[2] * 0.9];
        sat(d.map(|v| scurve(v, 0.12)), 1.05)
    }),
    ("fr:punch", "Punchy", "Color", |c| sat(c.map(|v| scurve(v, 0.35)), 1.2)),
    ("fr:bleach", "Bleach Bypass", "Color", |c| {
        let y = luma(c);
        c.map(|v| {
            let m = mix(v, y, 0.55);
            let o = if m < 0.5 { 2.0 * m * y } else { 1.0 - 2.0 * (1.0 - m) * (1.0 - y) };
            scurve(o, 0.15)
        })
    }),
    ("fr:mono-classic", "Classic Mono", "B&W", |c| {
        let v = scurve(mono(c, [0.3, 0.6, 0.1]), 0.35);
        [v * 1.015 + 0.004, v, v * 0.97]
    }),
    ("fr:mono-matte", "Matte Mono", "B&W", |c| {
        let v = range(scurve(mono(c, [0.25, 0.65, 0.1]), 0.15), 0.08, 0.94);
        [v, v, v]
    }),
];

fn make_builtin(f: LookFn, n: usize) -> Vec<f32> {
    let mut v = Vec::with_capacity(n * n * n * 3);
    let k = (n - 1) as f64;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let o = f([r as f64 / k, g as f64 / k, b as f64 / k]);
                v.extend(o.map(|x| clamp(x) as f32));
            }
        }
    }
    v
}

/// A .cube file's 3D table (adjust.js readCube).
pub fn read_cube(text: &str, file_name: &str) -> Result<LookTable, String> {
    let mut n = 0usize;
    let mut name = file_name.trim_end_matches(".cube").trim_end_matches(".CUBE").to_string();
    let (mut min, mut max) = ([0f64; 3], [1f64; 3]);
    let mut vals: Vec<f64> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let key = parts.next().unwrap_or("");
        let rest: Vec<&str> = parts.collect();
        let three = |r: &[&str]| -> [f64; 3] { [0, 1, 2].map(|i| r.get(i).and_then(|x| x.parse().ok()).unwrap_or(0.0)) };
        match key {
            "TITLE" => {
                let t = line[5..].trim().trim_matches('"');
                if !t.is_empty() {
                    name = t.to_string();
                }
                continue;
            }
            "LUT_3D_SIZE" => {
                n = rest.first().and_then(|x| x.parse().ok()).unwrap_or(0);
                continue;
            }
            "LUT_1D_SIZE" => return Err("1D .cube files are not supported, only 3D ones".into()),
            "DOMAIN_MIN" => {
                min = three(&rest);
                continue;
            }
            "DOMAIN_MAX" => {
                max = three(&rest);
                continue;
            }
            _ => {}
        }
        if key.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
            continue;
        }
        let v: Vec<f64> = line.split_whitespace().map(|x| x.parse().unwrap_or(f64::NAN)).collect();
        if v.len() >= 3 && v[..3].iter().all(|x| x.is_finite()) {
            vals.extend(&v[..3]);
        }
    }
    if !(2..=65).contains(&n) {
        return Err("No LUT_3D_SIZE between 2 and 65 in the file".into());
    }
    if vals.len() != n * n * n * 3 {
        return Err(format!("Expected {} colours, found {}", n * n * n, vals.len() / 3));
    }
    let values = vals
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let c = i % 3;
            let d = max[c] - min[c];
            clamp((v - min[c]) / if d == 0.0 { 1.0 } else { d }) as f32
        })
        .collect();
    Ok(LookTable { name, n, values })
}

static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Sets where your own looks (.cube files) are kept.
pub fn set_dir(d: PathBuf) {
    *DIR.lock().unwrap() = Some(d);
}

/// The looks folder (made when missing).
pub fn dir() -> Option<PathBuf> {
    let d = DIR.lock().unwrap().clone()?;
    let _ = std::fs::create_dir_all(&d);
    Some(d)
}

/// A plain file name ending in .cube, nothing that could reach outside the folder.
pub fn safe_name(name: &str) -> Option<String> {
    let n = name.trim();
    let ok = !n.is_empty()
        && n.len() <= 120
        && n.to_ascii_lowercase().ends_with(".cube")
        && !n.starts_with('.')
        && !n.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control());
    ok.then(|| n.to_string())
}

/// A look's name as shown.
pub fn look_name(id: &str) -> String {
    if id.is_empty() {
        return "None".into();
    }
    if let Some(b) = BUILTIN_LOOKS.iter().find(|b| b.0 == id) {
        return b.1.into();
    }
    let f = id.strip_prefix("user:").unwrap_or(id);
    f.strip_suffix(".cube").or_else(|| f.strip_suffix(".CUBE")).unwrap_or(f).to_string()
}

/// Your own looks in the folder: (id, name), in name order.
pub fn user_looks() -> Vec<(String, String)> {
    let Some(d) = dir() else { return Vec::new() };
    let mut names: Vec<String> = std::fs::read_dir(d)
        .map(|r| r.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).filter_map(|e| safe_name(&e.file_name().to_string_lossy())).collect())
        .unwrap_or_default();
    names.sort_by_key(|a| a.to_lowercase());
    names.into_iter().map(|f| (format!("user:{f}"), look_name(&format!("user:{f}")))).collect()
}

/// Copies a .cube file into the looks folder (checked first); a different file
/// with the same name gets " 2", " 3"... Its id.
pub fn import(path: &std::path::Path) -> Result<String, String> {
    let d = dir().ok_or("No looks folder")?;
    let file = path.file_name().map(|f| f.to_string_lossy().replace([':', '*', '?', '"', '<', '>', '|'], "_")).unwrap_or_default();
    let n = safe_name(&file).ok_or("Not a .cube file")?;
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX_CUBE {
        return Err("The file is too big for a look".into());
    }
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let t = read_cube(&text, &n)?;
    let stem = &n[..n.len() - 5];
    for k in 1..1000 {
        let cand = if k == 1 { n.clone() } else { format!("{stem} {k}.cube") };
        let p = d.join(&cand);
        match std::fs::read_to_string(&p) {
            Ok(old) if old == text => {
                cache().lock().unwrap().insert(format!("user:{cand}"), Some(Arc::new(t)));
                return Ok(format!("user:{cand}"));
            }
            Ok(_) => continue,
            Err(_) => {
                flightroom_core::library::atomic_write(&p, text.as_bytes()).map_err(|e| e.to_string())?;
                cache().lock().unwrap().insert(format!("user:{cand}"), Some(Arc::new(t)));
                return Ok(format!("user:{cand}"));
            }
        }
    }
    Err("Too many looks with that name".into())
}

pub fn remove(id: &str) -> Result<(), String> {
    let n = safe_name(id.strip_prefix("user:").unwrap_or(id)).ok_or("Not a look's file name")?;
    if let Some(d) = dir() {
        let p = d.join(n);
        if p.is_file() {
            std::fs::remove_file(p).map_err(|e| e.to_string())?;
        }
    }
    cache().lock().unwrap().remove(id);
    Ok(())
}

fn cache() -> &'static Mutex<std::collections::HashMap<String, Option<Arc<LookTable>>>> {
    static C: OnceLock<Mutex<std::collections::HashMap<String, Option<Arc<LookTable>>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// A look's table (None: no look, or its file is gone).
pub fn look_table(id: &str) -> Option<Arc<LookTable>> {
    if id.is_empty() {
        return None;
    }
    if let Some(t) = cache().lock().unwrap().get(id) {
        return t.clone();
    }
    let t = if let Some(b) = BUILTIN_LOOKS.iter().find(|b| b.0 == id) {
        Some(LookTable { name: b.1.into(), n: BUILT_N, values: make_builtin(b.3, BUILT_N) })
    } else {
        let file = id.strip_prefix("user:").unwrap_or(id);
        safe_name(file)
            .and_then(|f| dir().map(|d| d.join(f)))
            .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= MAX_CUBE))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| read_cube(&text, file).ok())
    }
    .map(Arc::new);
    cache().lock().unwrap().insert(id.to_string(), t.clone());
    t
}

/// The look as rows of the mixer's texture (RGBA, from row 1): (rows, data).
pub fn pack_look(t: &LookTable) -> (usize, Vec<f32>) {
    let count = t.n * t.n * t.n;
    let rows = count.div_ceil(LOOK_W);
    let mut data = vec![0f32; LOOK_W * rows * 4];
    for i in 0..count {
        data[i * 4..i * 4 + 3].copy_from_slice(&t.values[i * 3..i * 3 + 3]);
        data[i * 4 + 3] = 1.0;
    }
    (rows, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_cube() {
        let text = "TITLE \"Swap\"\nLUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let t = read_cube(text, "x.cube").unwrap();
        assert_eq!((t.name.as_str(), t.n, t.values.len()), ("Swap", 2, 24));
        assert!(read_cube("LUT_1D_SIZE 4", "a.cube").is_err());
        assert!(read_cube("LUT_3D_SIZE 2\n0 0 0\n", "a.cube").is_err());
    }

    #[test]
    fn builtins_are_made() {
        let t = look_table("fr:punch").unwrap();
        assert_eq!(t.n, BUILT_N);
        // Black stays black, white stays white under Punchy.
        assert!(t.values[..3].iter().all(|v| *v < 0.01));
        assert!(t.values[t.values.len() - 3..].iter().all(|v| *v > 0.99));
        assert_eq!(pack_look(&t).0, (33 * 33 * 33usize).div_ceil(360));
        assert_eq!(look_name("user:Film 01.cube"), "Film 01");
        assert!(safe_name("..\\x.cube").is_none());
    }
}
