//! A camera RAW file decoded for developing: the sensor data, its colour
//! matrices and white balance, and the two ways the photo is read from it
//! (a binned overview of the whole photo, and demosaiced full-size regions).
//! Shared by Flightroom 3.x (src-tauri/src/develop.rs) and 4.0.

use half::f16;
use rayon::prelude::*;
use std::path::{Path, PathBuf};

pub struct Raw {
    pub path: PathBuf,
    pub key: String,
    pub data: Vec<u16>,
    pub stride: usize,
    pub ox: usize,
    pub oy: usize,
    pub w: usize,
    pub h: usize,
    /// Colour (0 R, 1 G, 2 B) at [row % 2][col % 2] of the cropped image.
    pub cfa: [[u8; 2]; 2],
    pub black: [[f32; 2]; 2],
    pub scale: [[f32; 2]; 2],
    pub wb: [f32; 3],
    pub matrices: Vec<(f32, [f32; 9])>,
    pub make: String,
    pub model: String,
    /// The model as the file names it ("NIKON Z 7_2"), to find Lightroom's profiles.
    pub exif_model: String,
    /// The lens correction the camera wrote into the file.
    pub lens: Option<crate::lens::Lens>,
    /// A picture that isn't a camera RAW (JPEG, PNG, HEIC, a Photoshop
    /// document...): its linear RGB as half floats, w x h (`data` is empty).
    pub rgb: Vec<u16>,
    /// A Photoshop document's layers, for Retouch to rebuild.
    pub psd: Option<serde_json::Value>,
}

fn illuminant_temp(name: &str) -> Option<f32> {
    Some(match name {
        "A" | "Tungsten" | "IsoStudioTungsten" => 2856.0,
        "B" => 4874.0,
        "C" => 6774.0,
        "D50" => 5003.0,
        "D55" | "Daylight" | "FineWeather" | "Flash" => 5503.0,
        "D65" | "CloudyWeather" => 6504.0,
        "D75" | "Shade" => 7504.0,
        "Fluorescent" | "CoolWhiteFluorescent" => 4230.0,
        "WhiteFluorescent" => 3450.0,
        "DaylightFluorescent" => 6430.0,
        "DaylightWhiteFluorescent" => 5050.0,
        _ => return None,
    })
}

