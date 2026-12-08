//! Exports a developed photo (3.x src/develop/export.js): rendered in tiles,
//! each from the part of the RAW file it shows, demosaiced at full size (or
//! averaged down near the export's size), then joined into one picture.

use crate::info::Info;
use crate::params::Settings;
use crate::render::{ap, export_size, mat, mm, source_map, Geometry, Renderer, Source};
use flightroom_core::raw::Raw;

const TILE: u32 = 2048;
// A tile is drawn with room around it for Retouch effects that reach past its
// edge. The padded tile is one picture on the graphics card, so its edge is
// capped; wider room shrinks the tile instead, down to MIN_TILE.
pub const MAX_PADDED: u32 = 6144;
const MIN_TILE: u32 = 512;

/// Tiles ([x, y, w, h], output px) for an ew x eh export whose effects reach
/// `reach` output px past a tile's edge, and the room (pad) drawn around each.
pub fn tile_grid(ew: u32, eh: u32, reach: f64, max_padded: u32) -> (u32, Vec<[u32; 4]>) {
    let pad = (reach.max(0.0).ceil() as u32).min((max_padded - MIN_TILE) / 2);
    let tile = TILE.min(max_padded - 2 * pad);
    let mut tiles = Vec::new();
    let mut ty = 0;
    while ty < eh {
        let mut tx = 0;
        while tx < ew {
            tiles.push([tx, ty, tile.min(ew - tx), tile.min(eh - ty)]);
            tx += tile;
        }
        ty += tile;
    }
    (pad, tiles)
}

/// Where a part of the photo comes from: the RAW file, or (to compare with 3.x) a recording.
pub trait Regions {
    /// The sensor rectangle x, y, w, h, averaged down to ow x oh (half floats, camera RGB).
    fn part(&mut self, x: usize, y: usize, w: usize, h: usize, ow: usize, oh: usize) -> Result<Source, String>;
}

impl Regions for &Raw {
    fn part(&mut self, x: usize, y: usize, w: usize, h: usize, ow: usize, oh: usize) -> Result<Source, String> {
        // As the desktop side's develop/region answers (develop.rs handle).
        let x = x.min(self.w - 1);
        let y = y.min(self.h - 1);
        let w = w.clamp(1, self.w - x);
        let h = h.clamp(1, self.h - y);
        let ow = ow.clamp(1, w);
        let oh = oh.clamp(1, h);
        crate::render::parse_frame(&Raw::region(self, x, y, w, h, ow, oh, None))
    }
}

/// The finished picture: RGB, top row first.
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub rgb: Vec<u8>,
}

/// Renders the photo at `long_edge` (0: full size). The renderer must hold the photo's overview.
pub fn export(r: &mut Renderer, info: &Info, s: &Settings, long_edge: f64, max_tex: u32, regions: &mut dyn Regions, progress: impl FnMut(usize, usize)) -> Result<Picture, String> {
    export_with(r, info, s, long_edge, max_tex, regions, None, progress)
}

/// A Retouch document rendered for saving (3.x psdsave.js): the flattened
/// picture, and the wanted layers' own pixels (RGBA) and masks (grey) over the
/// whole canvas, rows top first, by slot.
pub struct Document {
    pub picture: Picture,
    pub px: std::collections::HashMap<usize, Vec<u8>>,
    pub masks: std::collections::HashMap<usize, Vec<u8>>,
}

/// What to read back while saving: the layers drawn (saveDrawList) and which layers' pixels and masks.
pub struct SaveWant {
    pub draw_list: Vec<serde_json::Value>,
    pub px: std::collections::HashMap<String, usize>,
    pub mask: std::collections::HashMap<String, usize>,
    pub groups: Vec<serde_json::Value>,
}

/// Renders a document at full size, uncropped, reading back what `want` asks for.
pub fn render_document(r: &mut Renderer, info: &Info, s: &Settings, want: SaveWant, max_tex: u32, regions: &mut dyn Regions, progress: impl FnMut(usize, usize)) -> Result<Document, String> {
    let mut s = s.clone();
    s.crop = None;
    let mut doc = Document { picture: Picture { w: 0, h: 0, rgb: Vec::new() }, px: Default::default(), masks: Default::default() };
    let pic = export_with(r, info, &s, 0.0, max_tex, regions, Some((&want, &mut doc)), progress);
    r.save_list = None;
    r.capture = None;
    doc.picture = pic?;
    Ok(doc)
}

