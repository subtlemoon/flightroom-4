//! Type, shape and placed-picture layers (3.x src/develop/raster.js), drawn on
//! the processor at the size they're shown, then handed to the graphics card
//! (compose.rs). 3.x draws them with the browser's canvas; here the fonts are
//! read straight from the system's font files and drawn with tiny-skia.
//! Positions and sizes are fractions as everywhere in Retouch: a text's size is
//! its height as a fraction of the photo's long edge.

use crate::retouch::{n0, num, nums, st, truthy};
use base64::Engine;
use serde_json::Value;
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform};

pub const FONTS: [&str; 27] = [
    "Arial", "Arial Black", "Bahnschrift", "Calibri", "Cambria", "Candara", "Comic Sans MS", "Consolas", "Constantia", "Corbel",
    "Courier New", "Franklin Gothic Medium", "Gabriola", "Garamond", "Georgia", "Impact", "Ink Free", "Lucida Console",
    "Palatino Linotype", "Segoe Print", "Segoe Script", "Segoe UI", "Sitka Text", "Tahoma", "Times New Roman", "Trebuchet MS", "Verdana",
];

// --- fonts ---------------------------------------------------------------------------

fn db() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        // "sans-serif" as Windows has it (Arial), else whatever this system has.
        for fam in ["Arial", "Liberation Sans", "DejaVu Sans", "FreeSans", "Inter"] {
            if db.faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(fam))) {
                db.set_sans_serif_family(fam);
                break;
            }
        }
        db
    })
}

/// A font file's data and the face in it.
struct Font {
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    index: u32,
    /// Bold or italic asked for but the family has none: drawn thicker or slanted.
    fake_bold: bool,
    fake_italic: bool,
}

impl Font {
    fn face(&self) -> Option<ttf_parser::Face<'_>> {
        ttf_parser::Face::parse((*self.data).as_ref(), self.index).ok()
    }
}

fn font_for(family: &str, bold: bool, italic: bool) -> Option<Font> {
    let db = db();
    let families = [fontdb::Family::Name(family), fontdb::Family::SansSerif];
    let q = fontdb::Query { families: &families, weight: if bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL }, stretch: fontdb::Stretch::Normal, style: if italic { fontdb::Style::Italic } else { fontdb::Style::Normal } };
    let id = db.query(&q)?;
    let info = db.face(id)?;
    let (data, index) = db.with_face_data(id, |d, i| (Arc::new(d.to_vec()) as Arc<dyn AsRef<[u8]> + Send + Sync>, i))?;
    Some(Font { data, index, fake_bold: bold && info.weight.0 < 600, fake_italic: italic && info.style == fontdb::Style::Normal })
}

/// Fonts are read once per family and style.
fn font(family: &str, bold: bool, italic: bool) -> Option<Arc<Font>> {
    static CACHE: OnceLock<Mutex<Vec<((String, bool, bool), Arc<Font>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let key = (family.to_string(), bold, italic);
    if let Some((_, f)) = cache.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return Some(f.clone());
    }
    let f = Arc::new(font_for(family, bold, italic)?);
    cache.lock().unwrap().push((key, f.clone()));
    Some(f)
}

/// The sans-serif font, for letters a chosen font doesn't have.
fn fallback() -> Option<Arc<Font>> {
    font("sans-serif", false, false)
}

struct Glyph {
    font: Arc<Font>,
    id: ttf_parser::GlyphId,
    /// advance and offset in px (tracking not included)
    adv: f64,
    dx: f64,
    dy: f64,
}

