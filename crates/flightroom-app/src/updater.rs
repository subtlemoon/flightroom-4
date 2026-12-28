//! 4.0's own update channel (3.x updater.rs, minus Tauri). 4.0 never reads 3.x's
//! releases and 3.x never installs 4.0: 4.0 looks only at the "flightroom-4"
//! prerelease of the public Flightroom repo, which holds latest.json (version,
//! installer file, SHA-256) and the installer. A newer build downloads in the
//! background, is checked against its SHA-256, and installs silently when the
//! app closes, or at once with "Restart now".
//!
//! The Mac app has its own prerelease ("mac", in the flightroom-4 repo) with a
//! zipped app instead of an installer, so neither system's updates ever touch
//! the other's. A small script swaps the app once it has closed.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const CHANNEL: &str = if cfg!(target_os = "macos") {
    "https://github.com/subtlemoon/flightroom-4/releases/download/mac"
} else {
    "https://github.com/subtlemoon/Flightroom/releases/download/flightroom-4"
};
pub const INSTALLER_PREFIX: &str = "Flightroom-4";
const INSTALLER_EXT: &str = if cfg!(target_os = "macos") { ".zip" } else { ".exe" };

#[derive(Clone, Default)]
pub struct Status {
    /// idle | checking | current | downloading | ready | error | none
    pub state: String,
    pub message: String,
}

#[derive(Deserialize)]
struct Latest {
    version: String,
    file: String,
    sha256: String,
}

#[derive(Default)]
struct Inner {
    status: Status,
    ready: Option<(String, PathBuf)>,
    busy: bool,
}

#[derive(Clone, Default)]
pub struct Updater(Arc<Mutex<Inner>>);

/// A version's place in line: numbers first, then preview < beta < rc < the release.
fn rank(v: &str) -> (u64, u64, u64, u8, u64) {
    let v = v.trim_start_matches('v');
    let (main, pre) = v.split_once('-').unwrap_or((v, ""));
    let mut n = main.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    let (a, b, c) = (n.next().unwrap_or(0), n.next().unwrap_or(0), n.next().unwrap_or(0));
    let (kind, num) = pre.split_once('.').unwrap_or((pre, "0"));
    let k = match kind {
        "" => 9,
        "rc" => 3,
        "beta" => 2,
        "preview" => 1,
        _ => 0,
    };
    (a, b, c, k, num.split(|ch: char| !ch.is_ascii_digit()).next().and_then(|d| d.parse().ok()).unwrap_or(0))
}

pub fn newer(candidate: &str, current: &str) -> bool {
    rank(candidate) > rank(current)
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(secs))).build().into()
}

fn log(line: &str) {
    let d = crate::config::data_dir();
    let _ = std::fs::create_dir_all(&d);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join("update.log")) {
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let _ = writeln!(f, "{ms} {line}");
    }
}

impl Updater {
    pub fn status(&self) -> Status {
        self.0.lock().unwrap().status.clone()
    }

    fn set(&self, state: &str, message: String) {
        log(&format!("{state}: {message}"));
        self.0.lock().unwrap().status = Status { state: state.into(), message };
    }

    /// Checks now, and every hour after (only in the installed app).
    pub fn start(&self, ctx: &egui::Context) {
        if cfg!(debug_assertions) || std::env::var("FR4_HOME").is_ok() {
            self.set("idle", "Updates are only checked in the installed app".into());
            return;
        }
        let (me, ctx) = (self.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("updates".into()).spawn(move || loop {
            me.check_now();
            ctx.request_repaint();
            std::thread::sleep(Duration::from_secs(60 * 60));
        });
    }

    /// "Check now" (on its own thread).
    pub fn check(&self, ctx: &egui::Context) {
        let (me, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            me.check_now();
            ctx.request_repaint();
        });
    }

    fn check_now(&self) {
        {
            let mut i = self.0.lock().unwrap();
            if i.busy {
                return;
            }
            i.busy = true;
        }
        if let Err(e) = self.check_inner() {
            let ready = self.0.lock().unwrap().ready.clone();
            match ready {
                Some((v, _)) => self.set("ready", format!("Version {v} will install when you close Flightroom")),
                None => self.set("error", format!("Couldn't check for updates: {e}")),
            }
        }
        self.0.lock().unwrap().busy = false;
    }