impl Raw {
    /// Decodes a camera RAW file (a Bayer sensor's data).
    pub fn decode_raw(path: &Path, key: String) -> Result<Raw, String> {
        let raw = rawler::decode_file(path).map_err(|e| format!("Couldn't read the RAW data: {e}"))?;
        if raw.cpp != 1 || raw.camera.cfa.width != 2 || raw.camera.cfa.height != 2 || !raw.camera.cfa.is_rgb() {
            return Err(format!("{} {} files can't be developed yet (only standard Bayer sensors)", raw.clean_make, raw.clean_model));
        }
        let data = match raw.data {
            rawler::RawImageData::Integer(v) => v,
            rawler::RawImageData::Float(_) => return Err("This RAW format can't be developed yet".into()),
        };
        let crop = raw.crop_area.or(raw.active_area);
        let (ox, oy, w, h) = match crop {
            Some(r) => (r.p.x, r.p.y, r.d.w, r.d.h),
            None => (0, 0, raw.width, raw.height),
        };
        let mut cfa = [[0u8; 2]; 2];
        for (r, row) in cfa.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = raw.camera.cfa.color_at(r + oy, c + ox) as u8;
            }
        }
        // Black levels repeat in a small pattern over the full sensor image.
        let bl = &raw.blacklevel;
        let blv = bl.as_vec();
        let white = raw.whitelevel.0.first().copied().unwrap_or(65535) as f32;
        let mut black = [[0f32; 2]; 2];
        let mut scale = [[1f32; 2]; 2];
        for r in 0..2 {
            for c in 0..2 {
                let b = if blv.is_empty() {
                    0.0
                } else {
                    let (bw, bh) = (bl.width.max(1), bl.height.max(1));
                    blv[((r + oy) % bh) * bw + (c + ox) % bw]
                };
                black[r][c] = b;
                scale[r][c] = 1.0 / (white - b).max(1.0);
            }
        }
        let wb = if raw.wb_coeffs[0].is_finite() && raw.wb_coeffs[0] > 0.0 && raw.wb_coeffs[1] > 0.0 {
            let g = raw.wb_coeffs[1];
            [raw.wb_coeffs[0] / g, 1.0, raw.wb_coeffs[2] / g]
        } else {
            [2.0, 1.0, 1.5]
        };
        let mut matrices: Vec<(f32, [f32; 9])> = raw
            .color_matrix
            .iter()
            .filter(|(_, m)| m.len() >= 9)
            .filter_map(|(ill, m)| {
                let t = illuminant_temp(&format!("{ill:?}"))?;
                let mut a = [0f32; 9];
                a.copy_from_slice(&m[..9]);
                Some((t, a))
            })
            .collect();
        matrices.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Raw {
            path: path.to_path_buf(),
            key,
            data,
            stride: raw.width,
            ox,
            oy,
            w,
            h,
            cfa,
            black,
            scale,
            wb,
            matrices,
            exif_model: raw.model.clone(),
            lens: if raw.clean_make.eq_ignore_ascii_case("nikon") { crate::lens::nikon(path) } else { None },
            make: raw.clean_make,
            model: raw.clean_model,
            rgb: Vec::new(),
            psd: None,
        })
    }

    /// A picture that isn't a camera RAW (JPEG, PNG, HEIC, a Photoshop document...),
    /// made linear through its colour profile (3.x develop.rs picture()).
    pub fn picture(path: &Path, key: String) -> Result<Raw, String> {
        let ext = crate::photolib::ext_of(&path.to_string_lossy());
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let pic = crate::formats::decode_deep(&bytes, &ext)?;
        drop(bytes);
        let prof = crate::icc::read(pic.icc.as_deref());
        let mut rgb = vec![0u16; pic.w * pic.h * 3];
        rgb.par_chunks_mut(3 << 12).zip(pic.rgb.par_chunks(3 << 12)).for_each(|(o, i)| {
            for (k, (o, &v)) in o.iter_mut().zip(i).enumerate() {
                *o = f16::from_f32(prof.curves[k % 3][v as usize]).to_bits();
            }
        });
        Ok(Raw {
            path: path.to_path_buf(),
            key,
            data: Vec::new(),
            stride: 0,
            ox: 0,
            oy: 0,
            w: pic.w,
            h: pic.h,
            cfa: [[0, 1], [1, 2]],
            black: [[0.0; 2]; 2],
            scale: [[1.0; 2]; 2],
            wb: [1.0, 1.0, 1.0],
            // XYZ under D50 (as profiles state it) -> the picture's RGB.
            matrices: vec![(5003.0, crate::icc::from_xyz(&prof))],
            make: String::new(),
            model: String::new(),
            exif_model: String::new(),
            lens: None,
            rgb,
            psd: pic.psd,
        })
    }

    /// Not a camera RAW (no sensor data: nothing to demosaic or denoise).
    pub fn rendered(&self) -> bool {
        self.data.is_empty()
    }

    /// Normalized values of row y of the cropped image at columns `xs` (all inside it).
    #[inline]
    fn norm_row(&self, y: usize, xs: &[usize], out: &mut [f32]) {
        let line = &self.data[(y + self.oy) * self.stride + self.ox..];
        let (b, s) = (self.black[y & 1], self.scale[y & 1]);
        for (o, &x) in out.iter_mut().zip(xs) {
            *o = ((line[x] as f32 - b[x & 1]) * s[x & 1]).max(-0.02);
        }
    }

    /// The whole photo with its long side at most `edge` pixels. Each 2x2 block
    /// of sensor pixels becomes one RGB pixel.
    pub fn overview(&self, edge: usize, dn: Option<(&[u16], f32)>) -> (usize, usize, Vec<u16>) {
        if self.rendered() {
            return self.overview_rgb(edge);
        }
        let (bw, bh) = (self.w / 2, self.h / 2);
        let s = (edge as f64 / bw.max(bh) as f64).min(1.0);
        let dw = ((bw as f64 * s).round() as usize).max(1);
        let dh = ((bh as f64 * s).round() as usize).max(1);
        let xw = weights(bw, dw);
        let yw = weights(bh, dh);
        // The colour of each of a block's 4 pixels, and how many of each colour it has.
        let col = [self.cfa[0][0], self.cfa[0][1], self.cfa[1][0], self.cfa[1][1]].map(|c| c as usize);
        let mut n = [0f32; 3];
        for c in col {
            n[c] += 1.0;
        }
        let n = n.map(|v| v.max(1.0));
        let xs: Vec<usize> = (0..2 * bw).collect();
        let mut out = vec![0u16; dw * dh * 3];
        out.par_chunks_mut(dw * 3).enumerate().for_each(|(oy, row)| {
            let mut acc = vec![0f32; dw * 3];
            let mut line = vec![[0f32; 3]; bw];
            let (mut top, mut bottom) = (vec![0f32; 2 * bw], vec![0f32; 2 * bw]);
            for &(by, wy) in &yw[oy] {
                self.norm_row(2 * by, &xs, &mut top);
                self.norm_row(2 * by + 1, &xs, &mut bottom);
                for (bx, px) in line.iter_mut().enumerate() {
                    let mut v = [0f32; 3];
                    v[col[0]] += top[2 * bx];
                    v[col[1]] += top[2 * bx + 1];
                    v[col[2]] += bottom[2 * bx];
                    v[col[3]] += bottom[2 * bx + 1];
                    let v = [v[0] / n[0], v[1] / n[1], v[2] / n[2]];
                    *px = match dn {
                        Some((d, amt)) => mix(v, dn_block(d, self.w, bx, by), amt),
                        None => v,
                    };
                }
                for (ox, taps) in xw.iter().enumerate() {
                    for &(bx, wx) in taps {
                        let w = wx * wy;
                        let p = line[bx];
                        acc[ox * 3] += p[0] * w;
                        acc[ox * 3 + 1] += p[1] * w;
                        acc[ox * 3 + 2] += p[2] * w;
                    }
                }
            }
            for (o, a) in row.iter_mut().zip(acc) {
                *o = f16::from_f32(a).to_bits();
            }
        });
        (dw, dh, out)
    }

    /// A picture's overview: averaged down from its pixels.
    fn overview_rgb(&self, edge: usize) -> (usize, usize, Vec<u16>) {
        let (dw, dh) = shrunk_size(self.w, self.h, edge);
        if (dw, dh) == (self.w, self.h) {
            return (dw, dh, self.rgb.clone());
        }
        let (xw, yw) = (weights(self.w, dw), weights(self.h, dh));
        let mut out = vec![0u16; dw * dh * 3];
        out.par_chunks_mut(dw * 3).enumerate().for_each(|(oy, row)| {
            let mut acc = vec![0f32; dw * 3];
            for &(sy, wy) in &yw[oy] {
                let line = &self.rgb[sy * self.w * 3..][..self.w * 3];
                for (ox, taps) in xw.iter().enumerate() {
                    for &(sx, wx) in taps {
                        let w = wx * wy;
                        for c in 0..3 {
                            acc[ox * 3 + c] += f16::from_bits(line[sx * 3 + c]).to_f32() * w;
                        }
                    }
                }
            }
            for (o, a) in row.iter_mut().zip(acc) {
                *o = f16::from_f32(a).to_bits();
            }
        });
        (dw, dh, out)
    }

    /// Columns x0..x0 + w and the 2 more each side the 5x5 filter reads, mirrored at the photo's edges.
    fn cols(&self, x0: usize, w: usize) -> Vec<usize> {
        (0..w + 4).map(|i| mirror((x0 + i) as isize - 2, self.w)).collect()
    }

    /// `out.len() / (w * 3)` rows of a region (Malvar-He-Cutler demosaicing) from
    /// row `top`, `xs` its cols(): the sensor values they read are normalized once,
    /// with the 2 rows above and below (mirrored at the photo's edges).
    pub fn demosaic_rows(&self, x0: usize, w: usize, top: usize, xs: &[usize], dn: Option<(&[u16], f32)>, out: &mut [f32]) {
        if self.rendered() {
            for (r, row) in out.chunks_exact_mut(w * 3).enumerate() {
                let src = &self.rgb[((top + r) * self.w + x0) * 3..][..w * 3];
                for (o, &v) in row.iter_mut().zip(src) {
                    *o = f16::from_bits(v).to_f32();
                }
            }
            return;
        }
        let pw = w + 4;
        let mut norm = vec![0f32; pw * (out.len() / (w * 3) + 4)];
        for (i, line) in norm.chunks_exact_mut(pw).enumerate() {
            self.norm_row(mirror((top + i) as isize - 2, self.h), xs, line);
        }
        for (r, row) in out.chunks_exact_mut(w * 3).enumerate() {
            let y = top + r;
            let cfa = self.cfa[y & 1];
            for (rx, px) in row.chunks_exact_mut(3).enumerate() {
                let x = x0 + rx;
                let mut v = mhc(&norm, (r + 2) * pw + rx + 2, pw, cfa[x & 1], cfa[(x + 1) & 1]);
                if let Some((d, amt)) = dn {
                    v = mix(v, dn_at(d, (y * self.w + x) * 3), amt);
                }
                px.copy_from_slice(&v);
            }
        }
    }

    /// Full-resolution RGB of a region, in bands of rows.
    pub fn demosaic(&self, x0: usize, y0: usize, w: usize, h: usize, dn: Option<(&[u16], f32)>) -> Vec<f32> {
        let xs = self.cols(x0, w);
        let mut out = vec![0f32; w * h * 3];
        out.par_chunks_mut(w * 3 * BAND).enumerate().for_each(|(b, rows)| self.demosaic_rows(x0, w, y0 + b * BAND, &xs, dn, rows));
        out
    }

    /// A region as the answer to the window (a frame), averaged down to ow x oh
    /// when that's smaller. Made a band of rows at a time, straight into the
    /// answer: the whole region is never held in floats (12 bytes a pixel).
    #[allow(clippy::too_many_arguments)]
    pub fn region(&self, x0: usize, y0: usize, w: usize, h: usize, ow: usize, oh: usize, dn: Option<(&[u16], f32)>) -> Vec<u8> {
        let xs = self.cols(x0, w);
        let mut out = frame(ow, oh, &[]);
        out.resize(16 + ow * oh * 6, 0);
        if ow == w && oh == h {
            out[16..].par_chunks_mut(w * 6 * BAND).enumerate().for_each(|(b, bytes)| {
                let mut rgb = vec![0f32; bytes.len() / 2];
                self.demosaic_rows(x0, w, y0 + b * BAND, &xs, dn, &mut rgb);
                put_half(bytes, &rgb);
            });
            return out;
        }
        let (xw, yw) = (weights(w, ow), weights(h, oh));
        out[16..].par_chunks_mut(ow * 6 * BAND).enumerate().for_each(|(b, bytes)| {
            // The source rows these output rows cover, demosaiced once, then area-averaged.
            let taps = &yw[b * BAND..][..bytes.len() / (ow * 6)];
            let first = taps[0][0].0;
            let last = taps[taps.len() - 1][taps[taps.len() - 1].len() - 1].0;
            let mut src = vec![0f32; (last - first + 1) * w * 3];
            self.demosaic_rows(x0, w, y0 + first, &xs, dn, &mut src);
            let mut acc = vec![0f32; taps.len() * ow * 3];
            for (row, ty) in acc.chunks_exact_mut(ow * 3).zip(taps) {
                for &(sy, wy) in ty {
                    let line = &src[(sy - first) * w * 3..][..w * 3];
                    for (ox, tx) in xw.iter().enumerate() {
                        for &(sx, wx) in tx {
                            let wt = wx * wy;
                            row[ox * 3] += line[sx * 3] * wt;
                            row[ox * 3 + 1] += line[sx * 3 + 1] * wt;
                            row[ox * 3 + 2] += line[sx * 3 + 2] * wt;
                        }
                    }
                }
            }
            put_half(bytes, &acc);
        });
        out
    }
}

