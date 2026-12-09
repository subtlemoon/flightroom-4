//! 3.x's window storage (localStorage): where 3.x kept presets, gear, kits and
//! other choices. WebView2 stores it as a LevelDB database in 3.x's data
//! folder; it is copied first and read, never changed (3.x migrate.rs).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// 3.x's storage folder on this PC, if 3.x ever ran here.
pub fn flightroom3_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let d = base.join("com.jaewon.flightroom").join("EBWebView").join("Default").join("Local Storage").join("leveldb");
    d.is_dir().then_some(d)
}

/// 3.x's stored values (any tauri origin) whose names `want` accepts.
pub fn read(leveldb_dir: &Path, want: impl Fn(&str) -> bool) -> Result<HashMap<String, String>, String> {
    let tmp = std::env::temp_dir().join(format!("flightroom4-store-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    for e in fs::read_dir(leveldb_dir).map_err(|e| e.to_string())?.flatten() {
        let name = e.file_name();
        if name == "LOCK" {
            continue;
        }
        let _ = fs::copy(e.path(), tmp.join(&name));
    }
    let out = read_copy(&tmp, &want);
    let _ = fs::remove_dir_all(&tmp);
    out
}

fn read_copy(dir: &Path, want: &dyn Fn(&str) -> bool) -> Result<HashMap<String, String>, String> {
    use rusty_leveldb::{LdbIterator, Options, DB};
    let opt = Options { create_if_missing: false, ..Options::default() };
    let mut db = DB::open(dir, opt).map_err(|e| e.to_string())?;
    let mut it = db.new_iter().map_err(|e| e.to_string())?;
    let mut out = HashMap::new();
    // seek_to_first stands on the first entry: read it before advancing.
    it.seek_to_first();
    while it.valid() {
        if let Some((k, v)) = it.current() {
            if let Some((origin, key)) = split_key(&k) {
                if origin.contains("tauri") && want(&key) {
                    if let Some(value) = decode(&v) {
                        out.insert(key, value);
                    }
                }
            }
        }
        if !it.advance() {
            break;
        }
    }
    Ok(out)
}

/// Chromium's key layout: "_" + origin + "\0" + encoded key.
fn split_key(k: &[u8]) -> Option<(String, String)> {
    let rest = k.strip_prefix(b"_")?;
    let nul = rest.iter().position(|&c| c == 0)?;
    let origin = String::from_utf8_lossy(&rest[..nul]).to_string();
    Some((origin, decode(&rest[nul + 1..])?))
}

/// Strings are stored with a one-byte tag: 1 = Latin-1, 0 = UTF-16LE.
fn decode(b: &[u8]) -> Option<String> {
    match b.first()? {
        1 => Some(b[1..].iter().map(|&c| c as char).collect()),
        0 => {
            let units: Vec<u16> = b[1..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16(&units).ok()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_both_string_forms() {
        assert_eq!(decode(b"\x01abc").as_deref(), Some("abc"));
        assert_eq!(decode(b"\x00a\x00\xb7\x00").as_deref(), Some("a·"));
    }

    #[test]
    fn reads_a_written_database() {
        use rusty_leveldb::{Options, DB};
        let dir = std::env::temp_dir().join(format!("fr4-webstore-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        {
            let mut db = DB::open(&dir, Options { create_if_missing: true, ..Options::default() }).unwrap();
            db.put(b"_http://tauri.localhost\x00\x01flightroom-presets", b"\x01{\"list\":[]}").unwrap();
            db.put(b"_https://example.com\x00\x01flightroom-presets", b"\x01nope").unwrap();
            db.put(b"_http://tauri.localhost\x00\x01other", b"\x01x").unwrap();
            db.flush().unwrap();
        }
        let got = read(&dir, |k| k.starts_with("flightroom-")).unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got["flightroom-presets"], "{\"list\":[]}");
        let _ = fs::remove_dir_all(&dir);
    }
}
