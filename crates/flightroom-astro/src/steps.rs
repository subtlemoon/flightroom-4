//! Processing one picture with Siril: the settings, the commands they make, and
//! running them. Every step's result is kept, so a change redoes only what
//! comes after it.

use crate::siril::{News, Siril};
use crate::{Cancel, STOPPED};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::{DefaultHasher, HashMap};
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Steps {
    /// Taken off each side first (crop), percent.
    pub trim: f64,
    /// Lines from the camera's electronics taken off (fixbanding), 0..100; up and down instead of across.
    pub banding: f64,
    pub banding_vert: bool,
    /// Background extraction (subsky): light pollution and gradients taken off.
    pub bg: bool,
    /// The smooth model (RBF), else a polynomial of `degree`.
    pub bg_rbf: bool,
    pub bg_degree: u32,
    pub bg_samples: u32,
    pub bg_tolerance: f64,
    pub bg_smooth: f64,
    /// Photometric colour: the picture is found in the sky (platesolve) and its
    /// stars set to their catalogued colours (pcc).
    pub stars: bool,
    pub target: String,
    /// Where it points (degrees); the lens (mm) and pixel size (µm), 0 = as the photo says.
    pub ra: f64,
    pub dec: f64,
    pub focal: f64,
    pub pixel: f64,
    /// Remove green noise (rmgreen).
    pub green: bool,
    /// Deconvolution (rl), iterations; 0 = off.
    pub sharpen: u32,
    /// Noise reduction (denoise), 0..100.
    pub denoise: f64,
    /// "auto" (autostretch) | "levels" (mtf) | "asinh" | "ghs" (ght) | "none".
    pub stretch: String,
    /// Auto: where black is (sigmas under the sky), and how bright the sky ends up.
    pub shadows: f64,
    pub sky: f64,
    /// Levels: black, white, and how much what's between is lifted (0..100).
    pub low: f64,
    pub high: f64,
    pub lift: f64,
    pub asinh: f64,
    pub asinh_black: f64,
    /// Generalised hyperbolic: strength D, intensity B, symmetry, shadow and highlight protection.
    pub d: f64,
    pub b: f64,
    pub sp: f64,
    pub lp: f64,
    pub hp: f64,
    /// Colour saturation (satu), -100..100.
    pub sat: f64,
}

impl Default for Steps {
    fn default() -> Self {
        Steps {
            trim: 0.0,
            banding: 0.0,
            banding_vert: false,
            bg: false,
            bg_rbf: true,
            bg_degree: 1,
            bg_samples: 20,
            bg_tolerance: 1.0,
            bg_smooth: 0.5,
            stars: false,
            target: String::new(),
            ra: 0.0,
            dec: 0.0,
            focal: 0.0,
            pixel: 0.0,
            green: false,
            sharpen: 0,
            denoise: 0.0,
            stretch: "auto".into(),
            shadows: -2.8,
            sky: 0.2,
            low: 0.0,
            high: 1.0,
            lift: 60.0,
            asinh: 100.0,
            asinh_black: 0.0,
            d: 3.0,
            b: 3.0,
            sp: 0.01,
            lp: 0.0,
            hp: 0.9,
            sat: 0.0,
        }
    }
}

pub struct Step {
    /// What it's called while it runs.
    pub name: &'static str,
    pub cmds: Vec<String>,
    /// Slow enough at full size to keep its result.
    slow: bool,
    /// Without it the rest still works (finding the stars needs the internet).
    may_fail: bool,
}

impl Steps {
    /// Auto: what suits most deep-sky pictures.
    pub fn auto(&self) -> Steps {
        Steps { bg: true, green: true, denoise: 50.0, stretch: "auto".into(), sat: 30.0, ..self.clone() }
    }