/// One font's glyphs for `s` (HarfBuzz's shaping, as Chrome's: kerning, ligatures); None where it has no glyph.
fn shape_with(s: &str, f: &Arc<Font>, px: f64) -> Vec<Option<Glyph>> {
    let Some(face) = rustybuzz::Face::from_slice((*f.data).as_ref(), f.index) else { return s.chars().map(|_| None).collect() };
    let k = px / face.units_per_em() as f64;
    let mut buf = rustybuzz::UnicodeBuffer::new();
    buf.push_str(s);
    let out = rustybuzz::shape(&face, &[], buf);
    out.glyph_infos()
        .iter()
        .zip(out.glyph_positions())
        .map(|(i, p)| {
            (i.glyph_id != 0).then(|| Glyph { font: f.clone(), id: ttf_parser::GlyphId(i.glyph_id as u16), adv: p.x_advance as f64 * k, dx: p.x_offset as f64 * k, dy: p.y_offset as f64 * k })
        })
        .collect()
}

fn shape_line(s: &str, f: &Arc<Font>, px: f64) -> Vec<Glyph> {
    let main = shape_with(s, f, px);
    if main.iter().all(|g| g.is_some()) {
        return main.into_iter().flatten().collect();
    }
    // Letters the font doesn't have: from the sans-serif font, one by one.
    let fb = fallback();
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, g) in main.into_iter().enumerate() {
        match g {
            Some(g) => out.push(g),
            None => {
                if let (Some(fb), Some(c)) = (&fb, chars.get(i)) {
                    out.extend(shape_with(&c.to_string(), fb, px).into_iter().flatten());
                }
            }
        }
    }
    out
}

/// Where a text's lines go, in oriented px (raster.js textLayout).
pub struct TextLayout {
    pub lines: Vec<(String, f64, f64)>, // text, x, width
    pub lh: f64,
    pub px: f64,
    pub bx: [f64; 4],
}

fn font_of(t: &Value) -> Option<Arc<Font>> {
    font(t["font"].as_str().unwrap_or("Arial"), truthy(t, "bold"), truthy(t, "italic"))
}

pub fn text_layout(t: &Value, ow: f64, oh: f64) -> TextLayout {
    let l = ow.max(oh);
    let px = 1f64.max(n0(t, "size") * l);
    let track = n0(t, "tracking") / 1000.0;
    let lh = px * { let v = n0(t, "leading"); if v == 0.0 { 1.2 } else { v } };
    let text = match &t["text"] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    };
    let f = font_of(t);
    let lines: Vec<(String, f64)> = text
        .split('\n')
        .map(|s| {
            let adv: f64 = f.as_ref().map_or(0.0, |f| shape_line(s, f, 100.0).iter().map(|g| g.adv).sum());
            let n = s.chars().count();
            let w = (adv + track * 100.0 * (n.max(1) - 1) as f64) * (px / 100.0);
            (s.to_string(), w)
        })
        .collect();
    let w = lines.iter().map(|l| l.1).fold(1f64, f64::max);
    let (ax, ay) = (n0(t, "x") * ow, n0(t, "y") * oh);
    let align = st(t, "align");
    let left = match align {
        "center" => ax - w / 2.0,
        "right" => ax - w,
        _ => ax,
    };
    let n = lines.len() as f64;
    let lines = lines
        .into_iter()
        .map(|(s, lw)| {
            let x = match align {
                "center" => ax - lw / 2.0,
                "right" => ax - lw,
                _ => ax,
            };
            (s, x, lw)
        })
        .collect();
    TextLayout { lines, lh, px, bx: [left, ay, left + w, ay + lh * n] }
}

struct Outline<'a>(&'a mut PathBuilder, f64, f64, f64, f64); // builder, scale, x, baseline, slant

impl ttf_parser::OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (px, py) = self.at(x, y);
        self.0.move_to(px, py);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (px, py) = self.at(x, y);
        self.0.line_to(px, py);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b) = self.at(x1, y1);
        let (c, d) = self.at(x, y);
        self.0.quad_to(a, b, c, d);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b) = self.at(x1, y1);
        let (c, d) = self.at(x2, y2);
        let (e, f) = self.at(x, y);
        self.0.cubic_to(a, b, c, d, e, f);
    }
    fn close(&mut self) {
        self.0.close();
    }
}
impl Outline<'_> {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let (fx, fy) = (x as f64 * self.1, y as f64 * self.1);
        ((self.2 + fx + fy * self.4) as f32, (self.3 - fy) as f32)
    }
}

