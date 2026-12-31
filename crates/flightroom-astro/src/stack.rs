//! Stacking with Siril: the commands of its own preprocessing script
//! (OSC_Preprocessing), for whichever of the darks, flats and bias frames there
//! are, run a part at a time so files no longer needed go before more are made.

use crate::siril::{disk, News, Siril};
use crate::{Cancel, STOPPED};
use flightroom_core::photolib;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct Job {
    pub lights: Vec<PathBuf>,
    pub darks: Vec<PathBuf>,
    pub flats: Vec<PathBuf>,
    pub biases: Vec<PathBuf>,
    /// Star trails: the brightest of every pixel, nothing lined up.
    pub trails: bool,
    /// Percent of the lights to keep, the sharpest ones.
    pub keep: u32,
    /// Rejection: how far off (sigmas) a pixel must be to be left out of the average.
    pub sigma: f64,
    /// 16-bit working files: half the disk space.
    pub small: bool,
}

impl Job {
    /// About how much room the working files take (bytes), for photos of `px` pixels.
    pub fn space(&self, px: u64) -> u64 {
        let n = self.lights.len() as u64;
        let deep = if self.small { 6 } else { 12 };
        let others = (self.darks.len() + self.flats.len() * 2 + self.biases.len()) as u64;
        px * (n * if self.trails { deep } else { 2 * deep } + others * 2)
    }

    /// The steps, for counting how far along it is.
    fn parts(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        for (have, name) in [(!self.biases.is_empty(), "Bias frames"), (!self.flats.is_empty(), "Flats"), (!self.darks.is_empty(), "Darks")] {
            if have {
                v.push(name);
            }
        }
        v.push("Reading the photos");
        if !self.darks.is_empty() || !self.flats.is_empty() || !self.biases.is_empty() {
            v.push("Calibrating");
        }
        if !self.trails {
            v.extend(["Finding stars", "Lining up"]);
        }
        v.push("Stacking");
        v
    }
}

/// How it went, for the message at the end.
pub struct Made {
    /// The stack: a 32-bit FITS in Siril's folder.
    pub file: PathBuf,
    /// Lights in it, of how many.
    pub used: usize,
    pub of: usize,
}

pub(crate) enum Kind {
    Raw,
    /// A FITS frame straight from an astronomy camera.
    Bayer,
    Colour,
}

pub(crate) fn kind(p: &Path) -> Kind {
    let ext = photolib::ext_of(&p.to_string_lossy());
    if crate::fits::is_fits(&ext) {
        return if crate::fits::Header::read(p).is_ok_and(|h| h.bayer()) { Kind::Bayer } else { Kind::Colour };
    }
    if photolib::RAW_EXTS.contains(&ext.as_str()) {
        Kind::Raw
    } else {
        Kind::Colour
    }
}

/// Puts photos in a folder of Siril's under plain names, without copying where the disk allows it.
pub(crate) fn gather(from: &[PathBuf], to: &Path, cancel: &Cancel) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(disk)?;
    for (i, p) in from.iter().enumerate() {
        if cancel.on() {
            return Err(STOPPED.into());
        }
        let ext = photolib::ext_of(&p.to_string_lossy());
        let dst = to.join(format!("f{i:05}{ext}"));
        // A link in place of an online-only OneDrive photo wouldn't bring it down; a copy does.
        if !flightroom_core::catalog::cloud_only(p) && std::fs::hard_link(p, &dst).is_ok() {
            continue;
        }
        std::fs::copy(p, &dst).map_err(|e| format!("Couldn't read {}: {}", p.file_name().unwrap_or_default().to_string_lossy(), disk(e)))?;
    }
    Ok(())
}

