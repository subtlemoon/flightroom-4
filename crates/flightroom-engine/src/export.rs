//! Exports a developed photo (3.x src/develop/export.js): rendered in tiles,
//! each from the part of the RAW file it shows, demosaiced at full size (or
//! averaged down near the export's size), then joined into one picture.

use crate::info::Info;
use crate::params::Settings;
use crate::render::{ap, export_size, mat, mm, source_map, Geometry, Renderer, Source};
use flightroom_core::raw::Raw;

const TILE: u32 = 2048;
pub const MAX_PADDED: u32 = 6144;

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
pub fn export(r: &mut Renderer, info: &Info, s: &Settings, long_edge: f64, max_tex: u32, regions: &mut dyn Regions, mut progress: impl FnMut(usize, usize)) -> Result<Picture, String> {
    let geo = Geometry::new(info.width as f64, info.height as f64, info.orientation, info.lens.clone());
    r.prepare(info, s)?;
    let f = geo.frame(s.crop.as_ref());
    let (k, ew, eh) = export_size(&f, long_edge);
    // No Retouch layers yet, so nothing reaches past a tile: no room around them.
    let tile = TILE.min(MAX_PADDED.min(max_tex));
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
    let mut rgb = vec![0u8; (ew * eh * 3) as usize];
    for (i, &[tx, ty, tw, th]) in tiles.iter().enumerate() {
        let px = part(r, info, s, &geo, &f, k, ew, eh, [tx, ty, tw, th], regions)?;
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
pub fn part(r: &mut Renderer, info: &Info, s: &Settings, geo: &Geometry, f: &crate::render::Frame, k: f64, ew: u32, eh: u32, [tx, ty, tw, th]: [u32; 4], regions: &mut dyn Regions) -> Result<Vec<u8>, String> {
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
    let px = r.render_tile(info, s, geo, f, &out2frame, tw, th)?;
    r.set_hi(None);
    Ok(px)
}