#[allow(clippy::too_many_arguments)]
fn export_with(r: &mut Renderer, info: &Info, s: &Settings, long_edge: f64, max_tex: u32, regions: &mut dyn Regions, mut save: Option<(&SaveWant, &mut Document)>, mut progress: impl FnMut(usize, usize)) -> Result<Picture, String> {
    let geo = Geometry::new(info.width as f64, info.height as f64, info.orientation, info.lens.clone());
    r.prepare(info, s)?;
    let f = geo.frame(s.crop.as_ref());
    let (k, ew, eh) = export_size(&f, long_edge);
    // A heal works out its colour from all around its edge, and filters, layer
    // styles and feathered masks reach for pixels around them, so a tile is
    // drawn with room around it for what crosses into the next one.
    let layers = match &save {
        Some((w, _)) => w.draw_list.clone(),
        None => crate::retouch::render_layers(&s.layers, None),
    };
    let long = geo.ow.max(geo.oh);
    let mut reach: f64 = 0.0;
    for l in &layers {
        reach = reach.max(crate::retouch::layer_reach(l, long, k));
        for op in crate::retouch::ops(l) {
            if matches!(op["t"].as_str(), Some("heal" | "patch")) {
                if let Some(b) = crate::retouch::op_bounds(op, geo.ow, geo.oh) {
                    reach = reach.max((b[2] - b[0]).max(b[3] - b[1]) * k * 0.5 + 16f64.max(long * k * 0.004));
                }
            }
        }
    }
    let (pad, tiles) = tile_grid(ew, eh, reach, MAX_PADDED.min(max_tex));
    let mut rgb = vec![0u8; (ew * eh * 3) as usize];
    for (i, &[itx, ity, itw, ith]) in tiles.iter().enumerate() {
        let (tx, ty, tw, th) = (itx as i64 - pad as i64, ity as i64 - pad as i64, itw + 2 * pad, ith + 2 * pad);
        if let Some((w, _)) = &save {
            r.save_list = Some(layers.clone());
            r.capture = Some(crate::compose::Capture { px: w.px.clone(), mask: w.mask.clone(), groups: w.groups.clone(), got: Vec::new() });
        }
        let full = part(r, info, s, &geo, &f, k, ew, eh, [tx, ty, tw as i64, th as i64], &layers, regions)?;
        // The middle of the padded tile.
        let (tw, th) = (itw, ith);
        let (tx, ty) = (itx, ity);
        let pw = (tw + 2 * pad) as usize;
        if let (Some((_, doc)), Some(c)) = (save.as_mut(), r.capture.take()) {
            for (mask, slot, got) in c.got {
                let n = if mask { 1 } else { 4 };
                let dst = if mask { doc.masks.entry(slot).or_insert_with(|| vec![0; (ew * eh) as usize]) } else { doc.px.entry(slot).or_insert_with(|| vec![0; (ew * eh * 4) as usize]) };
                for row in 0..th as usize {
                    // read back bottom row first: row `row` from the top of the tile
                    let src_row = (th as usize - 1 - row) + pad as usize;
                    let at = (src_row * pw + pad as usize) * 4;
                    let src = &got[at..at + tw as usize * 4];
                    let o = ((ty as usize + row) * ew as usize + tx as usize) * n;
                    if mask {
                        for (d, p) in dst[o..o + tw as usize].iter_mut().zip(src.chunks_exact(4)) {
                            *d = p[0];
                        }
                    } else {
                        dst[o..o + tw as usize * 4].copy_from_slice(src);
                    }
                }
            }
        }
        let mut px = Vec::with_capacity((tw * th * 4) as usize);
        for y in 0..th as usize {
            let at = ((y + pad as usize) * pw + pad as usize) * 4;
            px.extend_from_slice(&full[at..at + tw as usize * 4]);
        }
        // Bottom row first, as read back.
        for row in 0..th {
            let src = &px[((th - 1 - row) * tw * 4) as usize..((th - row) * tw * 4) as usize];
            let at = (((ty + row) * ew + tx) * 3) as usize;
            for (d, p) in rgb[at..at + (tw * 3) as usize].chunks_exact_mut(3).zip(src.chunks_exact(4)) {
                d.copy_from_slice(&p[..3]);
            }
        }
        progress(i + 1, tiles.len());
    }
    Ok(Picture { w: ew, h: eh, rgb })
}