/// Removes a sequence's files (not its results) once the next one is made.
fn clear(dir: &Path, seq: &str) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.strip_prefix(seq).is_some_and(|r| r.starts_with('_') && r[1..].starts_with(|c: char| c.is_ascii_digit() || c == '.')) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// How a camera held on its side must be turned (clockwise degrees).
pub fn turn_of(p: &Path) -> u32 {
    let ext = photolib::ext_of(&p.to_string_lossy());
    if crate::fits::is_fits(&ext) || flightroom_core::formats::is_heif(&ext) || ext == ".avif" {
        return 0;
    }
    match photolib::FileSource::open(p).map(|s| photolib::read_photo_info(&s, &ext).orientation) {
        Ok(3 | 4) => 180,
        Ok(5 | 6) => 90,
        Ok(7 | 8) => 270,
        _ => 0,
    }
}

/// Siril's commands that turn the loaded picture upright.
pub fn turn_cmd(deg: u32) -> Option<String> {
    match deg {
        90 => Some("rotate 90 -nocrop".into()),
        180 => Some("rotatePi".into()),
        270 => Some("rotate 270 -nocrop".into()),
        _ => None,
    }
}

fn words(c: &[&str]) -> Vec<String> {
    c.iter().map(|s| s.to_string()).collect()
}

