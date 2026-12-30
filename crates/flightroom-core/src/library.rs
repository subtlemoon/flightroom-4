//! A folder's photos for Culling and the Library (3.x src-tauri/src/photos.rs
//! without the window plumbing): which files make up each photo, their stars
//! and keywords from the sidecars, the camera's own JPEG previews, a thumbnail
//! cache on disk, and star ratings written back where 3.x and Lightroom read them.

use crate::photolib::{self as lib, PhotoInfo};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

/// Runs at most `n` file reads at once, so a 2,000-photo folder doesn't open 2,000 files together.
pub struct Limiter {
    n: usize,
    active: Mutex<usize>,
    cv: Condvar,
}

impl Limiter {
    pub fn new(n: usize) -> Self {
        Limiter { n, active: Mutex::new(0), cv: Condvar::new() }
    }
    fn active(&self) -> MutexGuard<'_, usize> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn run<T>(&self, f: impl FnOnce() -> T) -> T {
        let mut a = self.active();
        while *a >= self.n {
            a = self.cv.wait(a).unwrap_or_else(|e| e.into_inner());
        }
        *a += 1;
        drop(a);
        struct Slot<'a>(&'a Limiter);
        impl Drop for Slot<'_> {
            fn drop(&mut self) {
                *self.0.active() -= 1;
                self.0.cv.notify_one();
            }
        }
        let _slot = Slot(self);
        f()
    }
}

/// The threads folders and photo files are read on. Kept apart from rayon's own, which develop
/// photos: a file that's still downloading (OneDrive) makes its reader wait, and must not
/// stop another photo from opening.
pub fn file_pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| rayon::ThreadPoolBuilder::new().num_threads(8).thread_name(|i| format!("files-{i}")).build().expect("file threads"))
}

#[derive(Clone)]
struct Cached {
    key: String,
    info: PhotoInfo,
}

/// Photo info by file, least recently used dropped first once full.
struct InfoCache {
    max: usize,
    tick: u64,
    map: HashMap<PathBuf, (Cached, u64)>,
    order: BTreeMap<u64, PathBuf>,
}

impl InfoCache {
    fn new(max: usize) -> Self {
        InfoCache { max, tick: 0, map: HashMap::new(), order: BTreeMap::new() }
    }
    fn get(&mut self, p: &Path) -> Option<&Cached> {
        self.tick += 1;
        let (c, used) = self.map.get_mut(p)?;
        self.order.remove(used);
        *used = self.tick;
        self.order.insert(self.tick, p.to_path_buf());
        Some(c)
    }
    fn insert(&mut self, p: PathBuf, c: Cached) {
        self.remove(&p);
        while self.map.len() >= self.max {
            let Some((_, old)) = self.order.pop_first() else { break };
            self.map.remove(&old);
        }
        self.tick += 1;
        self.order.insert(self.tick, p.clone());
        self.map.insert(p, (c, self.tick));
    }
    fn remove(&mut self, p: &Path) {
        if let Some((_, used)) = self.map.remove(p) {
            self.order.remove(&used);
        }
    }
}

const INFO_CACHE_MAX: usize = 4000;
/// JPEGs made from HEIC, PNG and other pictures without one, kept at most.
const CONVERTED_KEPT: usize = 150;
/// Their long side.
pub const CONVERTED_EDGE: usize = 6144;

/// An absolute path the way Explorer shows it (no trailing separator).
pub fn clean(p: &str) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p));
    let s = abs.to_string_lossy().to_string();
    let trimmed = s.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() || trimmed.ends_with(':') {
        abs
    } else {
        PathBuf::from(trimmed)
    }
}

/// A developed thumbnail's place in a thumbnails folder (3.x's own folder too: same names).
pub fn developed_path_in(dir: &Path, id: &str, sidecar: &Path) -> PathBuf {
    let key = file_key(sidecar).unwrap_or_else(|_| "none".into());
    let mut h = Sha1::new();
    h.update(format!("developed|{id}|{key}").as_bytes());
    dir.join(format!("d{}.jpg", hex::encode(h.finalize())))
}

fn file_key(p: &Path) -> std::io::Result<String> {
    let st = fs::metadata(p)?;
    let mtime = st.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis()).unwrap_or(0);
    Ok(format!("{}:{}", st.len(), mtime))
}

