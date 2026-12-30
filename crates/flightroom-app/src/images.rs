//! Pictures for the window: thumbnails, screen-sized previews and full-size
//! ones, decoded from the camera's own JPEGs on background threads and kept on
//! the graphics card, the least recently used dropped first (3.x src/cull/previews.js).

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use flightroom_core::formats::{self, Picture};
use flightroom_core::library::{photo_file, Photos};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Long side of a thumbnail as decoded (grid cells are 172 px, at up to 2x).
pub const THUMB_EDGE: usize = 360;
/// The biggest texture side used (every graphics card takes 4096; 45 MP previews are split).
const TILE: usize = 4096;
/// How long until a file that couldn't be read is tried again.
const AGAIN: Duration = Duration::from_secs(5);
const THUMBS_KEPT: usize = 500;
/// Screen-sized previews kept: the photo on screen and the ones decoded ahead.
const FIT_BUDGET: usize = 160 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Thumb,
    /// The thumbnail of the photo as developed (3.x develop/thumbs.js), kept on disk by Develop.
    Developed,
    Fit(u32),
    Full,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Key {
    id: String,
    kind: Kind,
}

/// A picture on the graphics card, in one or more tiles (pixel rectangles of the whole).
pub struct Tex {
    pub size: [usize; 2],
    pub tiles: Vec<([usize; 4], TextureHandle)>,
    used: u64,
}

impl Tex {
    /// Draws the picture (or the part of it inside `clip`) into `rect`, the whole picture's place on screen.
    pub fn paint(&self, painter: &egui::Painter, rect: egui::Rect) {
        let (sx, sy) = (rect.width() / self.size[0] as f32, rect.height() / self.size[1] as f32);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        for ([x, y, w, h], t) in &self.tiles {
            let r = egui::Rect::from_min_size(rect.min + egui::vec2(*x as f32 * sx, *y as f32 * sy), egui::vec2(*w as f32 * sx, *h as f32 * sy));
            if painter.clip_rect().intersects(r) {
                painter.image(t.id(), r, uv, egui::Color32::WHITE);
            }
        }
    }
    pub fn bytes(&self) -> usize {
        self.size[0] * self.size[1] * 4
    }
}

enum Out {
    Made(Decoded),
    Failed,
    /// The file couldn't be read just now (still downloading, or its drive went away): tried again after a while.
    Later,
    /// Scrolled past before its turn came: made when asked for again.
    Skipped,
}

struct Decoded {
    size: [usize; 2],
    tiles: Vec<([usize; 4], ColorImage)>,
}

pub struct Images {
    photos: Arc<Photos>,
    tx: Sender<(Key, Out)>,
    rx: Receiver<(Key, Out)>,
    pending: HashSet<Key>,
    failed: HashSet<Key>,
    later: HashMap<Key, Instant>,
    /// When each pending picture was last asked for: one nobody has asked for in a while isn't decoded.
    wanted: Arc<Mutex<HashMap<Key, Instant>>>,
    tex: HashMap<Key, Tex>,
    tick: u64,
    /// Developed photos' sidecars (their thumbnails are named after them), and photos whose
    /// developed thumbnail was just made again (dropped here, so it's read again).
    sidecars: Arc<Mutex<HashMap<String, PathBuf>>>,
    remade: Arc<Mutex<Vec<String>>>,
    small: rayon::ThreadPool,
    big: rayon::ThreadPool,
    full: rayon::ThreadPool,
    /// For files that must download before they can be read (OneDrive): they'd hold up the others.
    cloud: rayon::ThreadPool,
}

fn pool(n: usize, name: &'static str) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(move |i| format!("{name}-{i}")).build().expect("thread pool")
}

impl Images {
    pub fn new(photos: Arc<Photos>, remade: Arc<Mutex<Vec<String>>>) -> Self {
        let (tx, rx) = channel();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        Images {
            photos,
            tx,
            rx,
            pending: HashSet::new(),
            failed: HashSet::new(),
            later: HashMap::new(),
            wanted: Arc::new(Mutex::new(HashMap::new())),
            tex: HashMap::new(),
            tick: 0,
            sidecars: Arc::new(Mutex::new(HashMap::new())),
            remade,
            small: pool((cores / 2).clamp(2, 4), "thumbs"),
            big: pool(2, "previews"),
            full: pool(1, "full"),
            cloud: pool(4, "downloads"),
        }
    }