/// Stacks. `at`: which step, and how far through everything (0..1).
pub fn run(s: &mut Siril, job: &Job, cancel: &Cancel, at: &mut dyn FnMut(&str, f32)) -> Result<Made, String> {
    let n = job.lights.len();
    if n < 2 {
        return Err("Stacking needs at least two photos of the sky".into());
    }
    let (dir, proc) = (s.dir.clone(), s.dir.join("process"));
    std::fs::create_dir_all(s.dir.join("masters")).map_err(disk)?;
    let parts = job.parts();
    let mut done = 0usize;
    let mut step = |s: &mut Siril, cmds: Vec<String>| -> Result<Vec<String>, String> {
        let name = parts[done.min(parts.len() - 1)];
        let (base, one) = (done as f32 / parts.len() as f32, 1.0 / parts.len() as f32);
        at(name, base);
        // Each command counts from nothing again: only ever forward.
        let mut far = 0f32;
        let r = s.run(&cmds, cancel, &mut |n| {
            if let News::Part(p) = n {
                far = far.max(p);
                at(name, base + one * far)
            }
        });
        done += 1;
        r
    };
    let kinds: Vec<Kind> = job.lights.iter().map(|p| kind(p)).collect();
    let cfa = kinds.iter().all(|k| matches!(k, Kind::Raw | Kind::Bayer));
    if !cfa && kinds.iter().any(|k| matches!(k, Kind::Raw | Kind::Bayer)) {
        return Err("Pick RAW files or finished pictures for the photos of the sky, not both".into());
    }
    // Without bias frames, the black level the camera states does their job (Siril's "synthetic bias").
    let level = if job.biases.is_empty() && !job.flats.is_empty() && matches!(kinds[0], Kind::Raw) { black_level(&job.lights[0]) } else { None };
    let bias = if !job.biases.is_empty() { Some("-bias=../masters/bias".to_string()) } else { level.map(|l| format!("-bias=\"={l}\"")) };
    let master = |name: &str, count: usize, seq: &str, norm: &str| {
        if count == 1 {
            words(&[&format!("load {seq}_00001"), &format!("save ../masters/{name}")])
        } else {
            words(&[&format!("stack {seq} rej 3 3 {norm} -out=../masters/{name}")])
        }
    };
    let convert = |sub: &str, seq: &str, more: &str| words(&[&format!("cd {sub}"), &format!("convert {seq} -out=../process{more}"), "cd ../process"]);
    std::fs::create_dir_all(&proc).map_err(disk)?;

    if !job.biases.is_empty() {
        gather(&job.biases, &dir.join("biases"), cancel)?;
        let mut c = convert("biases", "bias", "");
        c.extend(master("bias", job.biases.len(), "bias", "-nonorm"));
        c.push("cd ..".into());
        step(s, c)?;
        clear(&proc, "bias");
    }
    if !job.flats.is_empty() {
        gather(&job.flats, &dir.join("flats"), cancel)?;
        let mut c = convert("flats", "flat", "");
        let seq = if let Some(b) = &bias {
            if job.flats.len() == 1 {
                c.push(format!("calibrate_single flat_00001 {b}"));
            } else {
                c.push(format!("calibrate flat {b}"));
            }
            "pp_flat"
        } else {
            "flat"
        };
        c.extend(master("flat", job.flats.len(), seq, "-norm=mul"));
        c.push("cd ..".into());
        step(s, c)?;
        clear(&proc, "flat");
        clear(&proc, "pp_flat");
    }
    if !job.darks.is_empty() {
        gather(&job.darks, &dir.join("darks"), cancel)?;
        let mut c = convert("darks", "dark", "");
        c.extend(master("dark", job.darks.len(), "dark", "-nonorm"));
        c.push("cd ..".into());
        step(s, c)?;
        clear(&proc, "dark");
    }

    gather(&job.lights, &dir.join("lights"), cancel)?;
    let calibrated = !job.darks.is_empty() || !job.flats.is_empty() || !job.biases.is_empty();
    if job.small {
        s.run(&words(&["set16bits"]), cancel, &mut |_| {})?;
    }
    let mut c = convert("lights", "light", if cfa && !calibrated { " -debayer" } else { "" });
    c.push("cd ..".into());
    step(s, c)?;
    let mut seq = "light".to_string();
    if calibrated {
        let mut cal = "calibrate light".to_string();
        if !job.darks.is_empty() {
            cal += " -dark=../masters/dark -cc=dark";
        } else if let Some(b) = &bias {
            cal += &format!(" {b}");
        }
        if !job.flats.is_empty() {
            cal += " -flat=../masters/flat";
        }
        if cfa {
            cal += " -cfa -debayer";
            if !job.flats.is_empty() {
                cal += " -equalize_cfa";
            }
        }
        step(s, words(&["cd process", &cal, "cd .."]))?;
        clear(&proc, "light");
        seq = "pp_light".into();
    }
    let mut used = n;
    let stack = if job.trails {
        format!("stack {seq} max -32b -out=result")
    } else {
        let said = step(s, words(&["cd process", &format!("register {seq} -2pass"), "cd .."])).map_err(stars)?;
        used = registered(&said).unwrap_or(n);
        if used < 2 {
            return Err(NO_STARS.into());
        }
        let keep = if job.keep < 100 && used > 3 {
            // A sequence keeps two at least.
            let k = job.keep.clamp((200 / used as u32) + 1, 100);
            used = (used * k as usize).div_ceil(100);
            format!(" -filter-wfwhm={k}%")
        } else {
            String::new()
        };
        let said = step(s, words(&["cd process", &format!("seqapplyreg {seq} -framing=min{keep}"), "cd .."])).map_err(stars)?;
        used = said.iter().rev().find_map(|l| l.split(", ").nth(1)?.strip_suffix(" exported.")?.parse().ok()).unwrap_or(used);
        clear(&proc, &seq);
        seq = format!("r_{seq}");
        format!("stack {seq} rej {0} {0} -norm=addscale -output_norm -rgb_equal -32b -out=result", job.sigma)
    };
    let mut c = words(&["cd process", &stack, "load result", "mirrorx -bottomup"]);
    c.extend(turn_cmd(turn_of(&job.lights[0])));
    c.extend(words(&["save ../stacked", "cd .."]));
    if job.small {
        c.push("set32bits".into());
    }
    step(s, c)?;
    let _ = std::fs::remove_dir_all(&proc);
    for d in ["lights", "darks", "flats", "biases", "masters"] {
        let _ = std::fs::remove_dir_all(dir.join(d));
    }
    let file = dir.join("stacked.fit");
    if !file.exists() {
        return Err("Siril finished without a stack".into());
    }
    Ok(Made { file, used, of: n })
}