/// Reads photos' info, previews and thumbnails, and writes ratings, safely from many threads.
pub struct Photos {
    info: Mutex<InfoCache>,
    io: Limiter,
    /// Files that download first wait here, not in the way of the ones on this computer.
    cloud_io: Limiter,
    decode: Limiter,
    writes: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    thumbs: PathBuf,
}

impl Photos {
    pub fn new(thumbs: PathBuf) -> Self {
        Photos {
            info: Mutex::new(InfoCache::new(INFO_CACHE_MAX)),
            io: Limiter::new(6),
            cloud_io: Limiter::new(6),
            decode: Limiter::new((std::thread::available_parallelism().map_or(4, |n| n.get()) / 2).clamp(2, 4)),
            writes: Mutex::new(HashMap::new()),
            thumbs,
        }
    }

    pub fn info(&self, p: &Path) -> std::io::Result<(String, PhotoInfo)> {
        let key = file_key(p)?;
        if let Some(c) = self.info.lock().unwrap().get(p) {
            if c.key == key {
                return Ok((key, c.info.clone()));
            }
        }
        let ext = lib::ext_of(&p.to_string_lossy());
        let io = if crate::catalog::cloud_only(p) { &self.cloud_io } else { &self.io };
        let info = io.run(|| {
            let f = lib::FileSource::open(p)?;
            let info = lib::read_photo_info(&f, &ext);
            // Not kept: half of a file looks like a photo without a preview, for as long as it's remembered.
            if f.short() {
                return Err(std::io::Error::other("the file couldn't be read in full"));
            }
            Ok(info)
        })?;
        self.info.lock().unwrap().insert(p.to_path_buf(), Cached { key: key.clone(), info: info.clone() });
        Ok((key, info))
    }

    pub fn forget(&self, p: &Path) {
        self.info.lock().unwrap().remove(p);
    }

    /// Runs `f` holding file `p`'s write lock.
    fn locked<T>(&self, p: &Path, f: impl FnOnce() -> T) -> T {
        let lock = self.writes.lock().unwrap().entry(p.to_path_buf()).or_default().clone();
        let out = {
            let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
            f()
        };
        let mut writes = self.writes.lock().unwrap();
        drop(lock);
        if writes.get(p).is_some_and(|l| Arc::strong_count(l) == 1) {
            writes.remove(p);
        }
        out
    }

    fn thumb_path(&self, p: &Path, key: &str) -> PathBuf {
        let mut h = Sha1::new();
        h.update(format!("{}|{}", p.to_string_lossy(), key).as_bytes());
        self.thumbs.join(format!("{}.jpg", hex::encode(h.finalize())))
    }

    /// Where the thumbnail of a photo as developed is kept (3.x photos.rs developed_path): named
    /// after the photo (or virtual copy) and its sidecar as it is now, so an edit made anywhere
    /// else leaves it unused until it's made again.
    pub fn developed_path(&self, id: &str, sidecar: &Path) -> PathBuf {
        developed_path_in(&self.thumbs, id, sidecar)
    }

    /// Keeps a developed thumbnail (JPEG) for the photo's sidecar as it is now.
    pub fn save_developed(&self, id: &str, sidecar: &Path, jpeg: &[u8]) -> std::io::Result<()> {
        fs::create_dir_all(&self.thumbs)?;
        atomic_write(&self.developed_path(id, sidecar), jpeg)
    }

    fn converted_path(&self, p: &Path, key: &str) -> PathBuf {
        let mut h = Sha1::new();
        h.update(format!("converted|{}|{}", p.to_string_lossy(), key).as_bytes());
        self.thumbs.join(format!("c{}.jpg", hex::encode(h.finalize())))
    }

    /// The preview of a picture with no JPEG in it: decoded once, kept as a JPEG with the thumbnails.
    fn converted(&self, p: &Path, key: &str) -> Result<Vec<u8>, String> {
        let path = self.converted_path(p, key);
        if let Ok(b) = fs::read(&path) {
            return Ok(b);
        }
        self.locked(&path, || {
            if let Ok(b) = fs::read(&path) {
                return Ok(b);
            }
            let ext = lib::ext_of(&p.to_string_lossy());
            let pic = {
                let b = fs::read(p).map_err(|e| e.to_string())?;
                self.decode.run(|| crate::formats::decode(&b, &ext))?
            };
            let jpg = crate::formats::to_jpeg(&crate::formats::shrink(&pic, CONVERTED_EDGE), 92)?;
            let thumb = crate::formats::to_jpeg(&crate::formats::shrink(&pic, 640), 85)?;
            drop(pic);
            let _ = fs::create_dir_all(&self.thumbs).and_then(|_| write_cache(&path, &jpg)).and_then(|_| write_cache(&self.thumb_path(p, key), &thumb));
            prune_cache(&self.thumbs, 'c', CONVERTED_KEPT);
            Ok(jpg)
        })
    }