/// Rows of a region done together.
const BAND: usize = 32;

/// Malvar-He-Cutler at index `i` of normalized sensor values `n` (rows `pw` long,
/// 2 pixels of room around it): `col` is its colour, `next` the colour right of it.
#[inline]
pub fn mhc(n: &[f32], i: usize, pw: usize, col: u8, next: u8) -> [f32; 3] {
    let (up, down, up2, down2) = (i - pw, i + pw, i - 2 * pw, i + 2 * pw);
    let c = n[i];
    let cross = n[up] + n[down] + n[i - 1] + n[i + 1];
    let far = n[up2] + n[down2] + n[i - 2] + n[i + 2];
    let diag = n[up - 1] + n[up + 1] + n[down - 1] + n[down + 1];
    let mut px = [0f32; 3];
    if col == 1 {
        // Green pixel: red and blue come from its row or column neighbours.
        let horiz = n[i - 1] + n[i + 1];
        let vert = n[up] + n[down];
        let hfar = n[i - 2] + n[i + 2];
        let vfar = n[up2] + n[down2];
        let along_row = (5.0 * c + 4.0 * horiz - hfar - diag + 0.5 * vfar) / 8.0;
        let along_col = (5.0 * c + 4.0 * vert - vfar - diag + 0.5 * hfar) / 8.0;
        px[1] = c;
        if next == 0 {
            px[0] = along_row;
            px[2] = along_col;
        } else {
            px[2] = along_row;
            px[0] = along_col;
        }
    } else {
        let g = (4.0 * c + 2.0 * cross - far) / 8.0;
        let other = (6.0 * c + 2.0 * diag - 1.5 * far) / 8.0;
        px[1] = g;
        px[col as usize] = c;
        px[2 - col as usize] = other;
    }
    px
}

