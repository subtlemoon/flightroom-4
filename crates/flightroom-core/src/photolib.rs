// Reads camera files without decoding the RAW data. A 50 MB NEF already holds
// JPEG previews made by the camera (a full-size one and a small 640 px one), so
// the culling view only ever reads those few MB plus the header. Star ratings
// are standard XMP (xmp:Rating), the same field Lightroom, Bridge and Capture One use.

use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};

pub const RAW_EXTS: &[&str] = &[
    ".nef", ".nrw", ".cr2", ".cr3", ".arw", ".srf", ".sr2", ".dng", ".orf", ".pef", ".rw2", ".rwl", ".raw", ".raf", ".srw", ".3fr", ".fff", ".iiq", ".mef", ".mos", ".erf",
    ".kdc", ".dcr",
];
pub const JPEG_EXTS: &[&str] = &[".jpg", ".jpeg", ".jpe"];
pub use crate::formats::IMAGE_EXTS;
const HEADER_BYTES: usize = 256 * 1024;

/// Random access to a file's bytes. `get` returns fewer bytes at the end of the file.
pub trait Source {
    fn get(&self, offset: u64, length: usize) -> Vec<u8>;
    /// Total size in bytes (None if unknown).
    fn size(&self) -> Option<u64>;
}

impl Source for [u8] {
    fn get(&self, offset: u64, length: usize) -> Vec<u8> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(self.len());
        let end = start.saturating_add(length).min(self.len());
        self[start..end].to_vec()
    }
    fn size(&self) -> Option<u64> {
        Some(self.len() as u64)
    }
}

/// `length` bytes of a file from `offset` (fewer at its end). The caller keeps
/// `length` sensible: this reserves that much memory.
pub fn read_at(f: &std::fs::File, offset: u64, length: usize) -> Vec<u8> {
    let mut buf = vec![0u8; length];
    let mut done = 0;
    while done < length {
        #[cfg(unix)]
        let r = std::os::unix::fs::FileExt::read_at(f, &mut buf[done..], offset + done as u64);
        #[cfg(windows)]
        let r = std::os::windows::fs::FileExt::seek_read(f, &mut buf[done..], offset + done as u64);
        match r {
            Ok(0) | Err(_) => break,
            Ok(n) => done += n,
        }
    }
    buf.truncate(done);
    buf
}

/// A photo file with its first HEADER_BYTES in memory: nearly all of its metadata
/// sits there, so reading it takes one read of the file instead of dozens.
pub struct FileSource {
    file: std::fs::File,
    size: u64,
    head: Vec<u8>,
    /// A read came back short: the file couldn't be read in full (its download failed, a drive went away).
    short: std::sync::atomic::AtomicBool,
}