    /// The photo's biggest JPEG: the one in the file, or the one made from it.
    pub fn preview(&self, p: &Path) -> Option<Vec<u8>> {
        let (key, info) = self.info(p).ok()?;
        if info.decoded.is_some() {
            return self.converted(p, &key).ok();
        }
        info.preview.and_then(|part| read_part(p, &part).ok()).map(lib::strip_exif)
    }

    /// A small JPEG (the camera's own, cached on disk). None when the file has none.
    pub fn thumb(&self, p: &Path) -> Option<Vec<u8>> {
        let (key, info) = self.info(p).ok()?;
        let cached = self.thumb_path(p, &key);
        if let Ok(hit) = fs::read(&cached) {
            return Some(hit);
        }
        if info.decoded.is_some() {
            return self.converted(p, &key).ok().and_then(|_| fs::read(&cached).ok());
        }
        let buf = lib::strip_exif(read_part(p, &info.thumb?).ok()?);
        let _ = fs::create_dir_all(&self.thumbs).and_then(|_| write_cache(&cached, &buf));
        Some(buf)
    }

    /// Puts a thumbnail made from the preview (for files whose camera made none) in the cache.
    pub fn save_thumb(&self, p: &Path, jpg: &[u8]) {
        if let Ok(key) = file_key(p) {
            let _ = fs::create_dir_all(&self.thumbs).and_then(|_| write_cache(&self.thumb_path(p, &key), jpg));
        }
    }

    /// Shooting info for one photo, with the preview's size.
    pub fn meta(&self, p: &Path) -> Option<Meta> {
        let (_, info) = self.info(p).ok()?;
        let decoded = info.decoded.map(|(w, h)| crate::formats::shrunk_size(w as usize, h as usize, CONVERTED_EDGE)).map(|(w, h)| (w as u32, h as u32));
        let size = info.preview.map(|x| (x.width, x.height)).or(decoded).filter(|&(w, h)| w > 0 && h > 0);
        Some(Meta { has_thumb: info.thumb.is_some() || info.decoded.is_some(), size, info })
    }

    /// Sets a photo's stars (0 none, -1 rejected, 1-5) where 3.x and Lightroom keep them:
    /// a standalone JPEG's own XMP block, otherwise its sidecar.
    pub fn rate(&self, photo: &Photo, rating: i32) -> Result<(), String> {
        if !(-1..=5).contains(&rating) {
            return Err("Invalid rating".into());
        }
        let id = PathBuf::from(photo_file(&photo.id));
        if photo.rating_in == "file" {
            self.locked(&id, || {
                let buf = fs::read(&id).map_err(|e| e.to_string())?;
                atomic_write(&id, &lib::set_jpeg_rating(&buf, rating)?).map_err(|e| e.to_string())
            })?;
            self.forget(&id);
        } else {
            let sidecar = PathBuf::from(&photo.sidecar);
            if lib::ext_of(&photo.sidecar) != ".xmp" {
                return Err("Invalid sidecar".into());
            }
            self.locked(&sidecar, || rewrite_sidecar(&sidecar, |old| lib::set_rating(old.as_deref(), rating)))?;
        }
        Ok(())
    }

    /// Reads, changes and writes a sidecar while holding its lock (stars and develop settings share the file).
    pub fn edit_sidecar(&self, sidecar: &Path, f: impl FnOnce(Option<String>) -> String) -> Result<(), String> {
        self.locked(sidecar, || rewrite_sidecar(sidecar, f))
    }

    /// Moves a photo's files (RAW, JPEG, sidecar) to the Recycle Bin. Answers how many went.
    pub fn trash(&self, files: &[PathBuf]) -> Result<usize, String> {
        let mut list: Vec<PathBuf> = Vec::new();
        for p in files {
            if p.is_file() && !list.contains(p) {
                list.push(p.clone());
            }
        }
        if list.is_empty() {
            return Ok(0);
        }
        recycle(&list)?;
        for p in &list {
            self.forget(p);
        }
        Ok(list.len())
    }