#[inline]
pub fn dn_at(d: &[u16], k: usize) -> [f32; 3] {
    [f16::from_bits(d[k]).to_f32(), f16::from_bits(d[k + 1]).to_f32(), f16::from_bits(d[k + 2]).to_f32()]
}

/// The denoised photo averaged over the 2x2 block that `Raw::binned` reads.
#[inline]
pub fn dn_block(d: &[u16], w: usize, bx: usize, by: usize) -> [f32; 3] {
    let mut o = [0f32; 3];
    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let p = dn_at(d, ((2 * by + dy) * w + 2 * bx + dx) * 3);
        for c in 0..3 {
            o[c] += p[c] * 0.25;
        }
    }
    o
}

#[inline]
pub fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

#[inline]
pub fn mirror(v: isize, n: usize) -> usize {
    let n = n as isize;
    let mut v = v;
    if v < 0 {
        v = -v;
    }
    if v >= n {
        v = 2 * (n - 1) - v;
    }
    v.clamp(0, n - 1) as usize
}

/// Area-averaging weights: for each of `dst` output pixels, the source pixels it
/// covers and how much of each.
pub fn weights(src: usize, dst: usize) -> Vec<Vec<(usize, f32)>> {
    let s = src as f64 / dst as f64;
    (0..dst)
        .map(|i| {
            let (a, b) = (i as f64 * s, (i as f64 + 1.0) * s);
            let mut taps = Vec::new();
            let mut j = a.floor() as usize;
            while (j as f64) < b && j < src {
                let cover = (b.min(j as f64 + 1.0) - a.max(j as f64)) / s;
                if cover > 1e-6 {
                    taps.push((j, cover as f32));
                }
                j += 1;
            }
            taps
        })
        .collect()
}