const NO_STARS: &str = "Siril couldn't line the photos up: it didn't find the same stars in them. Check that they're sharp and show the same part of the sky, or stack them as star trails.";

fn stars(e: String) -> String {
    let l = e.to_lowercase();
    if e != STOPPED && (l.contains("star") || l.contains("regist") || l.contains("overlap") || l.contains("match")) {
        NO_STARS.into()
    } else {
        e
    }
}

/// "Total: 1 failed, 11 registered."
fn registered(said: &[String]) -> Option<usize> {
    said.iter().rev().find_map(|l| l.strip_prefix("Total: ")?.split(", ").nth(1)?.split(' ').next()?.parse().ok())
}

fn black_level(p: &Path) -> Option<u32> {
    let r = flightroom_core::raw::Raw::decode_raw(p, String::new()).ok()?;
    let b = r.black.iter().flatten().sum::<f32>() / 4.0;
    (b > 0.0).then_some(b.round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_clears() {
        let said: Vec<String> = ["Pair matches", "Total: 1 failed, 11 registered.", "Execution time: 2 s"].iter().map(|s| s.to_string()).collect();
        assert_eq!(registered(&said), Some(11));
        assert_eq!(stars("Siril: Not enough stars".into()), NO_STARS);
        assert_eq!(stars("Siril: Not enough disk space".into()), "Siril: Not enough disk space");
        let d = std::env::temp_dir().join(format!("fr-clear-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["light_00001.fit", "light_.seq", "pp_light_00001.fit", "lightning.fit"] {
            std::fs::write(d.join(f), b"").unwrap();
        }
        clear(&d, "light");
        let mut left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["lightning.fit", "pp_light_00001.fit"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// FR4_SIRIL, FR4_SKY=<folder with lights, darks, flats, biases>.
    #[test]
    #[ignore]
    fn stacks_with_siril() {
        let Ok(sky) = std::env::var("FR4_SKY").map(PathBuf::from) else { return };
        let list = |d: &str| {
            let mut v: Vec<PathBuf> = std::fs::read_dir(sky.join(d)).unwrap().map(|e| e.unwrap().path()).collect();
            v.sort();
            v
        };
        let full = Job { lights: list("lights"), darks: list("darks"), flats: list("flats"), biases: list("biases"), keep: 100, sigma: 3.0, ..Job::default() };
        let n = full.lights.len();
        let jobs = [
            ("all", full.clone()),
            ("bare", Job { darks: vec![], flats: vec![], biases: vec![], keep: 80, small: true, ..full.clone() }),
            ("one-of-each", Job { darks: full.darks[..1].to_vec(), flats: full.flats[..1].to_vec(), biases: vec![], ..full.clone() }),
            ("trails", Job { trails: true, flats: vec![], biases: vec![], ..full }),
        ];
        std::thread::scope(|t| {
            for (name, j) in &jobs {
                t.spawn(move || {
                    let mut s = crate::siril::for_tests().unwrap();
                    let mut last = 0.0;
                    let m = run(&mut s, j, &Cancel::default(), &mut |_, p| {
                        assert!(p >= last - 0.2 && p <= 1.0001, "{name}: {p} after {last}");
                        last = p;
                    })
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
                    eprintln!("{name}: {} of {}", m.used, m.of);
                    assert_eq!(m.of, n);
                    assert!(if j.keep < 100 { m.used < n && m.used >= n / 2 } else { m.used == n });
                    let (w, h, _) = crate::fits::read_rgb(&m.file).unwrap();
                    assert!(w > 1000 && h > 800);
                    if let Ok(o) = std::env::var("FR4_OUT") {
                        std::fs::copy(&m.file, Path::new(&o).join(format!("{name}.fit"))).unwrap();
                    }
                });
            }
        });
    }
}