    /// Takes in what the threads have decoded. Call once a frame.
    pub fn poll(&mut self, ctx: &Context) {
        self.tick += 1;
        let remade = std::mem::take(&mut *self.remade.lock().unwrap());
        for id in remade {
            let key = Key { id, kind: Kind::Developed };
            self.failed.remove(&key);
            if !self.pending.contains(&key) {
                self.tex.remove(&key);
            }
            ctx.request_repaint();
        }
        while let Ok((key, done)) = self.rx.try_recv() {
            self.pending.remove(&key);
            self.wanted.lock().unwrap().remove(&key);
            match done {
                Out::Made(d) => {
                    let opts = TextureOptions::LINEAR;
                    let tiles = d.tiles.into_iter().enumerate().map(|(i, (r, img))| (r, ctx.load_texture(format!("{:?}:{}:{i}", key.kind, key.id), img, opts))).collect();
                    self.tex.insert(key, Tex { size: d.size, tiles, used: self.tick });
                }
                Out::Failed => {
                    self.failed.insert(key);
                }
                Out::Later => {
                    self.later.insert(key, Instant::now());
                    ctx.request_repaint_after(AGAIN);
                }
                Out::Skipped => {}
            }
        }
    }

    /// The picture if it's ready; otherwise asks for it (once).
    pub fn get(&mut self, ctx: &Context, id: &str, kind: Kind) -> Option<&Tex> {
        let key = Key { id: id.to_string(), kind };
        if self.tex.contains_key(&key) {
            let t = self.tex.get_mut(&key).unwrap();
            t.used = self.tick;
            return Some(t);
        }
        self.request(ctx, key);
        None
    }

    /// A filmstrip or grid thumbnail: the photo as developed when it has been edited and its
    /// developed thumbnail is there (shown once read), else the camera's own (3.x Thumb).
    pub fn thumb(&mut self, ctx: &Context, p: &flightroom_core::library::Photo) -> Option<&Tex> {
        if p.developed {
            self.sidecars.lock().unwrap().insert(p.id.clone(), PathBuf::from(&p.sidecar));
            let key = Key { id: p.id.clone(), kind: Kind::Developed };
            if self.tex.contains_key(&key) {
                return self.get(ctx, &p.id, Kind::Developed);
            }
            if !self.failed.contains(&key) {
                self.request(ctx, key);
            }
        }
        self.get(ctx, &p.id, Kind::Thumb)
    }

    /// Whether this picture couldn't be made (no preview in the file, or a broken one).
    pub fn failed(&self, id: &str, kind: Kind) -> bool {
        self.failed.contains(&Key { id: id.to_string(), kind })
    }

    /// Asks for a picture ahead of showing it.
    pub fn preload(&mut self, ctx: &Context, id: &str, kind: Kind) {
        let key = Key { id: id.to_string(), kind };
        if let Some(t) = self.tex.get_mut(&key) {
            t.used = self.tick;
        } else {
            self.request(ctx, key);
        }
    }

    fn request(&mut self, ctx: &Context, key: Key) {
        if self.failed.contains(&key) {
            return;
        }
        if let Some(t) = self.later.get(&key) {
            if let Some(left) = AGAIN.checked_sub(t.elapsed()) {
                ctx.request_repaint_after(left);
                return;
            }
            self.later.remove(&key);
        }
        self.wanted.lock().unwrap().insert(key.clone(), Instant::now());
        if !self.pending.insert(key.clone()) {
            return;
        }
        let (photos, tx, ctx, wanted, sidecars) = (self.photos.clone(), self.tx.clone(), ctx.clone(), self.wanted.clone(), self.sidecars.clone());
        let kind = key.kind;
        let file = PathBuf::from(photo_file(&key.id));
        // Developed thumbnails are read from this computer's own cache.
        let cloud = kind != Kind::Developed && flightroom_core::catalog::cloud_only(&file);
        let job = move || {
            let stale = wanted.lock().unwrap().get(&key).is_none_or(|t| t.elapsed() > Duration::from_millis(1500));
            let out = if stale && matches!(key.kind, Kind::Thumb | Kind::Developed) {
                Out::Skipped
            } else if key.kind == Kind::Developed {
                let side = sidecars.lock().unwrap().get(&key.id).cloned();
                side.and_then(|s| developed(&photos, &key.id, &s)).map_or(Out::Failed, Out::Made)
            } else {
                match make(&photos, &key) {
                    Some(d) => Out::Made(d),
                    None if cloud || (file.exists() && photos.info(&file).is_err()) => Out::Later,
                    None => Out::Failed,
                }
            };
            let _ = tx.send((key, out));
            ctx.request_repaint();
        };
        match kind {
            _ if cloud => self.cloud.spawn(job),
            Kind::Thumb | Kind::Developed => self.small.spawn(job),
            Kind::Fit(_) => self.big.spawn(job),
            Kind::Full => self.full.spawn(job),
        }
    }