/// JPEG, as 3.x's export_finish writes it (4:4:4 from quality 90).
pub fn jpeg(p: &Picture, quality: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(p.rgb.len() / 4);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality.clamp(10, 100));
    if quality >= 90 {
        enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
    }
    enc.encode(&p.rgb, p.w as u16, p.h as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Draws the part [tx, ty, tw, th] of the photo developed at `k` (its whole
/// size ew x eh), from the part of the RAW file it shows: RGBA, bottom row first.
/// The renderer must be prepared for these settings.
#[allow(clippy::too_many_arguments)]
pub fn part(r: &mut Renderer, info: &Info, s: &Settings, geo: &Geometry, f: &crate::render::Frame, k: f64, ew: u32, eh: u32, [tx, ty, tw, th]: [i64; 4], layers: &[serde_json::Value], regions: &mut dyn Regions) -> Result<Vec<u8>, String> {
    let (ewf, ehf) = (ew as f64, eh as f64);
    let to_oriented = geo.frame_to_oriented(f);
    let to_source = source_map(geo, s);
    let fringe = s.remove_ca || s.g("defringePurple") != 0.0 || s.g("defringeGreen") != 0.0;
    let margin = 16.0 + 4.0 * s.g("sharpenRadius") + if fringe { 8.0 } else { 0.0 };
    let (txf, tyf, twf, thf) = (tx as f64, ty as f64, tw as f64, th as f64);
    let out2frame = mat(1.0 / (k * f.hw), 0.0, (txf - ewf / 2.0) / (k * f.hw), 0.0, -1.0 / (k * f.hh), (tyf + thf - ehf / 2.0) / (k * f.hh));
    let o2o = mm(&to_oriented, &out2frame);
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for j in 0..=4 {
        let j = j as f64;
        for [x, y] in [[(twf * j) / 4.0, 0.0], [(twf * j) / 4.0, thf], [0.0, (thf * j) / 4.0], [twf, (thf * j) / 4.0]] {
            let [ox, oy] = ap(&o2o, x, y);
            let c = to_source(ox, oy);
            xs.push(c[0] * geo.sw);
            ys.push(c[1] * geo.sh);
        }
    }
    let min = |v: &[f64]| v.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = |v: &[f64]| v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let x0 = 0f64.max((min(&xs) - margin).floor());
    let x1 = geo.sw.min((max(&xs) + margin).ceil());
    let y0 = 0f64.max((min(&ys) - margin).floor());
    let y1 = geo.sh.min((max(&ys) + margin).ceil());
    let (rw, rh) = (x1 - x0, y1 - y0);
    if rw < 2.0 || rh < 2.0 {
        r.set_hi(None);
    } else {
        let shrink = 1f64.min(k * 1.15);
        let ow = 1f64.max(crate::color::js_round(rw * shrink));
        let oh = 1f64.max(crate::color::js_round(rh * shrink));
        let region = regions.part(x0 as usize, y0 as usize, rw as usize, rh as usize, ow as usize, oh as usize)?;
        let rect = [x0 / geo.sw, y0 / geo.sh, rw / geo.sw, rh / geo.sh];
        r.set_hi(Some((&region, rect)));
    }
    // Retouch clones and heals in this tile copy from elsewhere: those parts at full size too.
    if !layers.is_empty() {
        let ob = [[0.0, 0.0], [twf, 0.0], [0.0, thf], [twf, thf]].map(|[x, y]| ap(&o2o, x, y));
        let bx = [min(&ob.map(|p| p[0])), min(&ob.map(|p| p[1])), max(&ob.map(|p| p[0])), max(&ob.map(|p| p[1]))];
        let mut parts = Vec::new();
        for g in crate::retouch::source_regions(layers, geo.ow, geo.oh, geo.sw, geo.sh, &to_source, bx, k, 64) {
            let frame = regions.part(g.x, g.y, g.w, g.h, g.ow, g.oh)?;
            parts.push((g.id, frame, [g.x as f64 / geo.sw, g.y as f64 / geo.sh, g.w as f64 / geo.sw, g.h as f64 / geo.sh]));
        }
        r.set_op_hi(parts);
    }
    let px = r.render_tile(info, s, geo, f, &out2frame, tw as u32, th as u32)?;
    r.set_hi(None);
    r.set_op_hi(Vec::new());
    Ok(px)
}