    /// In the order Siril's own guide works: on the linear picture first, then the stretch.
    pub fn list(&self) -> Vec<Step> {
        let mut v = Vec::new();
        let mut add = |name, cmds: Vec<String>, slow, may_fail| v.push(Step { name, cmds, slow, may_fail });
        // Before the background: the lines would be measured with it.
        if self.banding > 0.0 {
            add("Removing banding", vec![format!("fixbanding {} 1{}", num(self.banding / 25.0), if self.banding_vert { " -vertical" } else { "" })], false, true);
        }
        if self.bg {
            // The smooth model leaves out what's far brighter than the rest, so a strong gradient
            // has to go first: or the bright corner stays, and it bites into the nebula.
            let model = if self.bg_rbf {
                vec![
                    format!("subsky 1 -samples={} -tolerance={}", self.bg_samples, num(self.bg_tolerance)),
                    format!("subsky -rbf -samples={} -tolerance={} -smooth={}", self.bg_samples, num(self.bg_tolerance), num(self.bg_smooth)),
                ]
            } else {
                vec![format!("subsky {} -samples={} -tolerance={}", self.bg_degree, self.bg_samples, num(self.bg_tolerance))]
            };
            add("Taking off the background", model, false, true);
        }
        if self.found() {
            let mut p = format!("platesolve {},{} -noflip", num(self.ra), num(self.dec));
            if self.focal > 0.0 {
                p += &format!(" -focal={}", num(self.focal));
            }
            if self.pixel > 0.0 {
                p += &format!(" -pixelsize={}", num(self.pixel));
            }
            // Gaia: with its usual list (NOMAD), Siril 1.4.6 leaves out the stars' own colors
            // and takes them all for blue ones of 10,000 K.
            add("Matching the star catalog", vec![p, "pcc -catalog=gaia".into()], true, true);
        }
        if self.sharpen > 0 {
            add("Sharpening", vec!["makepsf stars".into(), format!("rl -iters={} -tv -alpha=3000", self.sharpen)], true, true);
        }
        if self.denoise > 0.0 {
            add("Reducing noise", vec![format!("denoise -mod={}", num(self.denoise / 100.0))], true, false);
        }
        // After the noise reduction: that needs three colours, and this makes green out of
        // the other two (Siril's denoise fills such places with garbage).
        if self.green {
            add("Removing green noise", vec!["rmgreen".into()], false, false);
        }
        match self.stretch.as_str() {
            // Each colour by itself evens the sky out; not once the stars have set the colours.
            "auto" => add("Stretching", vec![format!("autostretch {}{} {}", if self.found() { "-linked " } else { "" }, num(self.shadows), num(self.sky))], false, false),
            // Each step of 33 is ten times brighter in the dark parts.
            "levels" => add("Stretching", vec![format!("mtf {} {} {}", num(self.low.min(0.95)), num(0.5 * 10f64.powf(-self.lift / 33.0)), num(self.high.max(self.low + 0.01).min(1.0)))], false, false),
            "asinh" => add("Stretching", vec![format!("asinh -human {} {}", num(self.asinh), num(self.asinh_black))], false, false),
            "ghs" => add(
                "Stretching",
                vec![format!("ght -D={} -B={} -LP={} -SP={} -HP={} -human", num(self.d), num(self.b), num(self.lp.min(self.sp)), num(self.sp), num(self.hp.max(self.sp)))],
                false,
                false,
            ),
            _ => {}
        }
        if self.sat != 0.0 {
            add("Saturating", vec![format!("satu {} 1", num(self.sat / 100.0))], false, false);
        }
        v
    }

    /// Whether colour from the stars is on and knows where to look.
    pub fn found(&self) -> bool {
        self.stars && !self.target.is_empty()
    }
}