    /// Forgets that pictures failed (after a reload: the files may be there now).
    pub fn retry(&mut self) {
        self.later.clear();
        self.failed.clear();
    }

    /// Drops a photo's pictures (its file changed, or it was deleted).
    pub fn forget(&mut self, id: &str) {
        self.tex.retain(|k, _| k.id != id);
        self.failed.retain(|k| k.id != id);
        self.later.retain(|k, _| k.id != id);
    }

    pub fn release_full(&mut self, id: &str) {
        self.tex.remove(&Key { id: id.to_string(), kind: Kind::Full });
    }

    /// Frees the least recently used pictures beyond each kind's limit, never the ones in `keep`.
    pub fn prune(&mut self, keep: &HashSet<String>, fit_edge: u32) {
        let fit_kept = (FIT_BUDGET / ((fit_edge as usize).pow(2) * 2 / 3 * 4).max(1)).clamp(3, 7);
        let mut thumbs: Vec<(u64, Key)> = Vec::new();
        let mut fits: Vec<(u64, Key)> = Vec::new();
        let mut fulls: Vec<(u64, Key)> = Vec::new();
        for (k, t) in &self.tex {
            match k.kind {
                Kind::Thumb | Kind::Developed => thumbs.push((t.used, k.clone())),
                Kind::Fit(e) if e != fit_edge && !keep.contains(&k.id) => fits.push((0, k.clone())),
                Kind::Fit(_) => fits.push((t.used, k.clone())),
                Kind::Full => fulls.push((t.used, k.clone())),
            }
        }
        for (list, max) in [(&mut thumbs, THUMBS_KEPT), (&mut fits, fit_kept), (&mut fulls, 1)] {
            if list.len() <= max {
                continue;
            }
            list.sort_by_key(|(u, _)| *u);
            let n = list.len() - max;
            for (_, k) in list.iter().take(n) {
                if !keep.contains(&k.id) || matches!(k.kind, Kind::Thumb | Kind::Developed) {
                    self.tex.remove(k);
                }
            }
        }
        // Requests nobody wants any more.
        let now = Instant::now();
        self.wanted.lock().unwrap().retain(|_, t| now.duration_since(*t) < Duration::from_secs(10));
    }

    /// Frees everything (leaving a folder).
    pub fn clear(&mut self) {
        self.tex.clear();
        self.later.clear();
        self.failed.clear();
    }

    pub fn gpu_bytes(&self) -> usize {
        self.tex.values().map(Tex::bytes).sum()
    }
}

/// EXIF orientation -> clockwise turn in degrees (mirrored ones shown unmirrored, as 3.x does).
pub fn rotation(orientation: u32) -> u32 {
    match orientation {
        3 | 4 => 180,
        5 | 6 => 90,
        7 | 8 => 270,
        _ => 0,
    }
}

/// A developed thumbnail from disk: 4.0's, or the one 3.x made for the sidecar as it is (same name).
fn developed(photos: &Photos, id: &str, sidecar: &std::path::Path) -> Option<Decoded> {
    let mine = photos.developed_path(id, sidecar);
    let bytes = std::fs::read(&mine).ok().or_else(|| {
        if std::env::var("FR4_HOME").is_ok() {
            return None;
        }
        let old = dirs::data_local_dir()?.join("com.jaewon.flightroom").join("thumbs");
        std::fs::read(flightroom_core::library::developed_path_in(&old, id, sidecar)).ok()
    })?;
    Some(tiles(decode_jpeg(&bytes)?))
}