// --- placed pictures -------------------------------------------------------------------

/// The Photoshop document whose own layers "psd:<layer>" pictures are (the photo open in Develop).
static DOCUMENT: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// Sets the Photoshop document "psd:<layer>" pictures come from.
pub fn set_document(path: Option<std::path::PathBuf>) {
    *DOCUMENT.lock().unwrap() = path;
}

/// The Photoshop document "psd:<layer>" pictures come from now.
pub fn document() -> Option<std::path::PathBuf> {
    DOCUMENT.lock().unwrap().clone()
}

/// Whether this computer has the font family (else another one is drawn).
pub fn has_font(family: &str) -> bool {
    family.is_empty() || db().faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(family)))
}

/// A Photoshop document's layer as straight RGBA: the copy Flightroom kept in the
/// document when it saved it, else the layer's own pixels.
pub fn psd_layer_rgba(path: &std::path::Path, src: &str) -> Option<(u32, u32, Vec<u8>)> {
    let bytes = std::fs::read(path).ok()?;
    let doc = flightroom_core::psd::Doc::parse(&bytes).ok()?;
    if let Some(png) = flightroom_core::psdwrite::asset(&doc, src) {
        let img = image::load_from_memory(png).ok()?.to_rgba8();
        let (w, h) = img.dimensions();
        return Some((w, h, img.into_raw()));
    }
    let l = doc.layers.get(src.strip_prefix("psd:")?.parse::<usize>().ok()?)?;
    let (w, h, rgba) = doc.layer_rgba(l).ok()?;
    (w > 0 && h > 0).then_some((w as u32, h as u32, rgba))
}

// --- placed pictures kept as files ---------------------------------------------------------
//
// A picture placed in Retouch (File > Place Embedded, a photo dragged from the
// filmstrip, a file dropped on the window) is kept once as a file named by its
// contents, and the layer only names it ("asset:<hash>.<ext>"), so undo steps and
// saved settings stay small. A Retouch document also keeps a copy inside itself
// (psdsave), read back when this computer hasn't got the file.

static ASSET_DIR: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// Where placed pictures are kept (the app's data folder).
pub fn set_asset_dir(dir: std::path::PathBuf) {
    *ASSET_DIR.lock().unwrap() = Some(dir);
}

fn asset_path(src: &str) -> Option<std::path::PathBuf> {
    let name = src.strip_prefix("asset:")?;
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
        return None;
    }
    Some(ASSET_DIR.lock().unwrap().clone()?.join(name))
}

/// Keeps an encoded picture (`ext`: "jpg" or "png") and gives the name a layer uses for it.
pub fn add_asset(bytes: &[u8], ext: &str) -> Result<String, String> {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(bytes);
    let hex: String = hash[..12].iter().map(|b| format!("{b:02x}")).collect();
    let src = format!("asset:{hex}.{ext}");
    let path = asset_path(&src).ok_or("No folder for placed pictures")?;
    if !path.exists() {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("part");
        std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())?;
    }
    Ok(src)
}

/// A placed picture's file as it was kept: from the data folder, else from the
/// Retouch document that carries a copy.
pub fn asset_bytes(src: &str) -> Option<Vec<u8>> {
    if let Some(b) = asset_path(src).and_then(|p| std::fs::read(p).ok()) {
        return Some(b);
    }
    let doc = DOCUMENT.lock().unwrap().clone()?;
    let bytes = std::fs::read(&doc).ok()?;
    let d = flightroom_core::psd::Doc::parse(&bytes).ok()?;
    let found = flightroom_core::psdwrite::assets(&d).into_iter().find(|(k, _)| k == src).map(|(_, b)| b.to_vec())?;
    // Kept for next time (the document may be closed then).
    if let Some(p) = asset_path(src) {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, &found);
    }
    Some(found)
}