    fn check_inner(&self) -> Result<(), String> {
        let current = env!("CARGO_PKG_VERSION");
        self.set("checking", "Checking for updates…".into());
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let res = agent(30).get(&format!("{CHANNEL}/latest.json?t={t}")).call();
        let latest: Latest = match res {
            Ok(mut r) => {
                let text = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
                serde_json::from_str(&text).map_err(|e| e.to_string())?
            }
            Err(ureq::Error::StatusCode(404)) => {
                self.set("none", "No 4.0 updates are published yet".into());
                return Ok(());
            }
            Err(e) => return Err(e.to_string()),
        };
        if !newer(&latest.version, current) {
            self.set("current", "Up to date".into());
            return Ok(());
        }
        if self.0.lock().unwrap().ready.as_ref().is_some_and(|r| r.0 == latest.version) {
            self.set("ready", format!("Version {} will install when you close Flightroom", latest.version));
            return Ok(());
        }
        if !latest.file.starts_with(INSTALLER_PREFIX) || !latest.file.ends_with(INSTALLER_EXT) || latest.file.contains(['/', '\\']) {
            return Err("the update lists an unexpected file".into());
        }
        self.set("downloading", format!("Downloading version {}…", latest.version));
        let dir = crate::config::data_dir().join("updates");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(&latest.file);
        let mut res = agent(1200).get(&format!("{CHANNEL}/{}", latest.file)).call().map_err(|e| e.to_string())?;
        let total: u64 = res.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut reader = res.body_mut().with_config().limit(1 << 30).reader();
        let mut out = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        let (mut got, mut last) = (0u64, 0u64);
        loop {
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            got += n as u64;
            if total > 0 && got * 100 / total >= last + 5 {
                last = got * 100 / total;
                self.0.lock().unwrap().status.message = format!("Downloading version {}… {last}%", latest.version);
            }
        }
        drop(out);
        if hex::encode(hash.finalize()) != latest.sha256.to_lowercase() {
            let _ = std::fs::remove_file(&path);
            return Err("the download was damaged (checksum mismatch)".into());
        }
        self.0.lock().unwrap().ready = Some((latest.version.clone(), path));
        self.set("ready", format!("Version {} will install when you close Flightroom", latest.version));
        Ok(())
    }

    /// Starts the downloaded installer silently; `reopen` opens the new version after.
    pub fn install(&self, reopen: bool) -> bool {
        let Some((v, path)) = self.0.lock().unwrap().ready.take() else { return false };
        let cmd = if cfg!(target_os = "macos") {
            mac_installer(&path, reopen)
        } else {
            let mut cmd = std::process::Command::new(&path);
            cmd.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS"]);
            if reopen {
                cmd.arg("/relaunch=1");
            }
            Ok(cmd)
        };
        match cmd.and_then(|mut c| c.spawn()) {
            Ok(_) => {
                log(&format!("installing {v}"));
                true
            }
            Err(e) => {
                self.set("error", format!("Couldn't start the installer: {e}"));
                false
            }
        }
    }
}

/// Swaps the app for the downloaded one after it has closed (update.log says how it went).
const MAC_SWAP: &str = include_str!("../../../installer/mac-update.sh");

/// The app this program is running from ("/Applications/Flightroom 4.0.app").
fn mac_app(exe: &std::path::Path) -> Option<PathBuf> {
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(PathBuf::from)
}

fn mac_installer(zip: &std::path::Path, reopen: bool) -> std::io::Result<std::process::Command> {
    let app = mac_app(&std::env::current_exe()?).ok_or_else(|| std::io::Error::other("Flightroom isn't running from its app"))?;
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.args(["-c", MAC_SWAP, "flightroom-update"])
        .arg(std::process::id().to_string())
        .arg(zip)
        .arg(app)
        .arg(if reopen { "1" } else { "0" })
        .arg(crate::config::data_dir().join("update.log"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // Its own group, so it lives on when macOS clears up after the app.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_mac_app() {
        let app = |p: &str| mac_app(std::path::Path::new(p)).map(|p| p.to_string_lossy().to_string());
        assert_eq!(app("/Applications/Flightroom 4.0.app/Contents/MacOS/flightroom4").as_deref(), Some("/Applications/Flightroom 4.0.app"));
        assert_eq!(app("/Users/x/flightroom-4/target/release/flightroom4"), None);
    }

    #[test]
    fn versions_go_preview_beta_rc_release() {
        assert!(newer("4.0.0-preview.6", "4.0.0-preview.5"));
        assert!(newer("4.0.0-preview.10", "4.0.0-preview.9"));
        assert!(newer("4.0.0-beta.1", "4.0.0-preview.12"));
        assert!(newer("4.0.0-rc.1", "4.0.0-beta.3"));
        assert!(newer("4.0.0", "4.0.0-rc.2"));
        assert!(newer("4.0.1", "4.0.0"));
        assert!(!newer("4.0.0-preview.5", "4.0.0-preview.5"));
        assert!(!newer("3.10.2", "4.0.0-preview.1"));
    }
}