/// A number as Siril reads it (always with a point).
fn num(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// One size of the opened picture, and the results made from it so far.
pub struct Chain {
    /// The picture as opened: `<base>.fit` in Siril's folder.
    base: String,
    /// Keep every step's result (the small one), or only slow ones'.
    all: bool,
    /// Results on disk, the last used at the back.
    kept: Vec<String>,
    /// Steps that couldn't be done, and why (not tried again until something before them changes).
    pub failed: Vec<(String, &'static str, String)>,
    /// The auto stretch found for each result: its commands.
    tones: HashMap<String, Vec<String>>,
    /// Auto stretch as another size found it, so both look the same (noise
    /// is finer in a small picture, which would make its own a little different).
    pub tone: Option<Vec<String>>,
    /// How many times smaller than the photo this picture is: its pixels cover that much more sky.
    pub shrink: f64,
    /// The picture's width and height, once known.
    size: Option<(f64, f64)>,
}

impl Chain {
    pub fn new(base: &str, all: bool) -> Chain {
        Chain { base: base.into(), all, kept: Vec::new(), failed: Vec::new(), tones: HashMap::new(), tone: None, shrink: 1.0, size: None }
    }

    /// The auto stretch the last picture made with these steps got.
    pub fn found_tone(&self, steps: &Steps) -> Option<Vec<String>> {
        let mut key = self.base.clone();
        let mut found = None;
        for st in self.list(steps) {
            let k = self.key(&key, &st);
            if self.failed.iter().any(|f| f.0 == k) {
                continue;
            }
            if let Some(t) = self.tones.get(&k) {
                found = Some(t.clone());
            }
            key = k;
        }
        found
    }

    fn list(&self, steps: &Steps) -> Vec<Step> {
        let mut l = Steps { pixel: steps.pixel * self.shrink, ..steps.clone() }.list();
        if let (Some((w, h)), true) = (self.size, steps.trim > 0.0) {
            let t = (steps.trim / 100.0).min(0.4);
            let (x, y) = ((w * t).round(), (h * t).round());
            l.insert(0, Step { name: "Trimming the edges", cmds: vec![format!("crop {x} {y} {} {}", w - 2.0 * x, h - 2.0 * y)], slow: false, may_fail: false });
        }
        if let Some(t) = &self.tone {
            l.iter_mut().filter(|s| is_auto(s)).for_each(|s| s.cmds.clone_from(t));
        }
        l
    }

    /// Each step's result is named after everything that went into it.
    fn key(&self, before: &str, st: &Step) -> String {
        let mut h = DefaultHasher::new();
        (before, &st.cmds).hash(&mut h);
        format!("{}_{:016x}", self.base, h.finish())
    }

    /// Runs the steps; answers the file with the result, and the ones left out: (step, why).
    pub fn run(&mut self, s: &mut Siril, steps: &Steps, cancel: &Cancel, at: &mut dyn FnMut(&'static str, f32)) -> Result<(std::path::PathBuf, Vec<(&'static str, String)>), String> {
        if self.size.is_none() {
            let hd = crate::fits::Header::read(&s.dir.join(format!("{}.fit", self.base)))?;
            self.size = hd.num("NAXIS1").zip(hd.num("NAXIS2"));
        }
        loop {
            let mut key = self.base.clone();
            let mut left_out = Vec::new();
            let mut todo: Vec<(Step, String)> = Vec::new();
            for st in self.list(steps) {
                let k = self.key(&key, &st);
                if let Some(f) = self.failed.iter().find(|f| f.0 == k) {
                    left_out.push((f.1, f.2.clone()));
                    continue;
                }
                key = k.clone();
                todo.push((st, k));
            }
            let last = todo.len();
            let have = todo.iter().rposition(|(_, k)| self.kept.contains(k)).map_or(0, |i| i + 1);
            if have > 0 {
                let k = todo[have - 1].1.clone();
                self.kept.retain(|x| *x != k);
                self.kept.push(k);
            }
            if have == last {
                let f = todo.last().map_or(&self.base, |t| &t.1);
                return Ok((s.dir.join(format!("{f}.fit")), left_out));
            }
            // Room for what's coming.
            let most = if self.all { 14 } else { 2 };
            while self.kept.len() > most {
                let _ = std::fs::remove_file(s.dir.join(format!("{}.fit", self.kept.remove(0))));
            }
            let mut loaded = false;
            let mut again = false;
            for i in have..last {
                let (st, k) = &todo[i];
                let from = if i == 0 { &self.base } else { &todo[i - 1].1 };
                let keep = self.all || st.slow || i + 1 == last || todo[i + 1].0.may_fail;
                let mut c = Vec::new();
                if !loaded {
                    c.push(format!("load {from}"));
                }
                c.extend(st.cmds.iter().cloned());
                if keep {
                    c.push(format!("save {k}"));
                }
                at(st.name, 0.0);
                let mut said = s.run(&c, cancel, &mut |n| if let News::Part(p) = n { at(st.name, p) });
                // The star server in Strasbourg is down now and then: Siril knows others
                // (Harvard, South Africa, China, Japan), and keeps to the one that answered.
                for mirror in [1, 2, 4, 3] {
                    if st.cmds[0].starts_with("platesolve") && said.as_ref().is_err_and(|e| e.contains("catalogue file")) {
                        let mut again = vec![format!("set astrometry.vizier_mirror={mirror}"), format!("load {from}")];
                        again.extend(c.iter().filter(|x| !x.starts_with("load ")).cloned());
                        said = s.run(&again, cancel, &mut |n| if let News::Part(p) = n { at(st.name, p) });
                    }
                }
                match said {
                    Ok(said) => {
                        loaded = true;
                        if is_auto(st) {
                            let t: Vec<String> = said.iter().filter_map(|l| mtf(l)).collect();
                            if t.len() == 3 {
                                self.tones.insert(k.clone(), t);
                            }
                        }
                        if keep {
                            self.kept.push(k.clone());
                        }
                    }
                    Err(e) if st.may_fail && e != STOPPED => {
                        self.failed.push((k.clone(), st.name, e));
                        again = true;
                        break;
                    }
                    Err(e) => {
                        // A half-written result can't be trusted.
                        let _ = std::fs::remove_file(s.dir.join(format!("{k}.fit")));
                        return Err(e);
                    }
                }
            }
            if !again {
                return Ok((s.dir.join(format!("{}.fit", todo[last - 1].1)), left_out));
            }
        }
    }
}

fn is_auto(s: &Step) -> bool {
    s.cmds.first().is_some_and(|c| c.starts_with("autostretch"))
}

/// What autostretch said it did to a color, as the command that does it again.
fn mtf(said: &str) -> Option<String> {
    let (c, v) = said.strip_prefix("Applying MTF to channel ")?.split_once(" with values ")?;
    Some(format!("mtf {} {}", v.replace(',', ""), ["R", "G", "B"].get(c.parse::<usize>().ok()?)?))
}

/// A place in the sky from the lists Siril comes with (Messier, NGC, IC, Sharpless).
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// "M42"
    pub id: String,
    /// "Orion nebula", or its other names.
    pub name: String,
    pub ra: f64,
    pub dec: f64,
}

/// Reads them from Siril's folder.
pub fn targets(catalogue: &std::path::Path) -> Vec<Target> {
    let mut out = Vec::new();
    for f in ["messier.csv", "ngc.csv", "ic.csv", "sh2.csv"] {
        let Ok(t) = std::fs::read_to_string(catalogue.join(f)) else { continue };
        let mut lines = t.lines();
        let head: Vec<&str> = lines.next().unwrap_or("").split(',').collect();
        let col = |n: &str| head.iter().position(|h| *h == n);
        let (Some(n), Some(r), Some(d)) = (col("name"), col("ra"), col("dec")) else { continue };
        let a = col("alias");
        for l in lines {
            let v: Vec<&str> = l.split(',').collect();
            let (Some(id), Some(Ok(ra)), Some(Ok(dec))) = (v.get(n), v.get(r).map(|s| s.parse()), v.get(d).map(|s| s.parse())) else { continue };
            out.push(Target { id: id.to_string(), name: a.and_then(|a| v.get(a)).unwrap_or(&"").replace('/', ", "), ra, dec });
        }
    }
    out
}

/// The targets a search finds, exact names first: "m42", "ngc 7000", "orion".
pub fn search<'a>(all: &'a [Target], q: &str, most: usize) -> Vec<&'a Target> {
    let flat = |s: &str| s.to_lowercase().replace([' ', '-'], "");
    let q = flat(q);
    if q.is_empty() {
        return Vec::new();
    }
    let mut v: Vec<(u8, usize, &Target)> = all
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let (id, name) = (flat(&t.id), flat(&t.name));
            let rank = if id == q || name.split(',').any(|n| n == q) {
                0
            } else if name.split(',').any(|n| n.starts_with(&q)) {
                1
            } else if id.starts_with(&q) {
                2
            } else if name.contains(&q) {
                3
            } else {
                return None;
            };
            Some((rank, i, t))
        })
        .collect();
    v.sort_by_key(|x| (x.0, x.1));
    v.into_iter().take(most).map(|x| x.2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_siril_commands() {
        assert_eq!((num(-2.8), num(30.0), num(0.0), num(-0.0), num(1e-9)), ("-2.8".into(), "30".into(), "0".into(), "0".into(), "0".into()));
        let c = |s: &Steps| s.list().iter().flat_map(|s| s.cmds.clone()).collect::<Vec<_>>().join("; ");
        assert_eq!(c(&Steps::default()), "autostretch -2.8 0.2");
        assert_eq!(c(&Steps::default().auto()), "subsky 1 -samples=20 -tolerance=1; subsky -rbf -samples=20 -tolerance=1 -smooth=0.5; denoise -mod=0.5; rmgreen; autostretch -2.8 0.2; satu 0.3 1");
        // Without a target there's nowhere to look, so nothing changes.
        let s = Steps { stars: true, ..Steps::default() };
        assert_eq!(c(&s), "autostretch -2.8 0.2");
        let s = Steps { target: "M42".into(), ra: 83.81817, dec: -5.390222, focal: 200.0, ..s };
        assert_eq!(c(&s), "platesolve 83.81817,-5.390222 -noflip -focal=200; pcc -catalog=gaia; autostretch -linked -2.8 0.2");
        let s = Steps { stretch: "levels".into(), low: 0.01, lift: 33.0, banding: 25.0, banding_vert: true, ..Steps::default() };
        assert_eq!(c(&s), "fixbanding 1 1 -vertical; mtf 0.01 0.05 1");
        let s = Steps { stretch: "ghs".into(), lp: 0.5, ..Steps::default() };
        assert_eq!(c(&s), "ght -D=3 -B=3 -LP=0.01 -SP=0.01 -HP=0.9 -human");
    }

    #[test]
    fn repeats_a_stretch() {
        assert_eq!(mtf("Applying MTF to channel 1 with values 0.013977, 0.003437, 1.000000").as_deref(), Some("mtf 0.013977 0.003437 1.000000 G"));
        assert_eq!(mtf("Computing unlinked auto-stretch"), None);
    }

    #[test]
    fn finds_targets() {
        let t = |id: &str, name: &str| Target { id: id.into(), name: name.into(), ra: 0.0, dec: 0.0 };
        let all = [t("M42", "Orion nebula, NGC1976"), t("NGC7000", "North America nebula"), t("NGC700", ""), t("M4", "")];
        let ids = |q| search(&all, q, 9).iter().map(|t| t.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids("m4"), ["M4", "M42"]);
        assert_eq!(ids("ngc 7000"), ["NGC7000"]);
        assert_eq!(ids("orion"), ["M42"]);
        assert_eq!(ids("ngc1976"), ["M42"]);
        assert_eq!(ids("america"), ["NGC7000"]);
    }

    /// Finds a picture made from a real star list in the sky and gives the stars their
    /// colors back. Run by tools/check-star-colors.sh, which gives FR4_STARS and the lists.
    #[test]
    #[ignore]
    fn colors_from_the_stars() {
        let Ok(csv) = std::env::var("FR4_STARS") else { return };
        let mut s = crate::siril::for_tests().expect("FR4_SIRIL");
        let go = Cancel::default();
        let (w, h, focal, pixel) = (3600usize, 2400usize, 400.0f64, 5.94f64);
        let (ra0, dec0) = (83.81817f64.to_radians(), (-5.390222f64).to_radians());
        // A strong cast, as a camera and a city sky give.
        let cast = [0.55f64, 1.0, 0.7];
        let mut px = vec![0f32; w * h * 3];
        for (i, v) in px.iter_mut().enumerate() {
            let r = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            *v = 0.01 + ((r ^ (r >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 40) as f32 / (1u64 << 24) as f32 * 0.002;
        }
        let mut suns = Vec::new();
        for l in std::fs::read_to_string(csv).unwrap().lines().skip(1) {
            let v: Vec<f64> = l.split(',').filter_map(|x| x.parse().ok()).collect();
            let [ra, dec, g, bp, rp] = v[..] else { continue };
            let (ra, dec) = (ra.to_radians(), dec.to_radians());
            let c = dec0.sin() * dec.sin() + dec0.cos() * dec.cos() * (ra - ra0).cos();
            let xi = dec.cos() * (ra - ra0).sin() / c;
            let eta = (dec0.cos() * dec.sin() - dec0.sin() * dec.cos() * (ra - ra0).cos()) / c;
            let k = focal * 1000.0 / pixel;
            // North up, east left.
            let (x, y) = (w as f64 / 2.0 - xi * k, h as f64 / 2.0 - eta * k);
            if !(8.0..w as f64 - 8.0).contains(&x) || !(8.0..h as f64 - 8.0).contains(&y) {
                continue;
            }
            for (ch, m) in [rp, g, bp].into_iter().enumerate() {
                let peak = 0.5 * 10f64.powf(-0.4 * (m - 9.0)) * cast[ch];
                for py in y as usize - 7..y as usize + 8 {
                    for qx in x as usize - 7..x as usize + 8 {
                        let d = (qx as f64 - x).powi(2) + (py as f64 - y).powi(2);
                        px[(py * w + qx) * 3 + ch] += (peak * (-d / 4.5).exp()) as f32;
                    }
                }
            }
            if g > 9.5 && g < 11.5 && (0.72..0.92).contains(&(bp - rp)) {
                suns.push((x, y));
            }
        }
        crate::fits::write_rgb(&s.dir.join("f.fit"), w, h, |y, l| l.iter_mut().zip(&px[y * w * 3..]).for_each(|(a, b)| *a = b.min(1.0))).unwrap();
        s.run(&["load f".into(), "resample -maxdim=1800 -interp=area".into(), "save p".into()], &go, &mut |_| {}).unwrap();
        assert!(suns.len() > 2, "{} stars like the Sun", suns.len());
        let st = Steps { stars: true, target: "M42".into(), ra: 83.81817, dec: -5.390222, focal, pixel, stretch: "none".into(), ..Default::default() };
        for (base, shrink) in [("p", 2.0f64), ("f", 1.0)] {
            let mut c = Chain::new(base, true);
            c.shrink = shrink;
            let t = std::time::Instant::now();
            let (f, out) = c.run(&mut s, &st, &go, &mut |_, _| {}).unwrap();
            assert!(out.is_empty(), "{base}: {out:?}");
            let of = |f: &std::path::Path| {
                let (w, h, px) = crate::fits::read_rgb(f).unwrap();
                let at = |x: usize, y: usize, c: usize| half::f16::from_bits(px[(y * w + x) * 3 + c]).to_f32() as f64;
                let mut sky = [0.0; 3];
                for c in 0..3 {
                    let mut v: Vec<f32> = (0..w * h).step_by(97).map(|i| at(i % w, i / w, c) as f32).collect();
                    sky[c] = crate::maths::median(&mut v) as f64;
                }
                let mut r: [Vec<f32>; 2] = Default::default();
                for (x, y) in &suns {
                    let (x, y) = ((x / shrink) as usize, (y / shrink) as usize);
                    let sum: Vec<f64> = (0..3).map(|c| (y - 3..=y + 3).flat_map(|j| (x - 3..=x + 3).map(move |i| (i, j))).filter(|p| p.0 < w && p.1 < h).map(|(i, j)| at(i, j, c) - sky[c]).sum()).collect();
                    r[0].push((sum[0] / sum[1]) as f32);
                    r[1].push((sum[2] / sum[1]) as f32);
                }
                r.map(|mut v| crate::maths::median(&mut v))
            };
            let (a, b) = (of(&s.dir.join(format!("{base}.fit"))), of(&f));
            eprintln!("{base}: red and blue against green {a:?} -> {b:?}, {} stars like the Sun, {:?}", suns.len(), t.elapsed());
            assert!(b.iter().all(|v| (v - 1.0).abs() < 0.2), "stars like the Sun should be white");
        }
    }

    #[test]
    #[ignore]
    fn runs_with_siril() {
        let mut s = crate::siril::for_tests().expect("FR4_SIRIL");
        let mut r = crate::stars::fake::Rng(2);
        let noise: Vec<f32> = (0..600 * 400 * 3).map(|_| 0.004 * r.normal()).collect();
        crate::fits::tests::write(&s.dir.join("p.fit"), 600, 400, -32, &[("ROWORDER", "'BOTTOM-UP'")], |c, x, y| 0.05 + 0.03 * x as f32 / 600.0 + noise[(y * 600 + x) * 3 + c]);
        let mut c = Chain::new("p", true);
        let go = Cancel::default();
        let mut ran = Vec::new();
        let st = Steps { bg: true, ..Steps::default() };
        let (f, out) = c.run(&mut s, &st, &go, &mut |n, _| ran.push(n)).unwrap();
        assert!(out.is_empty());
        let (w, h, px) = crate::fits::read_rgb(&f).unwrap();
        let col = |x0: usize| {
            let mut v: Vec<f32> = (0..h).flat_map(|y| (x0..x0 + 60).map(move |x| (y * w + x) * 3)).map(|i| half::f16::from_bits(px[i]).to_f32()).collect();
            crate::maths::median(&mut v)
        };
        assert!((col(0) - 0.2).abs() < 0.05 && (col(0) - col(540)).abs() < 0.04, "even sky: {} {}", col(0), col(540));
        // Another stretch redoes only that.
        ran.clear();
        c.run(&mut s, &Steps { sky: 0.1, ..st.clone() }, &go, &mut |n, _| ran.push(n)).unwrap();
        ran.dedup();
        assert_eq!(ran, ["Stretching"]);
        // Every other tool of Siril's is one it knows; trimmed evenly.
        let more = Steps { trim: 10.0, banding: 25.0, stretch: "levels".into(), sat: 20.0, ..st.clone() };
        for (k, m) in [("levels", &more), ("asinh", &Steps { banding_vert: true, ..more.clone() }), ("ghs", &more)] {
            let (f, out) = c.run(&mut s, &Steps { stretch: k.into(), ..m.clone() }, &go, &mut |_, _| {}).unwrap();
            assert!(out.is_empty(), "{k}: {out:?}");
            assert_eq!(crate::fits::read_rgb(&f).unwrap().0, 480);
        }
        // The same stretch again, as commands.
        let t = c.found_tone(&st).unwrap();
        assert!(t.len() == 3 && t[2].starts_with("mtf ") && t[2].ends_with(" B"), "{t:?}");
        let (a, _) = c.run(&mut s, &st, &go, &mut |_, _| {}).unwrap();
        let mut d = Chain::new("p", false);
        d.tone = Some(t);
        let (b, _) = d.run(&mut s, &st, &go, &mut |_, _| {}).unwrap();
        assert_ne!(a, b);
        let (a, b) = (crate::fits::read_rgb(&a).unwrap().2, crate::fits::read_rgb(&b).unwrap().2);
        assert!(a.iter().zip(&b).all(|(a, b)| (half::f16::from_bits(*a).to_f32() - half::f16::from_bits(*b).to_f32()).abs() < 0.004));
        // No stars to sharpen by: left out, with the reason, and the rest is there.
        let (f, out) = c.run(&mut s, &Steps { sharpen: 5, ..st }, &go, &mut |_, _| {}).unwrap();
        eprintln!("{out:?}");
        assert!(f.exists());
    }
}