/// A placed picture's pixels (premultiplied RGBA), decoded once and kept while in use.
fn placed(src: &str) -> Option<Arc<Pixmap>> {
    static CACHE: OnceLock<Mutex<Vec<(String, Arc<Pixmap>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let doc = if src.starts_with("psd:") { DOCUMENT.lock().unwrap().clone() } else { None };
    let key = match &doc {
        Some(p) => {
            let stamp = std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()));
            format!("{}|{stamp:?}|{src}", p.display())
        }
        None => format!("{}|{}", src.len(), &src[src.len().saturating_sub(120)..]),
    };
    {
        let mut c = cache.lock().unwrap();
        if let Some(i) = c.iter().position(|(k, _)| *k == key) {
            let hit = c.remove(i);
            let p = hit.1.clone();
            c.push(hit);
            return Some(p);
        }
    }
    let (w, h, rgba) = if let Some(path) = &doc {
        psd_layer_rgba(path, src)?
    } else if src.starts_with("asset:") {
        let img = image::load_from_memory(&asset_bytes(src)?).ok()?.to_rgba8();
        let (w, h) = img.dimensions();
        (w, h, img.into_raw())
    } else {
        let b64 = src.strip_prefix("data:")?.split_once(";base64,")?.1;
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
        let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
        let (w, h) = img.dimensions();
        (w, h, img.into_raw())
    };
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    for (o, p) in pm.data_mut().chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        let a = p[3] as u32;
        o.copy_from_slice(&[((p[0] as u32 * a + 127) / 255) as u8, ((p[1] as u32 * a + 127) / 255) as u8, ((p[2] as u32 * a + 127) / 255) as u8, p[3]]);
    }
    let p = Arc::new(pm);
    let mut c = cache.lock().unwrap();
    c.push((key, p.clone()));
    while c.len() > 24 {
        c.remove(0);
    }
    Some(p)
}

/// A placed picture made small (at most `edge` px a side), as plain RGBA, for the Layers panel.
pub fn thumbnail(src: &str, edge: u32) -> Option<(u32, u32, Vec<u8>)> {
    let p = placed(src)?;
    let k = (edge as f64 / p.width().max(p.height()) as f64).min(1.0);
    let (w, h) = (((p.width() as f64 * k).round() as u32).max(1), ((p.height() as f64 * k).round() as u32).max(1));
    let small = shrink(&p, w, h);
    let data = small.data().chunks_exact(4).flat_map(|c| {
        let a = c[3] as u32;
        let un = |v: u8| if a == 0 { 0 } else { ((v as u32 * 255 + a / 2) / a).min(255) as u8 };
        [un(c[0]), un(c[1]), un(c[2]), c[3]]
    }).collect();
    Some((w, h, data))
}

/// A placed picture as plain (not premultiplied) RGBA, as a Pattern Overlay reads it.
pub fn picture_rgba(src: &str) -> Option<(u32, u32, Vec<u8>)> {
    let p = placed(src)?;
    let data = p.data().chunks_exact(4).flat_map(|c| {
        let a = c[3] as u32;
        let un = |v: u8| if a == 0 { 0 } else { ((v as u32 * 255 + a / 2) / a).min(255) as u8 };
        [un(c[0]), un(c[1]), un(c[2]), c[3]]
    }).collect();
    Some((p.width(), p.height(), data))
}

// --- drawing ---------------------------------------------------------------------------