impl FileSource {
    pub fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        let want = HEADER_BYTES.min(usize::try_from(size).unwrap_or(usize::MAX));
        let head = read_at(&file, 0, want);
        let short = (head.len() < want).into();
        Ok(FileSource { file, size, head, short })
    }

    /// Whether some of the file couldn't be read, so what was found in it can't be relied on.
    pub fn short(&self) -> bool {
        self.short.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Source for FileSource {
    fn get(&self, offset: u64, length: usize) -> Vec<u8> {
        let end = offset.saturating_add(length as u64);
        if end <= self.head.len() as u64 {
            return self.head[offset as usize..end as usize].to_vec();
        }
        // Lengths come from the file's own metadata: never reserve past its end.
        let left = usize::try_from(self.size.saturating_sub(offset)).unwrap_or(usize::MAX);
        let want = length.min(left);
        let b = read_at(&self.file, offset, want);
        if b.len() < want {
            self.short.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        b
    }
    fn size(&self) -> Option<u64> {
        Some(self.size)
    }
}

fn type_size(t: u16) -> usize {
    match t {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => 1,
    }
}

#[derive(Clone, Debug)]
struct Tag {
    typ: u16,
    n: u32,
    bytes: usize,
    inline: Option<[u8; 4]>,
    offset: u32,
}

struct Ifd {
    tags: HashMap<u16, Tag>,
    next: u32,
}

struct Tiff<'a, S: Source + ?Sized> {
    src: &'a S,
    base: u64,
    le: bool,
    ifd0: u32,
}

impl<'a, S: Source + ?Sized> Tiff<'a, S> {
    fn open(src: &'a S, base: u64) -> Option<Self> {
        let h = src.get(base, 8);
        if h.len() < 8 {
            return None;
        }
        let le = match &h[0..2] {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        let mut t = Tiff { src, base, le, ifd0: 0 };
        t.ifd0 = t.u32(&h, 4);
        Some(t)
    }

    fn u16(&self, b: &[u8], o: usize) -> u16 {
        let a = [b[o], b[o + 1]];
        if self.le { u16::from_le_bytes(a) } else { u16::from_be_bytes(a) }
    }

    fn u32(&self, b: &[u8], o: usize) -> u32 {
        let a = [b[o], b[o + 1], b[o + 2], b[o + 3]];
        if self.le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }
    }

    fn read_ifd(&self, off: u32) -> Option<Ifd> {
        if off == 0 {
            return None;
        }
        let cb = self.src.get(self.base + off as u64, 2);
        if cb.len() < 2 {
            return None;
        }
        let count = self.u16(&cb, 0) as usize;
        if count == 0 || count > 1000 {
            return None;
        }
        let b = self.src.get(self.base + off as u64 + 2, count * 12 + 4);
        if b.len() < count * 12 {
            return None;
        }
        let mut tags = HashMap::new();
        for i in 0..count {
            let e = i * 12;
            let typ = self.u16(&b, e + 2);
            let n = self.u32(&b, e + 4);
            let bytes = type_size(typ).saturating_mul(n as usize);
            // Offsets are relative to the TIFF header at `base`.
            let (inline, offset) = if bytes <= 4 {
                (Some([b[e + 8], b[e + 9], b[e + 10], b[e + 11]]), 0)
            } else {
                (None, self.u32(&b, e + 8))
            };
            tags.insert(self.u16(&b, e), Tag { typ, n, bytes, inline, offset });
        }
        let next = if b.len() >= count * 12 + 4 { self.u32(&b, count * 12) } else { 0 };
        Some(Ifd { tags, next })
    }

    fn raw(&self, t: &Tag) -> Vec<u8> {
        match t.inline {
            Some(b) => b[..t.bytes.min(4)].to_vec(),
            None => self.src.get(self.base + t.offset as u64, t.bytes.min(64 * 1024 * 1024)),
        }
    }

    fn values(&self, t: &Tag) -> Vec<f64> {
        let b = self.raw(t);
        let size = type_size(t.typ);
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < t.n as usize && (i + 1) * size <= b.len() {
            let o = i * size;
            let v = match t.typ {
                3 => self.u16(&b, o) as f64,
                4 | 13 => self.u32(&b, o) as f64,
                9 => self.u32(&b, o) as i32 as f64,
                5 => {
                    let d = self.u32(&b, o + 4);
                    if d == 0 { 0.0 } else { self.u32(&b, o) as f64 / d as f64 }
                }
                10 => {
                    let n = self.u32(&b, o) as i32;
                    let d = self.u32(&b, o + 4) as i32;
                    if d == 0 { 0.0 } else { n as f64 / d as f64 }
                }
                _ => b[o] as f64,
            };
            out.push(v);
            i += 1;
        }
        out
    }

    fn num(&self, ifd: &Ifd, tag: u16) -> Option<f64> {
        ifd.tags.get(&tag).and_then(|t| self.values(t).first().copied())
    }

    fn str(&self, ifd: &Ifd, tag: u16) -> Option<String> {
        let b = self.raw(ifd.tags.get(&tag)?);
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        let s: String = b[..end].iter().map(|&c| c as char).collect();
        let s = s.trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    }
}

/// Embedded previews are a few MB; a bigger one is a damaged or crafted file.
pub const MAX_PART: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct JpegPart {
    pub offset: u64,
    /// None: the whole file is the JPEG.
    pub length: Option<u64>,
    pub width: u32,
    pub height: u32,
}

/// One AF point or area, in fractions of the camera's (unrotated) frame, top left first.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct FocusBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// The camera reports it as in focus (Canon); Nikon's one area is always true.
    pub hit: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Focus {
    /// The camera's AF-area mode, as it names it ("Wide (L)", "Face + Tracking").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub boxes: Vec<FocusBox>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoInfo {
    pub orientation: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f_number: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iso: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focal_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_rating: Option<i32>,
    /// Where the camera focused, from its maker notes (Nikon and Canon).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<Focus>,
    #[serde(skip)]
    pub preview: Option<JpegPart>,
    #[serde(skip)]
    pub thumb: Option<JpegPart>,
    /// A picture with no JPEG in it (HEIC, AVIF, WebP, PNG, TIFF...): its size as
    /// shown. Its preview is made by decoding the whole file (formats.rs).
    #[serde(skip)]
    pub decoded: Option<(u32, u32)>,
}

// Every JPEG the camera embedded, as (offset, length) in file bytes.
fn collect_tiff_jpegs<S: Source + ?Sized>(tiff: &Tiff<S>, ifd: &Ifd, out: &mut Vec<(u64, u64)>) {
    let t = &ifd.tags;
    let b = tiff.base;
    if t.contains_key(&0x201) && t.contains_key(&0x202) {
        if let (Some(o), Some(l)) = (tiff.num(ifd, 0x201), tiff.num(ifd, 0x202)) {
            out.extend(b.checked_add(o as u64).map(|o| (o, l as u64)));
        }
    }
    let compression = tiff.num(ifd, 0x103);
    let photometric = tiff.num(ifd, 0x106);
    let subfile = tiff.num(ifd, 0xfe);
    let is_raw_data = photometric == Some(32803.0) || photometric == Some(34892.0);
    if let (Some(so), Some(_)) = (t.get(&0x111), t.get(&0x117)) {
        if so.n == 1 && !is_raw_data && (compression == Some(6.0) || (compression == Some(7.0) && subfile == Some(1.0))) {
            if let (Some(o), Some(l)) = (tiff.num(ifd, 0x111), tiff.num(ifd, 0x117)) {
                out.extend(b.checked_add(o as u64).map(|o| (o, l as u64)));
            }
        }
    }
    // Panasonic RW2 keeps its preview as a blob in tag 0x2E.
    if let Some(p) = t.get(&0x2e) {
        if p.inline.is_none() && p.offset > 0 {
            out.extend(b.checked_add(p.offset as u64).map(|o| (o, p.bytes as u64)));
        }
    }
}

/// Width/height from a JPEG's start-of-frame, or None if it isn't a baseline/progressive JPEG.
pub fn jpeg_size(buf: &[u8]) -> Option<(u32, u32)> {
    if buf.len() < 4 || buf[0] != 0xff || buf[1] != 0xd8 {
        return None;
    }
    let mut i = 2;
    while i + 9 < buf.len() {
        if buf[i] != 0xff {
            i += 1;
            continue;
        }
        let m = buf[i + 1];
        if m == 0xd8 || m == 0x01 || (0xd0..=0xd7).contains(&m) || m == 0xff {
            i += if m == 0xff { 1 } else { 2 };
            continue;
        }
        let len = u16::from_be_bytes([buf[i + 2], buf[i + 3]]) as usize;
        if m == 0xc0 || m == 0xc1 || m == 0xc2 {
            let h = u16::from_be_bytes([buf[i + 5], buf[i + 6]]) as u32;
            let w = u16::from_be_bytes([buf[i + 7], buf[i + 8]]) as u32;
            return Some((w, h));
        }
        if m == 0xc3 || m == 0xda {
            return None; // lossless (raw data) or no frame header before scan
        }
        i += 2 + len;
    }
    None
}

pub struct Segment {
    pub marker: u8,
    pub start: usize,
    pub end: usize,
    pub data_start: usize,
}

/// JPEG segments before the image data.
pub fn jpeg_segments(buf: &[u8]) -> Vec<Segment> {
    let mut segs = Vec::new();
    if buf.len() < 2 || buf[0] != 0xff || buf[1] != 0xd8 {
        return segs;
    }
    let mut i = 2;
    while i + 4 <= buf.len() && buf[i] == 0xff {
        let marker = buf[i + 1];
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        let len = u16::from_be_bytes([buf[i + 2], buf[i + 3]]) as usize;
        segs.push(Segment { marker, start: i, end: (i + 2 + len).min(buf.len()), data_start: i + 4 });
        i += 2 + len;
    }
    segs
}

const XMP_SIG: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

pub fn is_exif(buf: &[u8], s: &Segment) -> bool {
    s.marker == 0xe1 && buf.get(s.data_start..s.data_start + 6) == Some(b"Exif\0\0")
}

pub fn is_xmp(buf: &[u8], s: &Segment) -> bool {
    s.marker == 0xe1 && buf.get(s.data_start..s.data_start + XMP_SIG.len()) == Some(XMP_SIG)
}

/// Removes the Exif block so the browser can't rotate the image a second time:
/// orientation is applied by the viewer from the original file's metadata.
pub fn strip_exif(buf: Vec<u8>) -> Vec<u8> {
    let segs = jpeg_segments(&buf);
    let exif: Vec<&Segment> = segs.iter().filter(|s| is_exif(&buf, s)).collect();
    if exif.is_empty() {
        return buf;
    }
    let mut out = Vec::with_capacity(buf.len());
    let mut at = 0;
    for s in exif {
        out.extend_from_slice(&buf[at..s.start]);
        at = s.end;
    }
    out.extend_from_slice(&buf[at..]);
    out
}

fn read_exif_info<S: Source + ?Sized>(tiff: &Tiff<S>, ifd0: &Ifd, info: &mut PhotoInfo) -> Option<Ifd> {
    info.make = tiff.str(ifd0, 0x10f);
    info.model = tiff.str(ifd0, 0x110);
    info.orientation = tiff.num(ifd0, 0x112).map(|v| v as u32).filter(|&v| v > 0).unwrap_or(1);
    let exif = tiff.num(ifd0, 0x8769).and_then(|o| tiff.read_ifd(o as u32));
    if let Some(e) = &exif {
        read_exif_ifd(tiff, e, info);
    }
    if let Some(t) = ifd0.tags.get(&0x2bc) {
        info.file_rating = read_rating(&String::from_utf8_lossy(&tiff.raw(t)));
    }
    exif
}

fn read_exif_ifd<S: Source + ?Sized>(tiff: &Tiff<S>, e: &Ifd, info: &mut PhotoInfo) {
    info.exposure = tiff.num(e, 0x829a);
    info.f_number = tiff.num(e, 0x829d);
    info.iso = tiff.num(e, 0x8827);
    info.taken_at = tiff.str(e, 0x9003);
    info.focal_length = tiff.num(e, 0x920a);
    info.lens = tiff.str(e, 0xa434);
    info.focus = read_focus(tiff, e, info.make.as_deref().unwrap_or(""));
}

/// The camera details in an Exif block that starts with a TIFF header at `at`.
fn read_tiff_exif<S: Source + ?Sized>(src: &S, at: u64, info: &mut PhotoInfo) {
    if let Some(tiff) = Tiff::open(src, at) {
        if let Some(ifd0) = tiff.read_ifd(tiff.ifd0) {
            read_exif_info(&tiff, &ifd0, info);
        }
    }
}

// --- ISO base media files (CR3, HEIF, AVIF) -----------------------------------

/// A box of an ISO base media file: its type, and where its contents start and end.
#[derive(Clone, Debug)]
pub struct BmffBox {
    pub kind: [u8; 4],
    pub data: u64,
    pub end: u64,
}

/// The boxes from `start` to `end` (one level: the caller goes into the ones it wants).
pub fn bmff_boxes<S: Source + ?Sized>(src: &S, start: u64, end: u64) -> Vec<BmffBox> {
    let mut out = Vec::new();
    let mut at = start;
    while at + 8 <= end && out.len() < 4096 {
        let h = src.get(at, 16);
        if h.len() < 8 {
            break;
        }
        let size32 = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        let (size, header) = match size32 {
            0 => (end - at, 8),
            1 if h.len() >= 16 => (u64::from_be_bytes(h[8..16].try_into().unwrap()), 16),
            1 => break,
            n => (n, 8),
        };
        if size < header || at.checked_add(size).is_none_or(|e| e > end) {
            break;
        }
        let mut kind = [0u8; 4];
        kind.copy_from_slice(&h[4..8]);
        out.push(BmffBox { kind, data: at + header, end: at + size });
        at += size;
    }
    out
}

const CANON_META: [u8; 16] = [0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48];
const CANON_PREVIEW: [u8; 16] = [0xea, 0xf4, 0x2b, 0x5e, 0x1c, 0x98, 0x4b, 0x88, 0xb9, 0xfb, 0xb7, 0xdc, 0x40, 0x6e, 0x4d, 0x16];

/// Canon CR3: camera details from the CMT boxes, and its JPEGs: the full-size
/// one (the first track's picture) and the 1620 px PRVW one.
fn read_cr3<S: Source + ?Sized>(src: &S, info: &mut PhotoInfo, jpegs: &mut Vec<(u64, u64)>) {
    let Some(size) = src.size() else { return };
    let uuid_of = |b: &BmffBox| -> Option<[u8; 16]> { src.get(b.data, 16).try_into().ok() };
    for top in bmff_boxes(src, 0, size) {
        match &top.kind {
            b"moov" => {
                for b in bmff_boxes(src, top.data, top.end) {
                    if &b.kind == b"uuid" && uuid_of(&b) == Some(CANON_META) {
                        for c in bmff_boxes(src, b.data + 16, b.end) {
                            match &c.kind {
                                b"CMT1" => read_tiff_exif(src, c.data, info),
                                b"CMT2" => {
                                    // The Exif IFD itself, as its own TIFF.
                                    if let Some(tiff) = Tiff::open(src, c.data) {
                                        if let Some(e) = tiff.read_ifd(tiff.ifd0) {
                                            read_exif_ifd(&tiff, &e, info);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    } else if &b.kind == b"trak" {
                        jpegs.extend(first_sample(src, &b));
                    }
                }
            }
            b"uuid" if uuid_of(&top) == Some(CANON_PREVIEW) => {
                // 16 bytes of uuid, 8 more, then the PRVW box: a short header and the JPEG.
                for c in bmff_boxes(src, top.data + 24, top.end) {
                    if &c.kind == b"PRVW" {
                        let head = src.get(c.data, 64);
                        if let Some(i) = head.windows(3).position(|w| w == [0xff, 0xd8, 0xff]) {
                            jpegs.push((c.data + i as u64, c.end - c.data - i as u64));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Where a track's first sample is (offset, length): stco/co64 and stsz, inside mdia/minf/stbl.
fn first_sample<S: Source + ?Sized>(src: &S, trak: &BmffBox) -> Option<(u64, u64)> {
    let mut b = trak.clone();
    for k in [b"mdia", b"minf", b"stbl"] {
        b = bmff_boxes(src, b.data, b.end).into_iter().find(|c| &c.kind == k)?;
    }
    let stbl = bmff_boxes(src, b.data, b.end);
    let stsz = stbl.iter().find(|c| &c.kind == b"stsz")?;
    let h = src.get(stsz.data, 16);
    let fixed = u32::from_be_bytes(h.get(4..8)?.try_into().ok()?) as u64;
    let len = if fixed > 0 { fixed } else { u32::from_be_bytes(h.get(12..16)?.try_into().ok()?) as u64 };
    let offset = if let Some(co) = stbl.iter().find(|c| &c.kind == b"co64") {
        u64::from_be_bytes(src.get(co.data + 8, 8).try_into().ok()?)
    } else {
        let co = stbl.iter().find(|c| &c.kind == b"stco")?;
        u32::from_be_bytes(src.get(co.data + 8, 4).try_into().ok()?) as u64
    };
    Some((offset, len))
}

// --- pictures without a JPEG (formats.rs decodes them) -------------------------

fn read_image_info<S: Source + ?Sized>(src: &S, ext: &str, head: &[u8], info: &mut PhotoInfo) {
    let u16le = |o: usize| head.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32);
    let u32be = |o: usize| head.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let mut size = None;
    let mut xmp: Option<Vec<u8>> = None;
    match ext {
        ".heic" | ".heif" | ".hif" | ".avif" => {
            if let Some(m) = crate::formats::heif_meta(src) {
                if let Some((o, _)) = m.exif.filter(|&(_, l)| l > 8 && l < 16 << 20) {
                    // The block starts with how far its TIFF header is after those 4 bytes.
                    let skip = u32::from_be_bytes(src.get(o, 4).try_into().unwrap_or([0; 4])) as u64;
                    read_tiff_exif(src, o + 4 + skip, info);
                }
                xmp = m.xmp.filter(|&(_, l)| l < 4 << 20).map(|(o, l)| src.get(o, l as usize));
                size = Some(m.shown());
            }
            // The decoder turns the picture as the file says: the Exif orientation is only a note of it.
            info.orientation = 1;
        }
        ".png" => {
            let mut at = 8;
            while at + 12 <= head.len() {
                let (Some(len), Some(kind)) = (u32be(at), head.get(at + 4..at + 8)) else { break };
                let data = at + 8;
                match kind {
                    b"IHDR" => size = u32be(data).zip(u32be(data + 4)),
                    b"eXIf" => read_tiff_exif(src, data as u64, info),
                    b"iTXt" if head[data..].starts_with(b"XML:com.adobe.xmp\0") => {
                        xmp = head.get(data..data + len as usize).map(|b| b.to_vec());
                    }
                    b"IDAT" | b"IEND" => break,
                    _ => {}
                }
                at = data + len as usize + 4;
            }
        }
        ".webp" => {
            // Chunks: the picture first, then (often after megabytes of it) EXIF and XMP.
            let end = src.size().unwrap_or(0);
            let mut at = 12u64;
            while at + 8 <= end {
                let h = src.get(at, 8);
                let len = u32::from_le_bytes(h[4..8].try_into().unwrap()) as u64;
                let d = at + 8;
                let small = |n: u64| src.get(d, n.min(len).min(4 << 20) as usize);
                match &h[0..4] {
                    b"VP8X" => {
                        let c = small(10);
                        let u24 = |o: usize| c.get(o..o + 3).map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0]) + 1);
                        size = u24(4).zip(u24(7));
                    }
                    b"VP8 " if size.is_none() => {
                        let c = small(10);
                        let u = |o: usize| c.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32 & 0x3fff);
                        size = u(6).zip(u(8));
                    }
                    b"VP8L" if size.is_none() => {
                        if let Some(b) = small(5).get(1..5) {
                            let v = u32::from_le_bytes(b.try_into().unwrap());
                            size = Some(((v & 0x3fff) + 1, ((v >> 14) & 0x3fff) + 1));
                        }
                    }
                    b"EXIF" => {
                        let skip = if small(6) == b"Exif\0\0" { 6 } else { 0 };
                        read_tiff_exif(src, d + skip, info);
                    }
                    b"XMP " => xmp = Some(small(len)),
                    _ => {}
                }
                at = d + len + (len & 1);
            }
        }
        ".tif" | ".tiff" => {
            if let Some(tiff) = Tiff::open(src, 0) {
                if let Some(ifd0) = tiff.read_ifd(tiff.ifd0) {
                    read_exif_info(&tiff, &ifd0, info);
                    size = tiff.num(&ifd0, 0x100).zip(tiff.num(&ifd0, 0x101)).map(|(w, h)| (w as u32, h as u32));
                }
            }
        }
        ".bmp" => size = u32::try_from(i32::from_le_bytes(head.get(18..22).and_then(|b| b.try_into().ok()).unwrap_or([0; 4])))
            .ok()
            .zip(head.get(22..26).map(|b| i32::from_le_bytes(b.try_into().unwrap()).unsigned_abs())),
        ".gif" => size = u16le(6).zip(u16le(8)),
        ".psd" | ".psb" if head.starts_with(b"8BPS") => {
            let be = |at: usize| head.get(at..at + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()));
            size = be(18).zip(be(14));
            // Image resources: Exif (1058) and XMP (1060).
            let mode_len = be(26).unwrap_or(0) as u64;
            let res_at = 30 + mode_len;
            let res = src.get(res_at, 4);
            let res_len = res.get(..4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap())) as u64;
            let (mut at, end) = (res_at + 4, res_at + 4 + res_len.min(64 << 20));
            while at + 12 <= end {
                let h = src.get(at, 7);
                if h.len() < 7 || &h[..4] != b"8BIM" {
                    break;
                }
                let id = u16::from_be_bytes([h[4], h[5]]);
                let name = h[6] as u64;
                let len_at = at + 6 + name + 1 + (name + 1) % 2;
                let l = src.get(len_at, 4);
                let Some(len) = l.get(..4).map(|b| u32::from_be_bytes(b.try_into().unwrap()) as u64) else { break };
                let data = len_at + 4;
                match id {
                    1058 => read_tiff_exif(src, data, info),
                    1060 if len < 4 << 20 => xmp = Some(src.get(data, len as usize)),
                    _ => {}
                }
                at = data + len + (len & 1);
            }
            // Photoshop turns the picture upright when it opens a photo.
            info.orientation = 1;
        }
        _ => {}
    }
    if let Some(x) = xmp {
        info.file_rating = info.file_rating.or(read_rating(&String::from_utf8_lossy(&x)));
    }
    // As stored, like a JPEG's (the viewer turns it by `orientation`); 0 x 0 when the header doesn't say.
    info.decoded = Some(size.unwrap_or((0, 0)));
}

// --- focus points ------------------------------------------------------------

fn u16_at(le: bool, b: &[u8], o: usize) -> Option<u16> {
    let a = [*b.get(o)?, *b.get(o + 1)?];
    Some(if le { u16::from_le_bytes(a) } else { u16::from_be_bytes(a) })
}

/// The AF point(s) from the maker notes. Nikon writes one AF area (AFInfo2: the
/// area's centre and size, from the Z bodies' version 03xx, or live view on older
/// ones); Canon writes every AF point with the ones that were in focus (AFInfo2).
fn read_focus<S: Source + ?Sized>(tiff: &Tiff<S>, exif: &Ifd, make: &str) -> Option<Focus> {
    let mn = exif.tags.get(&0x927c).filter(|t| t.inline.is_none() && t.offset != 0)?;
    let start = tiff.base + mn.offset as u64;
    let make = make.to_ascii_lowercase();
    if make.starts_with("nikon") {
        let head = tiff.src.get(start, 10);
        if head.len() < 10 || &head[0..6] != b"Nikon\0" {
            return None;
        }
        let t = Tiff::open(tiff.src, start + 10)?;
        let ifd = t.read_ifd(t.ifd0)?;
        nikon_focus(&t.raw(ifd.tags.get(&0xb7)?), t.le)
    } else if make.starts_with("canon") {
        let ifd = tiff.read_ifd(mn.offset)?;
        let t = ifd.tags.get(&0x26)?;
        canon_focus(&tiff.raw(t), tiff.le)
    } else {
        None
    }
}

fn nikon_area_mode(v: u8) -> Option<&'static str> {
    Some(match v {
        192 => "Pinpoint",
        193 => "Single point",
        194 => "Dynamic area",
        195 => "Wide (S)",
        196 => "Wide (L)",
        197 => "Auto area",
        204 => "Dynamic (S)",
        205 => "Dynamic (M)",
        206 => "Dynamic (L)",
        207 => "3D tracking",
        _ => return None,
    })
}

pub fn nikon_focus(b: &[u8], le: bool) -> Option<Focus> {
    let ver = b.get(0..4)?;
    // Where the AF image size and the area sit: Z bodies (03xx), or older bodies in live view.
    let at = match ver {
        [b'0', b'3', ..] => 0x2a,
        [b'0', b'1', ..] if b.get(4).is_some_and(|&c| c != 0) => 0x10,
        _ => return None,
    };
    let v = |i: usize| u16_at(le, b, at + i * 2).map(|x| x as f32);
    let (iw, ih, cx, cy, w, h) = (v(0)?, v(1)?, v(2)?, v(3)?, v(4)?, v(5)?);
    if iw < 1.0 || ih < 1.0 || w < 1.0 || h < 1.0 || cx > iw || cy > ih {
        return None;
    }
    let mode = if at == 0x2a { b.get(5).and_then(|&m| nikon_area_mode(m)).map(String::from) } else { None };
    Some(Focus { mode, boxes: vec![FocusBox { x: (cx - w / 2.0) / iw, y: (cy - h / 2.0) / ih, w: w / iw, h: h / ih, hit: true }] })
}

fn canon_area_mode(v: u16) -> Option<&'static str> {
    Some(match v {
        0 => "Off",
        1 => "AF point expansion",
        2 => "Single point",
        4 => "Auto",
        5 => "Face detect",
        6 => "Face + Tracking",
        7 => "Zone",
        8 => "AF point expansion (4)",
        9 => "Spot",
        10 => "AF point expansion (8)",
        11 => "Flexizone multi",
        13 => "Flexizone single",
        14 => "Large zone",
        _ => return None,
    })
}

pub fn canon_focus(b: &[u8], le: bool) -> Option<Focus> {
    let w: Vec<u16> = (0..b.len() / 2).filter_map(|i| u16_at(le, b, i * 2)).collect();
    let n = *w.get(2)? as usize;
    let valid = (*w.get(3)? as usize).min(n);
    let (iw, ih) = (*w.get(6)? as f32, *w.get(7)? as f32);
    let words = n.div_ceil(16);
    if n == 0 || valid == 0 || iw < 1.0 || ih < 1.0 || w.len() < 8 + 4 * n + words {
        return None;
    }
    let col = |k: usize, i: usize| w[8 + k * n + i];
    let bit = |base: usize, i: usize| w.get(base + i / 16).is_some_and(|m| m & (1 << (i % 16)) != 0);
    let in_focus = 8 + 4 * n;
    let selected = in_focus + words;
    let has_selected = w.len() >= selected + words;
    let mut boxes = Vec::new();
    for i in 0..valid {
        let (bw, bh) = (col(0, i) as f32, col(1, i) as f32);
        if bw < 1.0 || bh < 1.0 {
            continue;
        }
        let hit = bit(in_focus, i);
        // Points that were neither in focus nor picked would only clutter the photo.
        if !hit && has_selected && !bit(selected, i) {
            continue;
        }
        // Positions are from the middle of the frame, y going up.
        let (x, y) = (col(2, i) as i16 as f32, col(3, i) as i16 as f32);
        boxes.push(FocusBox { x: (iw / 2.0 + x - bw / 2.0) / iw, y: (ih / 2.0 - y - bh / 2.0) / ih, w: bw / iw, h: bh / ih, hit });
    }
    // When some point found focus, only those count.
    if boxes.iter().any(|b| b.hit) {
        boxes.retain(|b| b.hit);
    }
    // Manual focus with every point picked: nothing to show.
    if boxes.is_empty() || (!boxes[0].hit && boxes.len() > 9) {
        return None;
    }
    Some(Focus { mode: canon_area_mode(w[1]).map(String::from), boxes })
}

// Nikon maker notes hold a second, small (640 px) preview in "PreviewIFD".
fn nikon_preview<S: Source + ?Sized>(src: &S, exif_tiff: &Tiff<S>, exif: Option<&Ifd>, out: &mut Vec<(u64, u64)>) {
    let Some(mn) = exif.and_then(|e| e.tags.get(&0x927c)) else { return };
    if mn.inline.is_some() || mn.offset == 0 {
        return;
    }
    let start = exif_tiff.base + mn.offset as u64;
    let head = src.get(start, 10);
    if head.len() < 10 || &head[0..6] != b"Nikon\0" || head[6] != 2 {
        return;
    }
    let Some(tiff) = Tiff::open(src, start + 10) else { return };
    let Some(ifd) = tiff.read_ifd(tiff.ifd0) else { return };
    let Some(preview_off) = tiff.num(&ifd, 0x11) else { return };
    if let Some(preview) = tiff.read_ifd(preview_off as u32) {
        collect_tiff_jpegs(&tiff, &preview, out);
    }
}

pub fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if !name[i..].contains(['/', '\\']) => name[i..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn base_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) => &name[..i],
        None => name,
    }
}

/// Everything the viewer needs from one file: orientation, shooting info, in-file
/// rating, and where the biggest (preview) and a small (thumb) JPEG sit in the file.
pub fn read_photo_info<S: Source + ?Sized>(src: &S, ext: &str) -> PhotoInfo {
    let mut info = PhotoInfo { orientation: 1, ..Default::default() };
    let mut jpegs: Vec<(u64, u64)> = Vec::new();
    let head = src.get(0, HEADER_BYTES);

    if JPEG_EXTS.contains(&ext) {
        for s in jpeg_segments(&head) {
            if is_exif(&head, &s) {
                if let Some(tiff) = Tiff::open(src, s.start as u64 + 10) {
                    if let Some(ifd0) = tiff.read_ifd(tiff.ifd0) {
                        read_exif_info(&tiff, &ifd0, &mut info);
                    }
                }
            } else if is_xmp(&head, &s) {
                let body = &head[(s.data_start + XMP_SIG.len()).min(s.end)..s.end];
                info.file_rating = read_rating(&String::from_utf8_lossy(body));
            }
        }
        let (w, h) = jpeg_size(&head).unwrap_or((0, 0));
        info.preview = Some(JpegPart { offset: 0, length: None, width: w, height: h });
        return info;
    }

    if IMAGE_EXTS.contains(&ext) {
        read_image_info(src, ext, &head, &mut info);
        return info;
    }

    if ext == ".cr3" {
        read_cr3(src, &mut info, &mut jpegs);
    } else if ext == ".raf" {
        // Fujifilm: big-endian offset/length of the embedded JPEG at bytes 84 and 88.
        if head.len() < 92 {
            return info;
        }
        let off = u32::from_be_bytes([head[84], head[85], head[86], head[87]]) as u64;
        let len = u32::from_be_bytes([head[88], head[89], head[90], head[91]]) as u64;
        let jpg = src.get(off, (len as usize).min(HEADER_BYTES));
        for s in jpeg_segments(&jpg) {
            if !is_exif(&jpg, &s) {
                continue;
            }
            if let Some(tiff) = Tiff::open(src, off + s.start as u64 + 10) {
                if let Some(ifd0) = tiff.read_ifd(tiff.ifd0) {
                    read_exif_info(&tiff, &ifd0, &mut info);
                }
            }
        }
        jpegs.push((off, len));
    } else {
        let Some(tiff) = Tiff::open(src, 0) else { return info };
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([(tiff.ifd0, 0u32)]);
        let mut first = true;
        while let Some((off, depth)) = queue.pop_front() {
            if seen.len() >= 12 {
                break;
            }
            if off == 0 || !seen.insert(off) {
                continue;
            }
            let Some(ifd) = tiff.read_ifd(off) else { continue };
            if first {
                first = false;
                let exif = read_exif_info(&tiff, &ifd, &mut info);
                nikon_preview(src, &tiff, exif.as_ref(), &mut jpegs);
            }
            collect_tiff_jpegs(&tiff, &ifd, &mut jpegs);
            if depth < 2 {
                if let Some(t) = ifd.tags.get(&0x14a) {
                    for s in tiff.values(t) {
                        queue.push_back((s as u32, depth + 1));
                    }
                }
            }
            if depth == 0 && ifd.next != 0 {
                queue.push_back((ifd.next, 0));
            }
        }
    }

    let mut found: Vec<JpegPart> = Vec::new();
    let size = src.size().unwrap_or(0);
    for (offset, length) in jpegs {
        // Offsets and lengths are the file's own word: keep only parts inside it.
        if !(1000..=MAX_PART).contains(&length) || offset.checked_add(length).map_or(true, |end| end > size) {
            continue;
        }
        if let Some((width, height)) = jpeg_size(&src.get(offset, (length as usize).min(65536))) {
            found.push(JpegPart { offset, length: Some(length), width, height });
        }
    }
    found.sort_by_key(|j| std::cmp::Reverse(j.width as u64 * j.height as u64));
    if let Some(p) = found.first() {
        info.preview = Some(*p);
    }
    info.thumb = found.iter().skip(1).rfind(|j| j.width.max(j.height) >= 400).copied();
    info
}

// --- XMP ratings -----------------------------------------------------------

/// xmp:Rating from an XMP packet: 1-5 stars, 0 = no stars, -1 = rejected (Bridge).
pub fn read_rating(xmp: &str) -> Option<i32> {
    for prefix in ["xmp:Rating", "xap:Rating"] {
        let mut from = 0;
        while let Some(i) = xmp[from..].find(prefix) {
            let at = from + i;
            from = at + prefix.len();
            // Word boundary before (so MicrosoftPhoto:Rating doesn't count).
            if at > 0 && is_word(xmp.as_bytes()[at - 1]) {
                continue;
            }
            let rest = &xmp[from..];
            let t = rest.trim_start();
            if let Some(t) = t.strip_prefix('=') {
                let t = t.trim_start();
                let q = t.chars().next();
                if q == Some('"') || q == Some('\'') {
                    let v: String = t[1..].chars().take_while(|c| *c == '-' || c.is_ascii_digit()).collect();
                    if t[1 + v.len()..].starts_with(q.unwrap()) {
                        if let Ok(n) = v.parse() {
                            return Some(n);
                        }
                    }
                }
            } else if let Some(t) = rest.strip_prefix('>') {
                let v: String = t.trim_start().chars().take_while(|c| *c == '-' || c.is_ascii_digit()).collect();
                if let Ok(n) = v.parse() {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

pub const XMP_NS: &str = "http://ns.adobe.com/xap/1.0/";

pub fn new_xmp(rating: i32) -> String {
    format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Flightroom\">\n <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"\"\n    xmlns:xmp=\"{XMP_NS}\"\n   xmp:Rating=\"{rating}\"/>\n </rdf:RDF>\n</x:xmpmeta>\n"
    )
}

/// An XMP packet's bytes as text Flightroom can edit in place. None: blank, so a
/// new packet may be written. Anything else (not UTF-8, no rdf:Description) is an
/// error, so metadata Flightroom can't read is never replaced with a new packet.
/// (XMP inside a JPEG is always UTF-8; sidecars can also be UTF-16: xmp_file_text.)
pub fn xmp_text(bytes: Vec<u8>) -> Result<Option<String>, String> {
    let text = String::from_utf8(bytes).map_err(|_| "its XMP isn't UTF-8 text, so Flightroom leaves it unchanged".to_string())?;
    editable_xmp(text)
}

fn editable_xmp(text: String) -> Result<Option<String>, String> {
    if text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0').is_empty() {
        return Ok(None);
    }
    if !text.contains("<rdf:Description") {
        return Err("its XMP has no rdf:Description Flightroom can edit, so it is left unchanged".into());
    }
    Ok(Some(text))
}

/// How a sidecar's text is stored, so an edit is written back the same way (and
/// any `encoding="UTF-16"` declaration in it stays true).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum XmpEncoding {
    Utf8,
    Utf16 { big_endian: bool, bom: bool },
}

/// A sidecar's bytes as editable text (see xmp_text) and how they were stored:
/// UTF-8, or UTF-16 found by its byte order mark or, without one, by the `<` it starts with.
pub fn xmp_file_text(bytes: Vec<u8>) -> Result<Option<(String, XmpEncoding)>, String> {
    let utf16 = match bytes.as_slice() {
        [0xff, 0xfe, ..] => Some((false, true)),
        [0xfe, 0xff, ..] => Some((true, true)),
        [b'<', 0, ..] => Some((false, false)),
        [0, b'<', ..] => Some((true, false)),
        _ => None,
    };
    let Some((big_endian, bom)) = utf16 else { return Ok(xmp_text(bytes)?.map(|t| (t, XmpEncoding::Utf8))) };
    let body = &bytes[if bom { 2 } else { 0 }..];
    let bad = || "its XMP isn't valid UTF-16 text, so Flightroom leaves it unchanged".to_string();
    if body.len() % 2 != 0 {
        return Err(bad());
    }
    let units: Vec<u16> = body.chunks_exact(2).map(|b| if big_endian { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) }).collect();
    let text = String::from_utf16(&units).map_err(|_| bad())?;
    Ok(editable_xmp(text)?.map(|t| (t, XmpEncoding::Utf16 { big_endian, bom })))
}

/// Text as bytes in the given encoding (the inverse of xmp_file_text).
pub fn xmp_file_bytes(text: &str, enc: XmpEncoding) -> Vec<u8> {
    match enc {
        XmpEncoding::Utf8 => text.as_bytes().to_vec(),
        XmpEncoding::Utf16 { big_endian, bom } => {
            let mut out = Vec::with_capacity(2 + text.len() * 2);
            for u in bom.then_some(0xfeff).into_iter().chain(text.encode_utf16()) {
                out.extend(if big_endian { u.to_be_bytes() } else { u.to_le_bytes() });
            }
            out
        }
    }
}

/// Sets xmp:Rating in an existing XMP packet and leaves everything else untouched
/// (Lightroom keeps edits, keywords and labels in the same file).
/// Keywords (dc:subject) from an XMP packet, as Lightroom writes them.
pub fn read_keywords(xmp: &str) -> Vec<String> {
    if !xmp.contains("dc:subject") {
        return Vec::new();
    }
    let doc = crate::xmp::Doc::new(xmp);
    let mut out: Vec<String> = Vec::new();
    for k in doc.get_seq("dc", "subject").unwrap_or_default() {
        let k = k.trim().to_string();
        if !k.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&k)) {
            out.push(k);
        }
    }
    out
}

const DC_NS: &str = "http://purl.org/dc/elements/1.1/";

/// An XMP packet with these keywords added and those taken away (case doesn't matter).
pub fn set_keywords(xmp: Option<&str>, add: &[String], remove: &[String]) -> String {
    let base = match xmp.filter(|x| x.contains("<rdf:Description")) {
        Some(x) => x.to_string(),
        None => crate::xmp::empty(),
    };
    let mut list = read_keywords(&base);
    list.retain(|k| !remove.iter().any(|r| r.eq_ignore_ascii_case(k)));
    for a in add {
        let a = a.trim();
        if !a.is_empty() && !list.iter().any(|k| k.eq_ignore_ascii_case(a)) {
            list.push(a.to_string());
        }
    }
    let mut doc = crate::xmp::Doc::new(&base);
    let lis: String = list.iter().map(|k| format!("\n     <rdf:li>{}</rdf:li>", crate::xmp::escape(k))).collect();
    let inner = if list.is_empty() { String::new() } else { format!("\n    <rdf:Bag>{lis}\n    </rdf:Bag>\n   ") };
    doc.set_xml("dc", "subject", &inner, DC_NS);
    doc.text
}

pub fn set_rating(xmp: Option<&str>, rating: i32) -> String {
    let Some(xmp) = xmp.filter(|x| x.contains("<rdf:Description")) else { return new_xmp(rating) };
    let mut doc = crate::xmp::Doc::new(xmp);
    doc.set_attr("xmp", "Rating", &rating.to_string(), XMP_NS);
    doc.text
}

/// Returns a copy of a JPEG file with its XMP packet's rating set (added if missing).
pub fn set_jpeg_rating(buf: &[u8], rating: i32) -> Result<Vec<u8>, String> {
    let segs = jpeg_segments(buf);
    let old = segs.iter().find(|s| is_xmp(buf, s));
    let old_packet = match old {
        Some(s) => xmp_text(buf[(s.data_start + XMP_SIG.len()).min(s.end)..s.end].to_vec()).map_err(|e| format!("This JPEG can't be rated: {e}"))?,
        None => None,
    };
    let packet = set_rating(old_packet.as_deref(), rating);
    let wrapped = if packet.contains("<?xpacket begin") {
        packet
    } else {
        format!("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n{packet}<?xpacket end=\"w\"?>")
    };
    let mut body = XMP_SIG.to_vec();
    body.extend_from_slice(wrapped.as_bytes());
    if body.len() + 2 > 0xffff {
        return Err("XMP block is too large".into());
    }
    let mut seg = vec![0xff, 0xe1];
    seg.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    seg.extend_from_slice(&body);
    let mut out = Vec::with_capacity(buf.len() + seg.len());
    if let Some(o) = old {
        out.extend_from_slice(&buf[..o.start]);
        out.extend_from_slice(&seg);
        out.extend_from_slice(&buf[o.end..]);
    } else {
        // Put it after the JFIF/Exif headers, where other apps expect it.
        let at = segs.iter().rfind(|s| s.marker == 0xe0 || is_exif(buf, s)).map(|s| s.end).unwrap_or(2);
        out.extend_from_slice(&buf[..at]);
        out.extend_from_slice(&seg);
        out.extend_from_slice(&buf[at..]);
    }
    Ok(out)
}

// --- Folder listing ---------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub base: String,
    pub raw: Option<String>,
    pub jpeg: Option<String>,
    pub sidecar: Option<String>,
    pub file: String,
    pub rating_in_file: bool,
    /// The sidecar to use when it isn't `<base>.xmp`.
    pub own_sidecar: Option<String>,
}

