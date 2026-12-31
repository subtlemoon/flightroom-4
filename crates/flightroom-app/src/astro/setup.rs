//! Gets Siril, once: its official build from its own site, checked against the
//! checksum of the version Flightroom was tested with, unpacked in Flightroom's
//! data folder and never changed. A Siril you installed yourself isn't touched.
//!
//! For another version: change the table, then run .github/workflows/siril-check.yml.

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const VERSION: &str = "1.4.6";
pub const SITE: &str = "https://siril.org";
/// How Siril's makers ask to be cited.
pub const CITE: &str = "C. Richard et al., Journal of Open Source Software, 2024, 9(102), 7242";
pub const CITE_LINK: &str = "https://doi.org/10.21105/joss.07242";

struct Build {
    file: &'static str,
    size: u64,
    sha256: &'static str,
    /// siril-cli, inside our folder.
    cli: &'static str,
    /// The star and nebula lists it comes with.
    share: &'static str,
}

#[cfg(not(target_os = "macos"))]
const BUILD: Build = Build {
    file: "siril-1.4.6-ucrt64_win.zip",
    size: 170_549_034,
    sha256: "1f6b7760234fb0ba747418dc5429ada8b88ff38b4f75a9dafdbee79dc8844119",
    cli: "siril/bin/siril-cli.exe",
    share: "siril/share/siril",
};
#[cfg(target_os = "macos")]
const BUILD: Build = Build {
    file: "siril-1.4.6-arm64.dmg",
    size: 79_513_962,
    sha256: "8eae0e9bfceddfe8178e299e780d7387c03f419a705b7163df0ea47cd3eb2e65",
    cli: "Siril.app/Contents/MacOS/siril-cli",
    share: "Siril.app/Contents/Resources/share/siril",
};

/// The download, in MB.
pub fn megabytes() -> u64 {
    BUILD.size.div_ceil(1_000_000)
}

fn root() -> PathBuf {
    crate::config::data_dir().join("siril")
}

/// Where Siril's working files go (removed after each photo).
pub fn work() -> PathBuf {
    root().join("work")
}

/// siril-cli, once it's here. FR4_SIRIL overrides (tests).
pub fn installed() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("FR4_SIRIL") {
        return (!p.is_empty()).then(|| p.into());
    }
    Some(root().join(VERSION).join(BUILD.cli)).filter(|p| p.is_file())
}

/// Siril's lists of nebulae, galaxies and clusters.
pub fn catalogue() -> Option<PathBuf> {
    match std::env::var_os("FR4_SIRIL") {
        Some(p) => Some(Path::new(&p).parent()?.parent()?.join("share/siril/catalogue")),
        None => Some(root().join(VERSION).join(BUILD.share).join("catalogue")),
    }
}

/// Downloads and unpacks it. `at`: how far (0..1), and whether it's unpacking.
pub fn install(stop: &dyn Fn() -> bool, at: &mut dyn FnMut(f32, bool)) -> Result<(), String> {
    let e = |e: std::io::Error| flightroom_astro::siril::disk(e);
    let root = root();
    std::fs::create_dir_all(&root).map_err(e)?;
    let part = root.join("download.part");
    let fetched = fetch(&part, stop, at);
    if let Err(x) = fetched {
        let _ = std::fs::remove_file(&part);
        return Err(x);
    }
    at(1.0, true);
    // Unpacked beside its place, then moved there: half a Siril is never used.
    let new = root.join("new");
    if new.exists() {
        std::fs::remove_dir_all(&new).map_err(e)?;
    }
    std::fs::create_dir_all(&new).map_err(e)?;
    let r = unpack(&part, &new);
    let _ = std::fs::remove_file(&part);
    r?;
    if !new.join(BUILD.cli).is_file() {
        return Err("Siril's download didn't unpack as expected".into());
    }
    let to = root.join(VERSION);
    if to.exists() {
        std::fs::remove_dir_all(&to).map_err(e)?;
    }
    std::fs::rename(&new, &to).map_err(e)
}