pub fn rgb(c: &[f64]) -> tiny_skia::Color {
    let b = |i: usize| (c.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
    tiny_skia::Color::from_rgba8(b(0), b(1), b(2), 255)
}

fn paint(c: &[f64]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(rgb(c));
    p.anti_alias = true;
    p
}

/// A shape layer's outline (raster.js shapePath), in oriented px.
pub fn shape_path(sh: &Value, ow: f64, oh: f64) -> Option<tiny_skia::Path> {
    let (sx0, sx1, sy0, sy1) = (n0(sh, "x0"), n0(sh, "x1"), n0(sh, "y0"), n0(sh, "y1"));
    let (x0, y0, x1, y1) = (sx0.min(sx1) * ow, sy0.min(sy1) * oh, sx0.max(sx1) * ow, sy0.max(sy1) * oh);
    let mut pb = PathBuilder::new();
    match st(sh, "kind") {
        "rect" => {
            let r = (n0(sh, "radius") * ow.max(oh)).min((x1 - x0) / 2.0).min((y1 - y0) / 2.0);
            if r > 0.0 {
                // Corners as quarter circles (cubic, as Skia's roundRect).
                let k = 0.5522847498 * r;
                pb.move_to((x0 + r) as f32, y0 as f32);
                pb.line_to((x1 - r) as f32, y0 as f32);
                pb.cubic_to((x1 - r + k) as f32, y0 as f32, x1 as f32, (y0 + r - k) as f32, x1 as f32, (y0 + r) as f32);
                pb.line_to(x1 as f32, (y1 - r) as f32);
                pb.cubic_to(x1 as f32, (y1 - r + k) as f32, (x1 - r + k) as f32, y1 as f32, (x1 - r) as f32, y1 as f32);
                pb.line_to((x0 + r) as f32, y1 as f32);
                pb.cubic_to((x0 + r - k) as f32, y1 as f32, x0 as f32, (y1 - r + k) as f32, x0 as f32, (y1 - r) as f32);
                pb.line_to(x0 as f32, (y0 + r) as f32);
                pb.cubic_to(x0 as f32, (y0 + r - k) as f32, (x0 + r - k) as f32, y0 as f32, (x0 + r) as f32, y0 as f32);
                pb.close();
            } else {
                pb.push_rect(Rect::from_ltrb(x0 as f32, y0 as f32, x1 as f32, y1 as f32)?);
            }
        }
        "ellipse" => pb.push_oval(Rect::from_ltrb(x0 as f32, y0 as f32, x1 as f32, y1 as f32)?),
        "line" => {
            pb.move_to((sx0 * ow) as f32, (sy0 * oh) as f32);
            pb.line_to((sx1 * ow) as f32, (sy1 * oh) as f32);
            return pb.finish();
        }
        kind => {
            let n = if kind == "triangle" { 3 } else { 3f64.max(num(sh, "sides", 5.0)) as usize };
            let star = kind == "polygon" && truthy(sh, "star");
            let (cx, cy, rx, ry) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0, (y1 - y0) / 2.0);
            let m = if star { n * 2 } else { n };
            for i in 0..m {
                let a = -std::f64::consts::FRAC_PI_2 + (i as f64 / m as f64) * std::f64::consts::TAU;
                let f = if star && i % 2 == 1 { 0.5 } else { 1.0 };
                let (x, y) = ((cx + a.cos() * rx * f) as f32, (cy + a.sin() * ry * f) as f32);
                if i == 0 {
                    pb.move_to(x, y);
                } else {
                    pb.line_to(x, y);
                }
            }
        }
    }
    pb.close();
    pb.finish()
}