/// The answer to an image request: header, then the half floats (little-endian).
pub fn frame(w: usize, h: usize, data: &[u16]) -> Vec<u8> {
    const CHUNK: usize = 1 << 16;
    let mut out = vec![0u8; 16 + data.len() * 2];
    for (i, v) in [u32::from_le_bytes(*b"FRIM"), w as u32, h as u32, 3].into_iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out[16..].par_chunks_mut(2 * CHUNK).zip(data.par_chunks(CHUNK)).for_each(|(o, d)| {
        for (b, v) in o.chunks_exact_mut(2).zip(d) {
            b.copy_from_slice(&v.to_le_bytes());
        }
    });
    out
}

/// Floats into `out` as little-endian half floats (with the CPU's own
/// conversion instructions where it has them).
pub fn put_half(out: &mut [u8], f: &[f32]) {
    use half::slice::{HalfBitsSliceExt, HalfFloatSliceExt};
    let mut bits = vec![0u16; f.len()];
    bits.reinterpret_cast_mut::<f16>().convert_from_f32_slice(f);
    for (b, v) in out.chunks_exact_mut(2).zip(&bits) {
        b.copy_from_slice(&v.to_le_bytes());
    }
}


/// The size of a w x h picture shrunk so its long side is at most `edge` pixels.
pub fn shrunk_size(w: usize, h: usize, edge: usize) -> (usize, usize) {
    let long = w.max(h);
    if long <= edge {
        return (w, h);
    }
    let s = edge as f64 / long as f64;
    (((w as f64 * s).round() as usize).max(1), ((h as f64 * s).round() as usize).max(1))
}


/// The Exif orientation (1-8) of a TIFF-based RAW file (NEF, CR2, ARW, DNG...),
/// from its first IFD; 1 when the file doesn't say.
pub fn orientation(path: &Path) -> u32 {
    use std::io::Read;
    let mut head = vec![0u8; 1 << 16];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    head.truncate(n);
    tiff_orientation(&head).unwrap_or(1)
}

fn tiff_orientation(b: &[u8]) -> Option<u32> {
    let le = match b.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| -> Option<u32> {
        let s = b.get(o..o + 2)?;
        Some(if le { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) } as u32)
    };
    let u32_at = |o: usize| -> Option<u32> {
        let s = b.get(o..o + 4)?;
        Some(if le { u32::from_le_bytes([s[0], s[1], s[2], s[3]]) } else { u32::from_be_bytes([s[0], s[1], s[2], s[3]]) })
    };
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    (0..n).find_map(|i| {
        let e = ifd + 2 + i * 12;
        (u16_at(e)? == 0x112).then(|| u16_at(e + 8)).flatten()
    }).filter(|v| (1..=8).contains(v))
}
