//! The picture Siril made, ready to show at any zoom: full size and halves of
//! it, as half floats.

use half::f16;
use rayon::prelude::*;
use std::path::Path;

pub struct Level {
    pub w: usize,
    pub h: usize,
    /// RGB triples, 0..1 as shown.
    pub px: Vec<u16>,
}

pub struct Doc {
    /// Full size first, each next one half as wide.
    pub levels: Vec<Level>,
}

/// A part of a level: x, y, w, h.
pub type Rect = [usize; 4];

impl Doc {
    pub fn open(path: &Path) -> Result<Doc, String> {
        let (w, h, px) = crate::fits::read_rgb(path)?;
        Ok(Doc::new(w, h, px))
    }

    pub fn new(w: usize, h: usize, px: Vec<u16>) -> Doc {
        let mut levels = vec![Level { w, h, px }];
        while levels.last().is_some_and(|l| l.w.max(l.h) > 900 && l.w.min(l.h) > 64) {
            let l = levels.last().unwrap().half();
            levels.push(l);
        }
        Doc { levels }
    }

    /// The smallest level at least `edge` wide on its long side.
    pub fn level_for(&self, edge: usize) -> usize {
        self.levels.iter().rposition(|l| l.w.max(l.h) >= edge).unwrap_or(0)
    }

    pub fn bytes(&self) -> usize {
        self.levels.iter().map(|l| l.px.len() * 2).sum()
    }
}

impl Level {
    fn half(&self) -> Level {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));
        let mut px = vec![0u16; w * h * 3];
        px.par_chunks_mut(w * 3).enumerate().for_each(|(y, o)| {
            let a = &self.px[2 * y * self.w * 3..];
            let b = &self.px[(2 * y + 1).min(self.h - 1) * self.w * 3..];
            for x in 0..w {
                let (i, j) = (2 * x * 3, (2 * x + 1).min(self.w - 1) * 3);
                for c in 0..3 {
                    let v = [a[i + c], a[j + c], b[i + c], b[j + c]].iter().map(|v| f16::from_bits(*v).to_f32()).sum::<f32>();
                    o[x * 3 + c] = f16::from_f32(v / 4.0).to_bits();
                }
            }
        });
        Level { w, h, px }
    }

    /// Three planes (R, G, B) of a part.
    pub fn planes(&self, [x0, y0, w, h]: Rect) -> [Vec<f32>; 3] {
        let mut out = [vec![0f32; w * h], vec![0f32; w * h], vec![0f32; w * h]];
        out.par_iter_mut().enumerate().for_each(|(c, p)| {
            p.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
                let row = &self.px[((y0 + y) * self.w + x0) * 3..][..w * 3];
                for (o, v) in o.iter_mut().zip(row.chunks_exact(3)) {
                    *o = f16::from_bits(v[c]).to_f32();
                }
            });
        });
        out
    }
}

/// Saves 0..65535 RGB as a 16-bit TIFF, or as a JPEG of a quality.
pub fn save(path: &Path, w: usize, h: usize, rgb: Vec<u16>, jpeg: Option<u8>) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = std::path::PathBuf::from(tmp);
    let run = || -> Result<(), String> {
        match jpeg {
            Some(q) => {
                if w > 65535 || h > 65535 {
                    return Err("Too large for a JPEG; save it as a TIFF".into());
                }
                let px: Vec<u8> = rgb.par_iter().map(|v| ((*v as u32 * 255 + 32767) / 65535) as u8).collect();
                let mut enc = jpeg_encoder::Encoder::new_file(&tmp, q).map_err(|e| e.to_string())?;
                enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
                enc.encode(&px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())
            }
            None => {
                let img = image::ImageBuffer::<image::Rgb<u16>, _>::from_raw(w as u32, h as u32, rgb).ok_or("The picture has the wrong size")?;
                img.save_with_format(&tmp, image::ImageFormat::Tiff).map_err(|e| e.to_string())
            }
        }
    };
    run().and_then(|_| std::fs::rename(&tmp, path).map_err(crate::siril::disk)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}