fn fetch(to: &Path, stop: &dyn Fn() -> bool, at: &mut dyn FnMut(f32, bool)) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(30))).timeout_global(Some(Duration::from_secs(3600))).build().into();
    let mut res = agent.get(&format!("https://free-astro.org/download/{}", BUILD.file)).call().map_err(|e| format!("Siril's site can't be reached: {e}"))?;
    let mut r = res.body_mut().with_config().limit(1 << 30).reader();
    let mut out = std::fs::File::create(to).map_err(flightroom_astro::siril::disk)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut got = 0u64;
    loop {
        if stop() {
            return Err(flightroom_astro::STOPPED.into());
        }
        let n = r.read(&mut buf).map_err(|e| format!("The download stopped: {e}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(flightroom_astro::siril::disk)?;
        got += n as u64;
        at((got as f32 / BUILD.size as f32).min(1.0), false);
    }
    if hex::encode(hash.finalize()) != BUILD.sha256 {
        return Err("Siril's download was damaged; try again".into());
    }
    Ok(())
}

fn run(c: &mut std::process::Command) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    let o = c.stdin(std::process::Stdio::null()).output().map_err(|e| format!("Siril couldn't be unpacked: {e}"))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!("Siril couldn't be unpacked: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("").trim()))
    }
}

#[cfg(not(target_os = "macos"))]
fn unpack(file: &Path, to: &Path) -> Result<(), String> {
    // Windows' own tar reads zip files.
    let tar = std::env::var_os("SystemRoot").map_or("tar".into(), |r| Path::new(&r).join("System32").join("tar.exe"));
    run(std::process::Command::new(tar).arg("-xf").arg(file).arg("-C").arg(to))
}

#[cfg(target_os = "macos")]
fn unpack(file: &Path, to: &Path) -> Result<(), String> {
    let disk = to.join("disk");
    std::fs::create_dir_all(&disk).map_err(|e| e.to_string())?;
    run(std::process::Command::new("/usr/bin/hdiutil").args(["attach", "-nobrowse", "-readonly", "-noverify", "-mountpoint"]).arg(&disk).arg(file))?;
    let app = std::fs::read_dir(&disk).ok().and_then(|d| d.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "app")));
    let r = match app {
        Some(a) => run(std::process::Command::new("/usr/bin/ditto").arg(a).arg(to.join("Siril.app"))),
        None => Err("Siril's download has no app in it".into()),
    };
    let _ = run(std::process::Command::new("/usr/bin/hdiutil").args(["detach", "-force"]).arg(&disk));
    let _ = std::fs::remove_dir(&disk);
    r
}

#[cfg(test)]
mod tests {
    /// The real download, then one edit with it (needs the internet; run by CI): FR4_HOME=<empty dir>
    #[test]
    #[ignore]
    fn siril_downloads_and_works() {
        let mut last = 0.0;
        super::install(&|| false, &mut |p, _| last = p).unwrap();
        assert_eq!(last, 1.0);
        works();
    }

    /// The same with the Siril at hand: FR4_HOME=<empty dir> FR4_SIRIL=<siril-cli>
    #[test]
    #[ignore]
    fn siril_works() {
        works();
    }

    fn works() {
        let bin = super::installed().unwrap();
        let t = flightroom_astro::steps::targets(&super::catalogue().unwrap());
        assert!(t.len() > 5000, "{} targets", t.len());
        std::fs::create_dir_all(super::work()).unwrap();
        let mut s = flightroom_astro::siril::Siril::new(bin, &super::work()).unwrap();
        flightroom_astro::fits::write_rgb(&s.dir.join("a.fit"), 600, 400, |y, l| l.iter_mut().enumerate().for_each(|(i, v)| *v = 0.05 + (((y * 1800 + i) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 44) as f32 * 2e-9 * (1.0 + i as f32 / 1800.0))).unwrap();
        let c = ["load a", "subsky 1", "denoise", "autostretch", "save b"].map(String::from);
        s.run(&c, &Default::default(), &mut |_| {}).unwrap();
        assert_eq!(flightroom_astro::fits::read_rgb(&s.dir.join("b.fit")).unwrap().0, 600);
    }
}