/// A text, shape or placed-picture layer drawn at `scale` output px per oriented px
/// (at most max_side px a side): premultiplied RGBA (top row first), its size, and
/// where it sits [x, y, w, h] in oriented px. None when there's nothing to draw yet.
pub fn rasterize(l: &Value, ow: f64, oh: f64, scale: f64, max_side: f64) -> Option<(Pixmap, [f64; 4])> {
    let ll = ow.max(oh);
    let mut scale = scale;
    let kind = l["kind"].as_str().unwrap_or("");
    enum What {
        Image(Arc<Pixmap>),
        Text(TextLayout),
        Shape,
    }
    let (bx, what) = match kind {
        "image" => {
            let im = &l["image"];
            let pic = placed(im["src"].as_str()?)?;
            let bx = [n0(im, "x0") * ow, n0(im, "y0") * oh, n0(im, "x1") * ow, n0(im, "y1") * oh];
            // Never drawn bigger than the picture itself.
            scale = scale.min(n0(im, "w") / 1f64.max(bx[2] - bx[0]));
            (bx, What::Image(pic))
        }
        "text" => {
            let lay = text_layout(&l["text"], ow, oh);
            let pad = lay.px * 0.35;
            ([lay.bx[0] - pad, lay.bx[1] - pad, lay.bx[2] + pad, lay.bx[3] + pad], What::Text(lay))
        }
        _ => {
            let sh = &l["shape"];
            let sw = if sh["stroke"].is_object() { n0(&sh["stroke"], "width") * ll } else { 0.0 };
            let (x0, x1, y0, y1) = (n0(sh, "x0"), n0(sh, "x1"), n0(sh, "y0"), n0(sh, "y1"));
            ([x0.min(x1) * ow - sw - 2.0, y0.min(y1) * oh - sw - 2.0, x0.max(x1) * ow + sw + 2.0, y0.max(y1) * oh + sw + 2.0], What::Shape)
        }
    };
    let (bw, bh) = (bx[2] - bx[0], bx[3] - bx[1]);
    let k = scale.min(max_side / bw.max(bh).max(1.0));
    let (w, h) = (1f64.max((bw * k).ceil()) as u32, 1f64.max((bh * k).ceil()) as u32);
    let mut pm = Pixmap::new(w, h)?;
    let ts = Transform::from_row(k as f32, 0.0, 0.0, k as f32, (-bx[0] * k) as f32, (-bx[1] * k) as f32);
    match what {
        What::Image(pic) => {
            let (dw, dh) = (((bx[2] - bx[0]) * k).max(1.0), ((bx[3] - bx[1]) * k).max(1.0));
            // Shrunk smoothly first when it's drawn much smaller than it is.
            let src: Arc<Pixmap> = if (pic.width() as f64) > dw * 1.5 || (pic.height() as f64) > dh * 1.5 { Arc::new(shrink(&pic, dw.ceil() as u32, dh.ceil() as u32)) } else { pic };
            let place = Transform::from_row(((bx[2] - bx[0]) / src.width() as f64) as f32, 0.0, 0.0, ((bx[3] - bx[1]) / src.height() as f64) as f32, bx[0] as f32, bx[1] as f32);
            pm.draw_pixmap(0, 0, src.as_ref().as_ref(), &PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() }, ts.pre_concat(place), None);
        }
        What::Text(lay) => draw_text(&mut pm, &l["text"], &lay, ts),
        What::Shape => {
            let sh = &l["shape"];
            if let Some(path) = shape_path(sh, ow, oh) {
                let line = st(sh, "kind") == "line";
                if sh["fill"].is_array() && !line {
                    pm.fill_path(&path, &paint(&nums(sh, "fill", &[1.0; 3])), FillRule::Winding, ts, None);
                }
                if sh["stroke"].is_object() || line {
                    let c = if sh["stroke"]["color"].is_array() { nums(&sh["stroke"], "color", &[1.0; 3]) } else { nums(sh, "fill", &[1.0; 3]) };
                    let sw = if sh["stroke"].is_object() { n0(&sh["stroke"], "width") * ll } else { num(sh, "weight", 0.004) * ll };
                    let s = Stroke { width: 0.5f64.max(sw) as f32, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
                    pm.stroke_path(&path, &paint(&c), &s, ts, None);
                }
            }
        }
    }
    Some((pm, [bx[0], bx[1], w as f64 / k, h as f64 / k]))
}