    /// The thumbnail cache's size in bytes.
    pub fn cache_size(&self) -> u64 {
        fs::read_dir(&self.thumbs).map_or(0, |rd| rd.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
    }

    pub fn clear_cache(&self) {
        if let Ok(rd) = fs::read_dir(&self.thumbs) {
            for e in rd.flatten() {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

/// What Culling shows about a photo.
#[derive(Clone, Debug)]
pub struct Meta {
    pub info: PhotoInfo,
    /// The preview's size (before turning it upright).
    pub size: Option<(u32, u32)>,
    pub has_thumb: bool,
}

// --- virtual copies ------------------------------------------------------------

/// A virtual copy's id is the photo's path with this and its number after it.
pub const COPY_TAG: &str = "|copy-";

/// The photo file a photo id stands for.
pub fn photo_file(id: &str) -> &str {
    match id.rfind(COPY_TAG) {
        Some(i) if id[i + COPY_TAG.len()..].parse::<u32>().is_ok() => &id[..i],
        _ => id,
    }
}

/// "JWL_7345 [Copy 2].xmp" -> ("JWL_7345", 2).
fn parse_copy_sidecar(name: &str) -> Option<(&str, u32)> {
    if lib::ext_of(name) != ".xmp" {
        return None;
    }
    let stem = name[..name.len() - 4].strip_suffix(']')?;
    let i = stem.rfind(" [Copy ")?;
    let n = stem[i + 7..].parse::<u32>().ok().filter(|&n| n > 0)?;
    Some((&stem[..i], n))
}

/// A sidecar with develop settings in it (Lightroom's or Flightroom's), not just stars.
fn has_develop(text: &str) -> bool {
    text.contains("crs:") || text.contains("fr:")
}

/// Reads an embedded JPEG, its place checked against the file first.
pub fn read_part(p: &Path, part: &lib::JpegPart) -> std::io::Result<Vec<u8>> {
    let f = fs::File::open(p)?;
    let size = f.metadata()?.len();
    let len = part.length.unwrap_or(size);
    let bad = |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("embedded preview {what}"));
    if part.offset.checked_add(len).is_none_or(|end| end > size) {
        return Err(bad("lies outside the file"));
    }
    if len > lib::MAX_PART {
        return Err(bad("is too large"));
    }
    let buf = lib::read_at(&f, part.offset, len as usize);
    if buf.len() as u64 != len {
        return Err(bad("couldn't be read in full"));
    }
    Ok(buf)
}

/// Writes through a temporary file and a rename (the same name 3.x uses), so a
/// crash or full disk never leaves a half-written sidecar or JPEG.
pub fn atomic_write(file: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".flightroom-tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, data)?;
    if let Err(e) = fs::rename(&tmp, file) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn write_cache(file: &Path, data: &[u8]) -> std::io::Result<()> {
    static N: AtomicU64 = AtomicU64::new(0);
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}-{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, data)?;
    if let Err(e) = fs::rename(&tmp, file) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// A sidecar's text. None only when there is none yet: one that can't be read is
/// an error, so Lightroom's data in it is never written over.
pub fn read_sidecar(sidecar: &Path) -> Result<Option<String>, String> {
    Ok(read_sidecar_as(sidecar)?.map(|(text, _)| text))
}

/// A sidecar's text for opening its photo. One that can't be understood counts as none, as
/// always; one that's still online only and won't download is an error, or the photo would
/// open without its edits and the next save would replace them.
pub fn open_sidecar(sidecar: &Path) -> Result<Option<String>, String> {
    match read_sidecar(sidecar) {
        Err(e) if crate::catalog::cloud_only(sidecar) => Err(e),
        r => Ok(r.ok().flatten()),
    }
}

fn read_sidecar_as(sidecar: &Path) -> Result<Option<(String, lib::XmpEncoding)>, String> {
    let name = sidecar.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    match fs::read(sidecar) {
        Ok(bytes) => lib::xmp_file_text(bytes).map_err(|e| format!("{name}: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Couldn't read {name}: {e}")),
    }
}

/// Changes a sidecar, writing it back in the encoding it was in (UTF-8 for a new one).
fn rewrite_sidecar(sidecar: &Path, f: impl FnOnce(Option<String>) -> String) -> Result<(), String> {
    let (old, enc) = match read_sidecar_as(sidecar)? {
        Some((text, enc)) => (Some(text), enc),
        None => (None, lib::XmpEncoding::Utf8),
    };
    atomic_write(sidecar, &lib::xmp_file_bytes(&f(old), enc)).map_err(|e| e.to_string())
}

/// Keeps the newest `kept` * 3/4 of the cache files starting with `prefix`, once there are more than `kept`.
fn prune_cache(dir: &Path, prefix: char, kept: usize) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= kept {
        return;
    }
    files.sort();
    for (_, p) in &files[..files.len() - kept * 3 / 4] {
        let _ = fs::remove_file(p);
    }
}

// --- scanning ------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub id: String,
    pub name: String,
    pub raw: Option<String>,
    pub jpeg: Option<String>,
    pub sidecar: String,
    /// "sidecar" or "file" (a standalone JPEG keeps its stars inside).
    pub rating_in: String,
    pub rating: Option<i32>,
    pub developed: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub copy: Option<u32>,
    pub size: u64,
    pub modified: u64,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub keywords: Vec<String>,
}

impl Photo {
    /// The file to read previews from.
    pub fn file(&self) -> PathBuf {
        PathBuf::from(photo_file(&self.id))
    }
    /// What the name shows (a virtual copy's with its number).
    pub fn label(&self) -> String {
        match self.copy {
            Some(n) => format!("{} (Copy {n})", self.name),
            None => self.name.clone(),
        }
    }
    /// Every file that makes up this photo, for deleting it.
    pub fn files(&self) -> Vec<PathBuf> {
        if self.copy.is_some() {
            return vec![PathBuf::from(&self.sidecar)];
        }
        let mut v: Vec<PathBuf> = [Some(self.id.clone()), self.raw.clone(), self.jpeg.clone(), Some(self.sidecar.clone())].into_iter().flatten().map(PathBuf::from).collect();
        v.dedup();
        v
    }
}

/// Folders a scan doesn't go into: hidden and system ones, and the export folder.
fn skip_dir(name: &str) -> bool {
    name.starts_with('.') || name.starts_with('$') || name.eq_ignore_ascii_case("Exported") || name.eq_ignore_ascii_case("System Volume Information")
}

/// The folder's files, and with `subfolders` those of the folders inside it too.
pub fn scan_dirs(dir: &Path, subfolders: bool) -> Result<Vec<(PathBuf, Vec<String>)>, String> {
    const MAX_DIRS: usize = 2000;
    const MAX_DEPTH: usize = 8;
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        let entries = match fs::read_dir(&d) {
            Ok(e) => e,
            Err(e) if d == dir => return Err(e.to_string()),
            Err(_) => continue,
        };
        let (mut names, mut subs) = (Vec::new(), Vec::new());
        for e in entries.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_string();
            if t.is_file() {
                names.push(name);
            } else if t.is_dir() && subfolders && depth < MAX_DEPTH && !skip_dir(&name) {
                subs.push(name);
            }
        }
        subs.sort_by(|a, b| lib::natural_cmp(b, a));
        stack.extend(subs.into_iter().map(|n| (d.join(n), depth + 1)));
        out.push((d, names));
        if out.len() >= MAX_DIRS {
            break;
        }
    }
    Ok(out)
}

/// Every photo in `root` (and its subfolders with `subfolders`), with stars and keywords from the sidecars.
pub fn scan_photos(root: &Path, subfolders: bool) -> Result<Vec<Photo>, String> {
    use rayon::prelude::*;
    let mut out = Vec::new();
    for (dir, names) in scan_dirs(root, subfolders)? {
        let join = |n: &str| dir.join(n).to_string_lossy().to_string();
        let sidecar = |n: &str| read_sidecar(&dir.join(n)).ok().flatten();
        let mut copies: HashMap<String, Vec<(u32, &String)>> = HashMap::new();
        for n in &names {
            if let Some((base, k)) = parse_copy_sidecar(n) {
                copies.entry(base.to_lowercase()).or_default().push((k, n));
            }
        }
        for list in copies.values_mut() {
            list.sort();
        }
        let groups = lib::group_photos(&names);
        let found: Vec<Vec<Photo>> = file_pool().install(|| groups
            .par_iter()
            .map(|g| {
                let text = g.sidecar.as_deref().and_then(sidecar);
                let id = join(&g.file);
                let (size, modified) = fs::metadata(dir.join(&g.file)).map_or((0, 0), |md| {
                    (md.len(), md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64))
                });
                let made = |id: String, sidecar_name: &str, text: Option<&str>, copy: Option<u32>, rating_in: &str| Photo {
                    id,
                    name: g.file.clone(),
                    raw: g.raw.as_deref().map(join),
                    jpeg: g.jpeg.as_deref().map(join),
                    sidecar: join(sidecar_name),
                    rating_in: rating_in.to_string(),
                    rating: text.and_then(lib::read_rating),
                    developed: text.is_some_and(has_develop),
                    copy,
                    size,
                    modified,
                    keywords: text.map(lib::read_keywords).unwrap_or_default(),
                };
                let own = g.sidecar.clone().or(g.own_sidecar.clone()).unwrap_or_else(|| format!("{}.xmp", g.base));
                let mut out = vec![made(id.clone(), &own, text.as_deref(), None, if g.rating_in_file { "file" } else { "sidecar" })];
                let Some(list) = g.raw.as_ref().and_then(|_| copies.get(&g.base.to_lowercase())) else { return out };
                for &(k, name) in list.iter() {
                    let text = sidecar(name);
                    out.push(made(format!("{id}{COPY_TAG}{k}"), name, text.as_deref(), Some(k), "sidecar"));
                }
                out
            })
            .collect());
        out.extend(found.into_iter().flatten());
    }
    Ok(out)
}

