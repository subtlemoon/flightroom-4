//! Talks to Siril: its own command-line program, running beside Flightroom.
//! Commands go in one line at a time, as in Siril's scripts; what it says comes
//! back. It stays open between edits, so a command starts at once.

use crate::{Cancel, STOPPED};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::Duration;

/// What Siril is doing: the command it started, or how far it is (0..1).
pub enum News<'a> {
    Command(&'a str),
    Part(f32),
}

struct Session {
    child: Child,
    to: Option<ChildStdin>,
    from: Receiver<String>,
}

pub struct Siril {
    bin: PathBuf,
    /// The folder it works in, its own: made here, removed with this.
    pub dir: PathBuf,
    live: Option<Session>,
    n: u64,
}

/// Folders of an earlier Flightroom that didn't get to remove them.
pub fn sweep(root: &Path) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(24 * 3600));
        if old && e.file_name().to_string_lossy().starts_with("siril-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

impl Siril {
    /// `root`: where its working folder goes.
    pub fn new(bin: PathBuf, root: &Path) -> Result<Siril, String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = root.join(format!("siril-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).map_err(disk)?;
        // Settings of its own: a Siril you use yourself keeps yours.
        std::fs::write(dir.join("settings.ini"), "[core]\nextension=.fit\ncheck_updates=false\n").map_err(disk)?;
        Ok(Siril { bin, dir, live: None, n: 0 })
    }

    fn start(&mut self) -> Result<(), String> {
        let mut c = Command::new(&self.bin);
        // Paths relative to its folder, so an accent in a user's name can't trip it.
        c.current_dir(&self.dir).args(["-i", "settings.ini", "-d", ".", "-s", "-"]).env("LANG", "C.UTF-8").env("LANGUAGE", "en");
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // no console window
        }
        let mut child = c.spawn().map_err(|e| format!("Siril couldn't start: {e}"))?;
        let to = child.stdin.take();
        let out = child.stdout.take().ok_or("Siril couldn't start")?;
        let (tx, from) = channel();
        std::thread::spawn(move || {
            let mut out = std::io::BufReader::new(out);
            let mut line = Vec::new();
            while matches!(out.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                #[cfg(test)]
                if std::env::var_os("FR4_SAY").is_some() {
                    eprintln!("  {}", String::from_utf8_lossy(&line).trim());
                }
                if tx.send(String::from_utf8_lossy(&line).trim().to_string()).is_err() {
                    break;
                }
                line.clear();
            }
        });
        self.live = Some(Session { child, to, from });
        // Three quarters of the free memory at most: Flightroom needs some too.
        self.send(&["requires 1.4.0".into(), "set32bits".into(), "setcompress 0".into(), "setmem 0.7".into()], &Cancel::default(), &mut |_| {}).map(|_| ())
    }

    /// Runs commands to the end. An error is Siril's own words; it then starts
    /// afresh for the next ones (the files it saved stay).
    pub fn run(&mut self, cmds: &[String], cancel: &Cancel, news: &mut dyn FnMut(News)) -> Result<Vec<String>, String> {
        if self.live.is_none() {
            self.start()?;
        }
        self.send(cmds, cancel, news)
    }

    fn send(&mut self, cmds: &[String], cancel: &Cancel, news: &mut dyn FnMut(News)) -> Result<Vec<String>, String> {
        self.n += 1;
        // Siril repeats comments as it reaches them: this one says the rest is done.
        let mark = format!("# flightroom {}", self.n);
        let text: String = cmds.iter().map(|c| c.replace(['\n', '\r'], " ")).chain([mark.clone()]).map(|c| c + "\n").collect();
        let s = self.live.as_mut().ok_or("Siril isn't running")?;
        if s.to.as_mut().is_none_or(|t| t.write_all(text.as_bytes()).and_then(|_| t.flush()).is_err()) {
            self.stop();
            return Err("Siril closed unexpectedly".into());
        }
        let mut said: Vec<String> = Vec::new();
        loop {
            if cancel.on() {
                self.stop();
                return Err(STOPPED.into());
            }
            match s.from.recv_timeout(Duration::from_millis(100)) {
                Ok(l) => {
                    if let Some(p) = l.split("progress:").nth(1) {
                        if let Some(v) = p.trim().trim_end_matches('%').rsplit([' ', ',']).next().and_then(|v| v.parse::<f32>().ok()) {
                            news(News::Part((v / 100.0).clamp(0.0, 1.0)));
                        }
                        continue;
                    }
                    // Two of its threads can share a line.
                    let Some(l) = l.strip_prefix("log: ").map(|l| l.split("log: ").next().unwrap_or(l)) else { continue };
                    if l == mark {
                        return Ok(said);
                    }
                    if let Some(c) = l.strip_prefix("Running command: ") {
                        news(News::Command(c.trim()));
                    }
                    said.push(l.to_string());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.stop();
                    return Err(why(&said));
                }
            }
        }
    }

    /// Closes it; the next commands start it again.
    pub fn stop(&mut self) {
        if let Some(mut s) = self.live.take() {
            drop(s.to.take());
            let _ = s.child.kill();
            let _ = s.child.wait();
        }
    }
}

impl Drop for Siril {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The part of Siril's log that says what went wrong.
fn why(said: &[String]) -> String {
    let end = said.iter().rposition(|l| l.starts_with("Error in line") || l.starts_with("Exiting batch")).unwrap_or(said.len());
    let skip = ["Running command", "Error in line", "Exiting batch", "Setting CWD", "Script execution", "Execution time", "Total execution", "#"];
    let mut l: Vec<&str> = said[..end].iter().rev().map(|s| s.as_str()).take(12).take_while(|s| !s.starts_with("Running command")).filter(|s| !s.is_empty() && !skip.iter().any(|k| s.starts_with(k))).take(2).collect();
    l.reverse();
    if l.is_empty() {
        "Siril stopped without saying why".into()
    } else {
        format!("Siril: {}", l.join(" "))
    }
}

/// A file error in plain words.
pub fn disk(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::StorageFull => "The disk is full".into(),
        _ => e.to_string(),
    }
}

/// Tests that need the real program: FR4_SIRIL=<siril-cli>.
#[cfg(test)]
pub fn for_tests() -> Option<Siril> {
    let bin = std::env::var_os("FR4_SIRIL")?;
    Some(Siril::new(bin.into(), &std::env::temp_dir()).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why() {
        let l: Vec<String> = ["Running command: load", "Error opening image nosuch: file not found or not supported.", "Error in line 21 ('load'): file not found.", "Exiting batch processing.", "Script execution failed."].iter().map(|s| s.to_string()).collect();
        assert_eq!(why(&l), "Siril: Error opening image nosuch: file not found or not supported.");
    }

    #[test]
    #[ignore]
    fn answers_and_recovers() {
        let mut s = for_tests().expect("FR4_SIRIL");
        crate::fits::tests::write(&s.dir.join("a.fit"), 300, 200, 16, &[("ROWORDER", "'BOTTOM-UP'")], |c, x, y| 0.1 + 0.05 * c as f32 + 0.001 * ((x * 7 + y * 13) % 17) as f32);
        let go = |s: &mut Siril, c: &str| s.run(&c.split(';').map(String::from).collect::<Vec<_>>(), &Cancel::default(), &mut |_| {});
        go(&mut s, "load a;autostretch;save b").unwrap();
        assert!(s.dir.join("b.fit").exists());
        assert!(go(&mut s, "load nosuch").unwrap_err().contains("nosuch"));
        go(&mut s, "load b;save c").unwrap();
        let c = Cancel::default();
        c.stop();
        assert_eq!(s.run(&["load b".into()], &c, &mut |_| {}).unwrap_err(), STOPPED);
        let d = s.dir.clone();
        drop(s);
        assert!(!d.exists());
    }
}