fn shrink(p: &Pixmap, w: u32, h: u32) -> Pixmap {
    let img = image::RgbaImage::from_raw(p.width(), p.height(), p.data().to_vec()).unwrap();
    let out = image::imageops::resize(&img, w.max(1), h.max(1), image::imageops::FilterType::Triangle);
    let mut pm = Pixmap::new(w.max(1), h.max(1)).unwrap();
    pm.data_mut().copy_from_slice(out.as_raw());
    pm
}

fn draw_text(pm: &mut Pixmap, t: &Value, lay: &TextLayout, ts: Transform) {
    let Some(f) = font_of(t) else { return };
    let color = nums(t, "color", &[1.0, 1.0, 1.0]);
    let p = paint(&color);
    let px = lay.px;
    let track = n0(t, "tracking") / 1000.0 * px;
    for (i, (s, x, w)) in lay.lines.iter().enumerate() {
        // Canvas's 'top' baseline: the top of the em box.
        let top = lay.bx[1] + i as f64 * lay.lh + (lay.lh - px) / 2.0;
        let mut pen = *x;
        let mut pb = PathBuilder::new();
        let glyphs = shape_line(s, &f, px);
        for g in &glyphs {
            let Some(face) = g.font.face() else { continue };
            let k = px / face.units_per_em() as f64;
            // The em box as Chrome splits it: by the font's typographic ascent and descent.
            let (asc, desc) = match (face.typographic_ascender(), face.typographic_descender()) {
                (Some(a), Some(d)) if a > 0 && d < 0 => (a as f64, d as f64),
                _ => (face.ascender() as f64, face.descender() as f64),
            };
            let base = top + px * asc / (asc - desc);
            let slant = if g.font.fake_italic { 0.25 } else { 0.0 };
            face.outline_glyph(g.id, &mut Outline(&mut pb, k, pen + g.dx, base - g.dy, slant));
            pen += g.adv + track;
        }
        if let Some(path) = pb.finish() {
            pm.fill_path(&path, &p, FillRule::Winding, ts, None);
            if f.fake_bold {
                let s = Stroke { width: (px / 24.0) as f32, line_join: LineJoin::Round, ..Default::default() };
                pm.stroke_path(&path, &p, &s, ts, None);
            }
        }
        if truthy(t, "underline") {
            if let Some(r) = Rect::from_xywh(*x as f32, (top + px * 1.02) as f32, *w as f32, 1f64.max(px * 0.06) as f32) {
                pm.fill_rect(r, &p, ts, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_is_drawn_and_measured() {
        let l = json!({ "kind": "text", "text": { "text": "Hello\nWorld", "font": "Arial", "size": 0.05, "color": [1, 0, 0], "x": 0.1, "y": 0.1 } });
        let lay = text_layout(&l["text"], 1000.0, 800.0);
        assert_eq!(lay.lines.len(), 2);
        assert!(lay.lines[0].2 > 50.0 && lay.lines[0].2 < 200.0, "{}", lay.lines[0].2);
        let (pm, rect) = rasterize(&l, 1000.0, 800.0, 1.0, 4096.0).expect("drawn");
        assert!(pm.data().chunks_exact(4).any(|p| p[3] == 255 && p[0] == 255));
        assert!(rect[0] < 100.0);
    }

    #[test]
    fn shapes_are_drawn() {
        for kind in ["rect", "ellipse", "triangle", "polygon", "line"] {
            let l = json!({ "kind": "shape", "shape": { "kind": kind, "x0": 0.1, "y0": 0.1, "x1": 0.5, "y1": 0.4, "fill": [0, 1, 0], "radius": 0.02, "star": true } });
            let (pm, _) = rasterize(&l, 1000.0, 800.0, 0.5, 4096.0).expect(kind);
            assert!(pm.data().chunks_exact(4).filter(|p| p[3] == 255).count() > 50, "{kind}");
        }
    }
}