/// Subfolders of `dir`, for the folder list.
pub fn list_dirs(dir: &Path) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !n.starts_with(['.', '$']) && n != "System Volume Information")
        .collect();
    names.sort_by(|a, b| lib::natural_cmp(a, b));
    Ok(names)
}

/// Moves files to the Recycle Bin, where they can be restored from.
#[cfg(windows)]
fn recycle(files: &[PathBuf]) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
    let mut from: Vec<u16> = Vec::new();
    for f in files {
        from.extend(f.as_os_str().encode_wide());
        from.push(0);
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted.as_bool() {
        return Err(format!("Windows couldn't move the files to the Recycle Bin (code {code})"));
    }
    Ok(())
}

/// Moves files to the Trash, as the Finder does (Put Back works on them).
#[cfg(target_os = "macos")]
fn recycle(files: &[PathBuf]) -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let fm = NSFileManager::defaultManager();
    for f in files {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&f.to_string_lossy()));
        fm.trashItemAtURL_resultingItemURL_error(&url, None).map_err(|e| format!("Couldn't move {} to the Trash: {}", f.display(), e.localizedDescription()))?;
    }
    Ok(())
}

/// Elsewhere (development): the desktop's trash folder.
#[cfg(not(any(windows, target_os = "macos")))]
fn recycle(files: &[PathBuf]) -> Result<(), String> {
    let home = std::env::var("HOME").map_err(|_| "no trash folder")?;
    let trash = Path::new(&home).join(".local/share/Trash/files");
    fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
    for f in files {
        let name = f.file_name().ok_or("bad file name")?.to_string_lossy().to_string();
        let mut to = trash.join(&name);
        let mut n = 1;
        while to.exists() {
            n += 1;
            to = trash.join(format!("{n} {name}"));
        }
        fs::rename(f, &to).or_else(|_| fs::copy(f, &to).and_then(|_| fs::remove_file(f))).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratings_go_where_3x_reads_them() {
        let dir = std::env::temp_dir().join(format!("fr4-lib-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("A.NEF"), b"not really a raw").unwrap();
        fs::write(dir.join("A [Copy 1].xmp"), crate::photolib::new_xmp(2)).unwrap();
        let photos = scan_photos(&dir, false).unwrap();
        assert_eq!(photos.len(), 2);
        assert_eq!((photos[0].rating, photos[1].copy, photos[1].rating), (None, Some(1), Some(2)));
        let lib = Photos::new(dir.join("thumbs"));
        lib.rate(&photos[0], 4).unwrap();
        let again = scan_photos(&dir, false).unwrap();
        assert_eq!(again[0].rating, Some(4));
        assert!(dir.join("A.xmp").exists());
        assert_eq!(photo_file(&again[1].id), dir.join("A.NEF").to_string_lossy());
        let _ = fs::remove_dir_all(&dir);
    }
}