/// Natural sort like Explorer: "DSC_9" before "DSC_10", case-insensitive.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    loop {
        match (x.first(), y.first()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let n = x.iter().take_while(|c| c.is_ascii_digit()).count();
                let m = y.iter().take_while(|c| c.is_ascii_digit()).count();
                let (p, q) = (&x[..n], &y[..m]);
                let pt = std::str::from_utf8(p).unwrap().trim_start_matches('0');
                let qt = std::str::from_utf8(q).unwrap().trim_start_matches('0');
                let o = pt.len().cmp(&qt.len()).then(pt.cmp(qt));
                if o != Ordering::Equal {
                    return o;
                }
                x = &x[n..];
                y = &y[m..];
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return c.cmp(d);
                }
                x = &x[1..];
                y = &y[1..];
            }
        }
    }
}

/// Groups a folder's file names into photos. A RAW and a JPEG (or HEIF, PNG...)
/// with the same name (RAW+JPEG shooting) are one photo, rated through the RAW's
/// .xmp sidecar the way Lightroom treats them. A JPEG on its own keeps its rating
/// inside the file; other pictures on their own use a sidecar.
pub fn group_photos(names: &[String]) -> Vec<Group> {
    // Of several pictures with one name, a JPEG goes with the RAW first.
    let rank = |ext: &str| if JPEG_EXTS.contains(&ext) { 0 } else { 1 };
    let mut order: Vec<String> = Vec::new();
    let mut by_base: HashMap<String, (Group, Vec<String>)> = HashMap::new();
    let mut alone = Vec::new();
    for name in names {
        let ext = ext_of(name);
        let key = base_of(name).to_lowercase();
        let (g, pictures) = by_base.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            (Group { base: base_of(name).to_string(), ..Default::default() }, Vec::new())
        });
        if crate::psd::is_psd(&ext) {
            // A Photoshop document is always a photo of its own (often the edit of a RAW beside it).
            let own = format!("{name}.xmp");
            let sidecar = names.iter().find(|n| n.eq_ignore_ascii_case(&own)).cloned();
            let base = base_of(name).to_string();
            alone.push(Group { base, sidecar, file: name.clone(), rating_in_file: false, own_sidecar: Some(own), jpeg: Some(name.clone()), raw: None });
        } else if RAW_EXTS.contains(&ext.as_str()) && g.raw.is_none() {
            g.raw = Some(name.clone());
        } else if JPEG_EXTS.contains(&ext.as_str()) || IMAGE_EXTS.contains(&ext.as_str()) {
            pictures.push(name.clone());
        } else if ext == ".xmp" {
            g.sidecar = Some(name.clone());
        }
    }
    let mut out: Vec<Group> = alone;
    for k in order {
        let Some((mut g, mut pictures)) = by_base.remove(&k) else { continue };
        pictures.sort_by(|a, b| rank(&ext_of(a)).cmp(&rank(&ext_of(b))).then_with(|| natural_cmp(a, b)));
        let mut rest = pictures.into_iter();
        g.jpeg = rest.next();
        // More pictures with the same name ("IMG_1.JPG" and "IMG_1.HEIC") are photos of their own,
        // each with a sidecar named after the whole file, so they don't share stars.
        for extra in rest {
            let in_file = JPEG_EXTS.contains(&ext_of(&extra).as_str());
            let own = format!("{extra}.xmp");
            let sidecar = names.iter().find(|n| n.eq_ignore_ascii_case(&own)).cloned();
            out.push(Group { base: g.base.clone(), sidecar, file: extra.clone(), rating_in_file: in_file, own_sidecar: Some(own), jpeg: Some(extra), raw: None });
        }
        if g.raw.is_none() && g.jpeg.is_none() {
            continue;
        }
        g.file = g.raw.clone().or(g.jpeg.clone()).unwrap();
        g.rating_in_file = g.raw.is_none() && JPEG_EXTS.contains(&ext_of(&g.file).as_str());
        out.push(g);
    }
    out.sort_by(|a, b| natural_cmp(&a.file, &b.file));
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn keywords_in_a_sidecar() {
        let x = super::set_keywords(None, &["Kart".into(), "Halloween 100".into(), "kart".into()], &[]);
        assert_eq!(super::read_keywords(&x), vec!["Kart", "Halloween 100"]);
        let with_rating = super::set_rating(Some(&x), 4);
        let y = super::set_keywords(Some(&with_rating), &["Race & Pit".into()], &["KART".into()]);
        assert_eq!(super::read_keywords(&y), vec!["Halloween 100", "Race & Pit"]);
        assert_eq!(super::read_rating(&y), Some(4));
        assert!(y.contains("Race &amp; Pit"));
        let none = super::set_keywords(Some(&y), &[], &["halloween 100".into(), "race & pit".into()]);
        assert!(!none.contains("dc:subject"));
        assert_eq!(super::read_rating(&none), Some(4));
    }

    #[test]
    fn nikon_z_focus_area() {
        // AFInfo2 of a Z 7II NEF in Wide (L): the area's centre and size in an 8256 x 5504 frame.
        let mut b = vec![0u8; 60];
        b[0..4].copy_from_slice(b"0301");
        b[4] = 2;
        b[5] = 0xc4;
        for (i, v) in [8256u16, 5504, 4128, 2752, 2244, 1503].iter().enumerate() {
            b[0x2a + i * 2..0x2c + i * 2].copy_from_slice(&v.to_le_bytes());
        }
        let f = super::nikon_focus(&b, true).unwrap();
        assert_eq!(f.mode.as_deref(), Some("Wide (L)"));
        let a = &f.boxes[0];
        assert!((a.x - (4128.0 - 1122.0) / 8256.0).abs() < 1e-4 && (a.w - 2244.0 / 8256.0).abs() < 1e-4);
        assert!((a.y + a.h / 2.0 - 0.5).abs() < 1e-4);
        // An older body outside live view writes no area.
        let mut old = b.clone();
        old[0..4].copy_from_slice(b"0100");
        old[4] = 0;
        assert_eq!(super::nikon_focus(&old, true), None);
    }

    #[test]
    fn canon_focus_points() {
        // Three points; the second is in focus. y goes up from the middle.
        let n = 3u16;
        let mut w: Vec<u16> = vec![0, 2, n, n, 6000, 4000, 6000, 4000];
        w.extend([250, 250, 250]); // widths
        w.extend([250, 250, 250]); // heights
        w.extend([0, (-1089i16) as u16, 500]); // x
        w.extend([0, 349, 0]); // y
        w.push(0b010); // in focus
        w.push(0b111); // selected
        let b: Vec<u8> = w.iter().flat_map(|v| v.to_le_bytes()).collect();
        let f = super::canon_focus(&b, true).unwrap();
        assert_eq!(f.mode.as_deref(), Some("Single point"));
        assert_eq!(f.boxes.len(), 1);
        let p = &f.boxes[0];
        assert!(p.hit);
        assert!(((p.x + p.w / 2.0) * 6000.0 - (3000.0 - 1089.0)).abs() < 0.5);
        assert!(((p.y + p.h / 2.0) * 4000.0 - (2000.0 - 349.0)).abs() < 0.5);
        // None in focus: the picked ones show, dimmed.
        let mut none = b.clone();
        let at = (8 + 4 * 3) * 2;
        none[at] = 0;
        let f = super::canon_focus(&none, true).unwrap();
        assert_eq!(f.boxes.len(), 3);
        assert!(f.boxes.iter().all(|b| !b.hit));
    }

    /// FLIGHTROOM_FOCUS=<a NEF or CR2> cargo test photolib::tests::focus_of_a_real_file -- --nocapture
    #[test]
    fn focus_of_a_real_file() {
        let Ok(p) = std::env::var("FLIGHTROOM_FOCUS") else { return };
        let src = super::FileSource::open(std::path::Path::new(&p)).unwrap();
        println!("{:?}", super::read_photo_info(&src, &super::ext_of(&p)).focus);
    }

    use super::*;

    const LR_SIDECAR: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0-c000">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   xmp:Rating="2"
   crs:Exposure2012="+0.35">
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    #[test]
    fn creates_a_sidecar_lightroom_can_read() {
        let x = set_rating(None, 4);
        assert_eq!(read_rating(&x), Some(4));
        assert!(x.contains("xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\""));
    }

    #[test]
    fn changes_only_the_rating_in_an_existing_sidecar() {
        let x = set_rating(Some(LR_SIDECAR), 5);
        assert_eq!(read_rating(&x), Some(5));
        assert_eq!(x.replace("xmp:Rating=\"5\"", "xmp:Rating=\"2\""), LR_SIDECAR);
    }

    #[test]
    fn adds_a_rating_to_a_sidecar_that_has_none() {
        let no_rating = LR_SIDECAR
            .replace("\n   xmp:Rating=\"2\"", "")
            .replace("\n    xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"", "");
        let x = set_rating(Some(&no_rating), 3);
        assert_eq!(read_rating(&x), Some(3));
        assert!(x.contains("crs:Exposure2012=\"+0.35\""));
        assert!(x.contains("xmlns:xmp="));
    }

    #[test]
    fn element_form_and_microsoft_ratings() {
        let elem = "<rdf:Description><xmp:Rating>1</xmp:Rating><MicrosoftPhoto:Rating>99</MicrosoftPhoto:Rating></rdf:Description>";
        assert_eq!(read_rating(elem), Some(1));
        assert_eq!(read_rating(&set_rating(Some(elem), 0)), Some(0));
        assert_eq!(read_rating("<x MicrosoftPhoto:Rating=\"75\"/>"), None);
        assert_eq!(read_rating("<x xmp:Rating=\"-1\"/>"), Some(-1));
    }

    const JPEG: [u8; 25] = [0xff, 0xd8, 0xff, 0xe0, 0, 6, 0x4a, 0x46, 0x49, 0x46, 0xff, 0xc0, 0, 11, 8, 0, 200, 1, 44, 1, 1, 0x11, 0, 0xff, 0xd9];

    /// A little-endian TIFF whose IFD0 points at a JPEG `claimed` bytes long (`real` of them in the file).
    fn tiff_with_jpeg(offset: u32, claimed: u32, real: usize) -> Vec<u8> {
        let mut t = b"II*\0".to_vec();
        t.extend(8u32.to_le_bytes());
        t.extend(2u16.to_le_bytes());
        for (tag, v) in [(0x201u16, offset), (0x202, claimed)] {
            t.extend(tag.to_le_bytes());
            t.extend(4u16.to_le_bytes());
            t.extend(1u32.to_le_bytes());
            t.extend(v.to_le_bytes());
        }
        t.extend(0u32.to_le_bytes());
        t.resize(offset as usize, 0);
        t.extend(JPEG);
        t.resize(offset as usize + real, 0);
        t
    }

    #[test]
    fn previews_must_lie_inside_the_file() {
        let ok = tiff_with_jpeg(64, 5000, 5000);
        let p = read_photo_info(&ok[..], ".nef").preview.unwrap();
        assert_eq!((p.offset, p.length, p.width), (64, Some(5000), 300));
        // Claims 4 GB, or runs past the end: no preview rather than a huge read.
        assert!(read_photo_info(&tiff_with_jpeg(64, u32::MAX, 5000)[..], ".nef").preview.is_none());
        assert!(read_photo_info(&tiff_with_jpeg(64, 5001, 5000)[..], ".nef").preview.is_none());
        // The same through a file, whose reads never reserve memory past its end
        // and give the same bytes from the part kept in memory and from the disk.
        let path = std::env::temp_dir().join(format!("flightroom-test-preview-{}.nef", std::process::id()));
        let mut bytes = tiff_with_jpeg(64, u32::MAX, 5000);
        bytes.extend((0..HEADER_BYTES).map(|i| (i % 253) as u8));
        std::fs::write(&path, &bytes).unwrap();
        let f = FileSource::open(&path).unwrap();
        assert!(read_photo_info(&f, ".nef").preview.is_none());
        assert_eq!(f.get(64, usize::MAX).len(), bytes.len() - 64);
        assert!(f.get(u64::MAX, 10).is_empty());
        for (at, n) in [(0, 10), (HEADER_BYTES - 5, 10), (HEADER_BYTES, 7), (bytes.len() - 3, 9)] {
            assert_eq!(f.get(at as u64, n), bytes.get(at..(at + n).min(bytes.len())).unwrap(), "{at} {n}");
        }
        drop(f);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn xmp_it_cant_read_is_never_replaced() {
        assert_eq!(xmp_text(b" \n".to_vec()), Ok(None));
        assert!(xmp_text(LR_SIDECAR.as_bytes().to_vec()).unwrap().is_some());
        assert!(xmp_text(vec![0xff, 0xfe, b'<', 0]).is_err());
        assert!(xmp_text(b"<x:xmpmeta/>".to_vec()).is_err());
        // A JPEG whose XMP isn't UTF-8 keeps it: rating it is refused.
        let mut body = XMP_SIG.to_vec();
        body.extend([0xc3, 0x28, b'<']);
        let mut j = JPEG[..2].to_vec();
        j.extend([0xff, 0xe1]);
        j.extend(((body.len() + 2) as u16).to_be_bytes());
        j.extend(&body);
        j.extend(&JPEG[2..]);
        assert!(set_jpeg_rating(&j, 3).is_err());
    }

    fn utf16(text: &str, big_endian: bool, bom: bool) -> Vec<u8> {
        xmp_file_bytes(text, XmpEncoding::Utf16 { big_endian, bom })
    }

    #[test]
    fn utf16_sidecars_are_read_and_written_back_the_same_way() {
        let text = format!("<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n{}", new_xmp(2).replace("xmp:Rating", "xmp:Label=\"Caf\u{e9} \u{1f3ce}\"\n   xmp:Rating"));
        for (big_endian, bom) in [(false, true), (true, true), (false, false), (true, false)] {
            let enc = XmpEncoding::Utf16 { big_endian, bom };
            let bytes = utf16(&text, big_endian, bom);
            let (got, got_enc) = xmp_file_text(bytes.clone()).unwrap().unwrap();
            assert_eq!((got.as_str(), got_enc), (text.as_str(), enc));
            assert_eq!(read_rating(&got), Some(2));
            // Rated: still UTF-16 the same way round, so its encoding declaration stays true.
            let out = xmp_file_bytes(&set_rating(Some(&got), 5), enc);
            assert_eq!(out[..4], bytes[..4]);
            let (back, _) = xmp_file_text(out).unwrap().unwrap();
            assert_eq!(read_rating(&back), Some(5));
            assert!(back.contains("encoding=\"UTF-16\"") && back.contains("Caf\u{e9} \u{1f3ce}"));
        }
        assert_eq!(xmp_file_text(LR_SIDECAR.as_bytes().to_vec()).unwrap().unwrap().1, XmpEncoding::Utf8);
        assert_eq!(xmp_file_text(utf16(" \n", false, true)), Ok(None));
    }

    #[test]
    fn broken_utf16_is_refused() {
        let good = utf16(LR_SIDECAR, false, true);
        // An odd number of bytes, a lone surrogate, or no rdf:Description.
        let mut odd = good.clone();
        odd.push(b'x');
        let mut lone = good.clone();
        lone.extend(0xd800u16.to_le_bytes());
        for bad in [odd, lone, utf16("<x:xmpmeta/>", true, true), vec![0xff, 0xfe, 0, 0, b'<', 0, 0, 0]] {
            assert!(xmp_file_text(bad).is_err());
        }
        // UTF-16 never goes inside a JPEG.
        assert!(xmp_text(good).is_err());
    }

    #[test]
    fn reads_jpeg_size() {
        assert_eq!(jpeg_size(&JPEG), Some((300, 200)));
    }

    #[test]
    fn writes_and_rewrites_the_rating_inside_a_jpeg() {
        let once = set_jpeg_rating(&JPEG, 3).unwrap();
        let twice = set_jpeg_rating(&once, 5).unwrap();
        let info = read_photo_info(&twice[..], ".jpg");
        assert_eq!(info.file_rating, Some(5));
        assert_eq!(info.preview.map(|p| (p.width, p.height)), Some((300, 200)));
        assert_eq!(twice.len(), once.len());
        assert_eq!(&twice[twice.len() - 14..], &JPEG[JPEG.len() - 14..]); // image data untouched
    }

    #[test]
    fn pairs_raw_and_jpeg_and_sorts_like_explorer() {
        let names: Vec<String> = ["DSC_10.NEF", "DSC_9.NEF", "DSC_9.JPG", "DSC_9.xmp", "solo.jpg", "clip.MP4", "notes.txt"]
            .iter().map(|s| s.to_string()).collect();
        let photos = group_photos(&names);
        let files: Vec<&str> = photos.iter().map(|p| p.file.as_str()).collect();
        assert_eq!(files, ["DSC_9.NEF", "DSC_10.NEF", "solo.jpg"]);
        assert_eq!(photos[0].raw.as_deref(), Some("DSC_9.NEF"));
        assert_eq!(photos[0].jpeg.as_deref(), Some("DSC_9.JPG"));
        assert_eq!(photos[0].sidecar.as_deref(), Some("DSC_9.xmp"));
        assert!(!photos[0].rating_in_file);
        assert!(photos[2].rating_in_file);
    }

    #[test]
    fn strips_exif() {
        let mut j = vec![0xff, 0xd8, 0xff, 0xe1, 0, 8];
        j.extend_from_slice(b"Exif\0\0");
        j.extend_from_slice(&JPEG[2..]);
        let s = strip_exif(j);
        assert_eq!(s, JPEG.to_vec());
    }
}

#[cfg(test)]
mod real_file {
    /// FLIGHTROOM_NEF=<file> cargo test -- --ignored --nocapture
    #[test]
    #[ignore]
    fn reads_a_real_file() {
        let p = std::env::var("FLIGHTROOM_NEF").expect("set FLIGHTROOM_NEF");
        let f = super::FileSource::open(std::path::Path::new(&p)).unwrap();
        let info = super::read_photo_info(&f, &super::ext_of(&p));
        println!("{} preview {:?} thumb {:?}", serde_json::to_string(&info).unwrap(), info.preview, info.thumb);
        assert!(info.preview.is_some() && info.thumb.is_some());
    }
}

#[cfg(test)]
mod containers {
    use super::*;

    fn bmff(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(kind);
        b.extend(body);
        b
    }
    fn tiny_jpeg(w: u16, h: u16) -> Vec<u8> {
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 80).encode(&vec![128u8; w as usize * h as usize * 3], w, h, jpeg_encoder::ColorType::Rgb).unwrap();
        out
    }
    /// A TIFF with one IFD of (tag, type, values) entries; ASCII values go after it.
    fn tiny_tiff(entries: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
        let mut t = b"II*\0".to_vec();
        t.extend(8u32.to_le_bytes());
        t.extend((entries.len() as u16).to_le_bytes());
        let mut data_at = 8 + 2 + entries.len() * 12 + 4;
        let mut data: Vec<u8> = Vec::new();
        for (tag, typ, v) in entries {
            t.extend(tag.to_le_bytes());
            t.extend(typ.to_le_bytes());
            let n = if *typ == 2 { v.len() } else { v.len() / 2 };
            t.extend((n as u32).to_le_bytes());
            if v.len() <= 4 {
                let mut x = v.clone();
                x.resize(4, 0);
                t.extend(x);
            } else {
                t.extend((data_at as u32).to_le_bytes());
                data.extend(v);
                data_at += v.len();
            }
        }
        t.extend(0u32.to_le_bytes());
        t.extend(data);
        t
    }

    #[test]
    fn reads_a_canon_cr3() {
        let cmt1 = tiny_tiff(&[(0x10f, 2, b"Canon\0".to_vec()), (0x110, 2, b"Canon EOS R6\0".to_vec()), (0x112, 3, 6u16.to_le_bytes().to_vec())]);
        let cmt2 = tiny_tiff(&[(0x8827, 3, 3200u16.to_le_bytes().to_vec())]);
        let mut meta = CANON_META.to_vec();
        meta.extend(bmff(b"CMT1", &cmt1));
        meta.extend(bmff(b"CMT2", &cmt2));
        let (full, small) = (tiny_jpeg(600, 400), tiny_jpeg(162, 108));
        let mut prvw = vec![0u8; 16];
        prvw.extend(&small);
        let mut preview = CANON_PREVIEW.to_vec();
        preview.extend([0u8; 8]);
        preview.extend(bmff(b"PRVW", &prvw));
        let ftyp = bmff(b"ftyp", b"crx \0\0\0\x01crx isom");
        let preview = bmff(b"uuid", &preview);
        // The track's sample lies in mdat, after everything before it.
        let trak_for = |at: u64| {
            let mut stsz = vec![0u8; 4];
            stsz.extend((full.len() as u32).to_be_bytes());
            stsz.extend(1u32.to_be_bytes());
            let mut co64 = vec![0u8; 4];
            co64.extend(1u32.to_be_bytes());
            co64.extend(at.to_be_bytes());
            let stbl = bmff(b"stbl", &[bmff(b"stsz", &stsz), bmff(b"co64", &co64)].concat());
            bmff(b"trak", &bmff(b"mdia", &bmff(b"minf", &stbl)))
        };
        let moov_len = bmff(b"moov", &[bmff(b"uuid", &meta), trak_for(0)].concat()).len();
        let at = (ftyp.len() + moov_len + preview.len() + 8) as u64;
        let moov = bmff(b"moov", &[bmff(b"uuid", &meta), trak_for(at)].concat());
        let file = [ftyp, moov, preview, bmff(b"mdat", &full)].concat();
        let info = read_photo_info(&file[..], ".cr3");
        assert_eq!(info.make.as_deref(), Some("Canon"));
        assert_eq!(info.model.as_deref(), Some("Canon EOS R6"));
        assert_eq!(info.orientation, 6);
        assert_eq!(info.iso, Some(3200.0));
        let (p, t) = (info.preview.unwrap(), info.thumb);
        assert_eq!((p.offset, p.width, p.height), (at, 600, 400));
        assert_eq!(t, None, "the 162 px preview is too small for a thumbnail");
    }

    #[test]
    fn reads_png_and_webp_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = 13u32.to_be_bytes().to_vec();
        ihdr.extend(b"IHDR");
        ihdr.extend(640u32.to_be_bytes());
        ihdr.extend(480u32.to_be_bytes());
        ihdr.extend([8, 2, 0, 0, 0, 0, 0, 0, 0]);
        png.extend(ihdr);
        let info = read_photo_info(&png[..], ".png");
        assert_eq!(info.decoded, Some((640, 480)));
        assert!(info.preview.is_none());

        let mut webp = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
        webp.extend(10u32.to_le_bytes());
        webp.extend([0u8; 4]);
        webp.extend(&(1999u32).to_le_bytes()[..3]);
        webp.extend(&(999u32).to_le_bytes()[..3]);
        let info = read_photo_info(&webp[..], ".webp");
        assert_eq!(info.decoded, Some((2000, 1000)));
    }

    #[test]
    fn groups_heif_and_other_pictures() {
        let names: Vec<String> = ["IMG_1.CR3", "IMG_1.HIF", "IMG_2.HEIC", "IMG_3.JPG", "IMG_3.heic", "IMG_3.heic.xmp", "scan.tif", "IMG_4.HIF", "IMG_4.JPG", "IMG_4.CR3"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let g = group_photos(&names);
        let files: Vec<&str> = g.iter().map(|g| g.file.as_str()).collect();
        assert_eq!(files, ["IMG_1.CR3", "IMG_2.HEIC", "IMG_3.heic", "IMG_3.JPG", "IMG_4.CR3", "IMG_4.HIF", "scan.tif"]);
        assert_eq!(g[0].jpeg.as_deref(), Some("IMG_1.HIF"));
        assert!(!g[1].rating_in_file && g[1].own_sidecar.is_none());
        // IMG_3: the JPEG keeps its stars inside; the HEIC beside it gets a sidecar of its own.
        assert_eq!((g[2].sidecar.as_deref(), g[2].own_sidecar.as_deref()), (Some("IMG_3.heic.xmp"), Some("IMG_3.heic.xmp")));
        assert!(g[3].rating_in_file);
        // A RAW takes the JPEG as its other half before a HIF.
        assert_eq!(g[4].jpeg.as_deref(), Some("IMG_4.JPG"));
        assert_eq!(g[5].sidecar, None);
    }

    #[test]
    fn adds_crs_to_a_rating_only_sidecar() {
        let mut d = crate::xmp::Doc::new(&new_xmp(3));
        d.set_attr("crs", "Exposure2012", "+0.50", crate::xmp::CRS_NS);
        d.set_seq("crs", "ToneCurvePV2012", &["0, 0".into(), "255, 255".into()], crate::xmp::CRS_NS);
        assert!(d.text.contains("xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\""));
        assert_eq!(read_rating(&d.text), Some(3));
        assert_eq!(d.get("crs", "Exposure2012").as_deref(), Some("+0.50"));
        assert!(d.text.contains("</rdf:Description>"));
        assert_eq!(d.get_seq("crs", "ToneCurvePV2012").unwrap().len(), 2);
    }
}
