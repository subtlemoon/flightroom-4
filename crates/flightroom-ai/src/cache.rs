//! AI Denoise results kept on disk (3.x develop.rs): one file per photo,
//! width, height, then half floats (camera RGB), named by the photo's path and
//! its file key. 4.0 keeps its own and also finds the ones 3.x made.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Results kept, newest first; the newest always stays.
pub const KEPT: usize = 40;
pub const BUDGET: u64 = 6 << 30;

/// The file name for a photo (its path and the RAW decoder's key, as 3.x names it).
pub fn file_name(path: &Path, key: &str) -> String {
    use sha1::{Digest, Sha1};
    let mut h = Sha1::new();
    h.update(path.to_string_lossy().as_bytes());
    h.update(key.as_bytes());
    format!("{}.frdn", hex::encode(h.finalize()))
}

/// The first of these folders that has a result for the photo.
pub fn find(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// A result for a w x h photo, read a piece at a time straight into its numbers.
pub fn read(path: &Path, w: usize, h: usize) -> Option<Vec<u16>> {
    let mut f = std::fs::File::open(path).ok()?;
    let n = w.checked_mul(h)?.checked_mul(3)?;
    if f.metadata().ok()?.len() != 8 + n as u64 * 2 {
        return None;
    }
    let mut head = [0u8; 8];
    f.read_exact(&mut head).ok()?;
    if head[..4] != (w as u32).to_le_bytes() || head[4..] != (h as u32).to_le_bytes() {
        return None;
    }
    let mut out = vec![0u16; n];
    let mut buf = vec![0u8; 1 << 20];
    for part in out.chunks_mut(buf.len() / 2) {
        let bytes = &mut buf[..part.len() * 2];
        f.read_exact(bytes).ok()?;
        for (v, b) in part.iter_mut().zip(bytes.chunks_exact(2)) {
            *v = u16::from_le_bytes([b[0], b[1]]);
        }
    }
    touch(path);
    Some(out)
}

/// Writes a result (to a .part file first), then lets go of old ones.
pub fn write(path: &Path, w: usize, h: usize, data: &[u16]) -> Result<(), String> {
    let dir = path.parent().ok_or("bad path")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let part = path.with_extension("part");
    let go = || -> std::io::Result<()> {
        let mut f = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&part)?);
        f.write_all(&(w as u32).to_le_bytes())?;
        f.write_all(&(h as u32).to_le_bytes())?;
        let mut buf = vec![0u8; 1 << 20];
        for chunk in data.chunks(buf.len() / 2) {
            let bytes = &mut buf[..chunk.len() * 2];
            for (b, v) in bytes.chunks_exact_mut(2).zip(chunk) {
                b.copy_from_slice(&v.to_le_bytes());
            }
            f.write_all(bytes)?;
        }
        f.into_inner().map(|_| ()).map_err(|e| e.into_error())
    };
    if let Err(e) = go() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Couldn't save the denoised photo: {e}"));
    }
    std::fs::rename(&part, path).map_err(|e| e.to_string())?;
    prune(dir);
    Ok(())
}

/// Marks a result as just used, so it's the last to go.
pub fn touch(path: &Path) {
    if let Ok(f) = std::fs::File::options().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// Lets go of the least recently used results beyond KEPT / BUDGET.
pub fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "frdn"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut used = 0u64;
    for (i, (_, len, f)) in files.into_iter().enumerate() {
        used += len;
        if i > 0 && (i >= KEPT || used > BUDGET) {
            let _ = std::fs::remove_file(f);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn results_come_back() {
        let dir = std::env::temp_dir().join(format!("fr4-dn-{}", std::process::id()));
        let p = dir.join(super::file_name(std::path::Path::new("/a/b.NEF"), "k"));
        let data: Vec<u16> = (0..2 * 3 * 3).map(|i| i as u16 * 7).collect();
        super::write(&p, 2, 3, &data).unwrap();
        assert_eq!(super::read(&p, 2, 3).unwrap(), data);
        assert!(super::read(&p, 3, 2).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