fn make(photos: &Photos, key: &Key) -> Option<Decoded> {
    let file = PathBuf::from(photo_file(&key.id));
    let turn = photos.info(&file).map_or(0, |(_, i)| rotation(i.orientation));
    let pic = match key.kind {
        Kind::Thumb => match photos.thumb(&file).and_then(|j| decode_jpeg(&j)) {
            Some(p) => formats::shrink(&p, THUMB_EDGE),
            None => {
                // No small preview in the file (most JPEGs): one is made from the big one, once.
                let big = decode_jpeg(&photos.preview(&file)?)?;
                let made = formats::shrink(&big, 640);
                drop(big);
                if let Ok(j) = formats::to_jpeg(&made, 85) {
                    photos.save_thumb(&file, &j);
                }
                formats::shrink(&made, THUMB_EDGE)
            }
        },
        Kind::Fit(edge) => formats::shrink(&decode_jpeg(&photos.preview(&file)?)?, edge as usize),
        Kind::Full => decode_jpeg(&photos.preview(&file)?)?,
        Kind::Developed => return None,
    };
    let pic = turn_picture(pic, turn);
    Some(tiles(pic))
}

pub fn decode_jpeg(bytes: &[u8]) -> Option<Picture> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB).set_max_width(1 << 15).set_max_height(1 << 15);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), opts);
    d.decode_headers().ok()?;
    let (w, h) = d.dimensions()?;
    if w == 0 || h == 0 || w * h > 250_000_000 {
        return None;
    }
    let rgb = d.decode().ok()?;
    (rgb.len() >= w * h * 3).then_some(Picture { w, h, rgb, icc: None })
}

/// Turns a picture clockwise by 0, 90, 180 or 270 degrees.
pub fn turn_picture(p: Picture, deg: u32) -> Picture {
    if deg == 0 {
        return p;
    }
    let (w, h) = (p.w, p.h);
    let (nw, nh) = if deg == 180 { (w, h) } else { (h, w) };
    let mut out = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match deg {
                90 => (h - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            let s = (y * w + x) * 3;
            let d = (ny * nw + nx) * 3;
            out[d..d + 3].copy_from_slice(&p.rgb[s..s + 3]);
        }
    }
    Picture { w: nw, h: nh, rgb: out, icc: p.icc }
}

fn tiles(p: Picture) -> Decoded {
    let mut tiles = Vec::new();
    let mut y = 0;
    while y < p.h {
        let th = TILE.min(p.h - y);
        let mut x = 0;
        while x < p.w {
            let tw = TILE.min(p.w - x);
            let mut rgb = Vec::with_capacity(tw * th * 3);
            for row in y..y + th {
                let at = (row * p.w + x) * 3;
                rgb.extend_from_slice(&p.rgb[at..at + tw * 3]);
            }
            tiles.push(([x, y, tw, th], ColorImage::from_rgb([tw, th], &rgb)));
            x += tw;
        }
        y += th;
    }
    Decoded { size: [p.w, p.h], tiles }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_like_exif_says() {
        // 2 x 1: A B. Turned 90 clockwise: A over B.
        let p = Picture { w: 2, h: 1, rgb: vec![1, 1, 1, 2, 2, 2], icc: None };
        let t = turn_picture(p, 90);
        assert_eq!((t.w, t.h, t.rgb[0], t.rgb[3]), (1, 2, 1, 2));
        let p = Picture { w: 2, h: 1, rgb: vec![1, 1, 1, 2, 2, 2], icc: None };
        let t = turn_picture(p, 270);
        assert_eq!((t.rgb[0], t.rgb[3]), (2, 1));
    }

    #[test]
    fn big_pictures_are_split() {
        let d = tiles(Picture { w: 5000, h: 10, rgb: vec![0; 5000 * 10 * 3], icc: None });
        assert_eq!(d.tiles.len(), 2);
        assert_eq!(d.tiles[1].0, [4096, 0, 904, 10]);
    }
}
