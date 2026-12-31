//! FITS, the file Siril works in: its header, and its pictures read a few rows
//! at a time into half floats (a 45 MP picture is half a gigabyte on disk).

use half::f16;
use rayon::prelude::*;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const EXTS: &[&str] = &[".fits", ".fit", ".fts"];

pub fn is_fits(ext: &str) -> bool {
    EXTS.contains(&ext)
}

pub struct Header {
    pub cards: HashMap<String, String>,
    /// Where the pixels start.
    body: u64,
}

impl Header {
    pub fn read(path: &Path) -> Result<Header, String> {
        let mut f = std::io::BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
        let mut cards = HashMap::new();
        let mut at = 0u64;
        let mut c = [0u8; 80];
        loop {
            f.read_exact(&mut c).map_err(|_| "This isn't a FITS file, or it's cut short")?;
            if at == 0 && !c.starts_with(b"SIMPLE") {
                return Err("This isn't a FITS file".into());
            }
            at += 80;
            let key = String::from_utf8_lossy(&c[..8]).trim().to_string();
            if key == "END" {
                return Ok(Header { cards, body: at.div_ceil(2880) * 2880 });
            }
            if at > 80 * 20_000 {
                return Err("This FITS file's header has no end".into());
            }
            if &c[8..10] == b"= " {
                let v = String::from_utf8_lossy(&c[10..]).trim().to_string();
                let v = match v.strip_prefix('\'') {
                    Some(s) => s.split('\'').next().unwrap_or("").trim().to_string(),
                    None => v.split('/').next().unwrap_or("").trim().to_string(),
                };
                cards.entry(key).or_insert(v);
            }
        }
    }

    pub fn num(&self, key: &str) -> Option<f64> {
        self.cards.get(key)?.replace('D', "E").parse().ok()
    }

    /// A raw colour frame straight from a camera (each pixel sees one colour).
    pub fn bayer(&self) -> bool {
        self.cards.contains_key("BAYERPAT") && self.num("NAXIS3").unwrap_or(1.0) < 3.0
    }
}

/// A picture Siril saved: RGB triples (half floats), top row first.
pub fn read_rgb(path: &Path) -> Result<(usize, usize, Vec<u16>), String> {
    let hd = Header::read(path)?;
    let n = |k: &str| hd.num(k).unwrap_or(0.0).max(0.0) as usize;
    let (w, h, planes) = (n("NAXIS1"), n("NAXIS2"), if n("NAXIS3") >= 3 { 3 } else { 1 });
    let bits = hd.num("BITPIX").unwrap_or(0.0) as i32;
    if w == 0 || h == 0 || w.saturating_mul(h) > 400_000_000 {
        return Err("This FITS file has no picture that can be shown".into());
    }
    let (bytes, scale, zero) = match bits {
        16 => (2, hd.num("BSCALE").unwrap_or(1.0) as f32 / 65535.0, hd.num("BZERO").unwrap_or(0.0) as f32 / 65535.0),
        -32 => (4, 1.0, 0.0),
        _ => return Err("This kind of FITS file can't be shown".into()),
    };
    let top_down = hd.cards.get("ROWORDER").is_some_and(|v| v.to_ascii_uppercase().contains("TOP"));
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(hd.body)).map_err(|e| e.to_string())?;
    let mut out = vec![0u16; w * h * 3];
    const BAND: usize = 128;
    let mut buf = vec![0u8; w * bytes * BAND];
    for p in 0..planes {
        for y0 in (0..h).step_by(BAND) {
            let rows = BAND.min(h - y0);
            let raw = &mut buf[..rows * w * bytes];
            f.read_exact(raw).map_err(|_| "This FITS file is cut short")?;
            let raw = &*raw;
            // These rows' place in the picture: a run of lines either way up.
            let first = if top_down { y0 } else { h - y0 - rows };
            out[first * w * 3..(first + rows) * w * 3].par_chunks_mut(w * 3).enumerate().for_each(|(i, line)| {
                let r = if top_down { i } else { rows - 1 - i };
                for (px, b) in line.chunks_exact_mut(3).zip(raw[r * w * bytes..].chunks_exact(bytes)) {
                    let v = if bytes == 2 { i16::from_be_bytes([b[0], b[1]]) as f32 * scale + zero } else { f32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
                    let v = f16::from_f32(if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }).to_bits();
                    if planes == 3 {
                        px[p] = v;
                    } else {
                        px.fill(v);
                    }
                }
            });
        }
    }
    Ok((w, h, out))
}

/// Saves a picture for Siril, 32 bits a colour: `line(y, rgb triples)`, y from the top.
pub fn write_rgb(path: &Path, w: usize, h: usize, line: impl Fn(usize, &mut [f32]) + Sync) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).map_err(crate::siril::disk)?);
    let n = |v: usize| format!("{v:>20}");
    let cards = [("SIMPLE", format!("{:>20}", "T")), ("BITPIX", format!("{:>20}", -32)), ("NAXIS", n(3)), ("NAXIS1", n(w)), ("NAXIS2", n(h)), ("NAXIS3", n(3)), ("ROWORDER", "'BOTTOM-UP'".into())];
    let mut head: String = cards.iter().map(|(k, v)| format!("{:<80}", format!("{k:<8}= {v}"))).collect();
    head += "END";
    f.write_all(format!("{head:<2880}").as_bytes()).map_err(crate::siril::disk)?;
    const BAND: usize = 128;
    for p in 0..3 {
        // The file counts rows from the bottom.
        for r0 in (0..h).step_by(BAND) {
            let rows = BAND.min(h - r0);
            let mut out = vec![0u8; rows * w * 4];
            out.par_chunks_mut(w * 4).enumerate().for_each(|(i, o)| {
                let mut l = vec![0f32; w * 3];
                line(h - 1 - r0 - i, &mut l);
                for (o, v) in o.chunks_exact_mut(4).zip(l.chunks_exact(3)) {
                    o.copy_from_slice(&v[p].to_be_bytes());
                }
            });
            f.write_all(&out).map_err(crate::siril::disk)?;
        }
    }
    let over = (w * h * 12) % 2880;
    if over > 0 {
        f.write_all(&vec![0; 2880 - over]).map_err(crate::siril::disk)?;
    }
    f.flush().map_err(crate::siril::disk)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A small FITS file: `v(plane, x, y)`, y as the file counts rows.
    pub fn write(path: &Path, w: usize, h: usize, bits: i32, cards: &[(&str, &str)], v: impl Fn(usize, usize, usize) -> f32) {
        let mut b = Vec::new();
        let mut card = |k: &str, v: &str| b.extend_from_slice(format!("{:<80}", format!("{k:<8}= {v:>20}")).as_bytes());
        card("SIMPLE", "T");
        card("BITPIX", &bits.to_string());
        card("NAXIS", "3");
        card("NAXIS1", &w.to_string());
        card("NAXIS2", &h.to_string());
        card("NAXIS3", "3");
        if bits == 16 {
            card("BZERO", "32768");
        }
        cards.iter().for_each(|(k, v)| card(k, v));
        b.extend_from_slice(format!("{:<80}", "END").as_bytes());
        b.resize(b.len().div_ceil(2880) * 2880, b' ');
        for p in 0..3 {
            for y in 0..h {
                for x in 0..w {
                    let f = v(p, x, y);
                    if bits == 16 {
                        b.extend_from_slice(&((f * 65535.0).round() as i32 - 32768).clamp(-32768, 32767).to_be_bytes()[2..]);
                    } else {
                        b.extend_from_slice(&f.to_be_bytes());
                    }
                }
            }
        }
        b.resize(b.len().div_ceil(2880) * 2880, 0);
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn reads_both_ways_up() {
        let p = std::env::temp_dir().join(format!("fr-fits-{}.fit", std::process::id()));
        let val = |c: usize, x: usize, y: usize| (c * 100 + y * 10 + x) as f32 / 400.0;
        for (bits, order, up) in [(16, "'BOTTOM-UP'", true), (-32, "'TOP-DOWN'", false)] {
            write(&p, 5, 7, bits, &[("ROWORDER", order)], val);
            let (w, h, px) = read_rgb(&p).unwrap();
            assert_eq!((w, h), (5, 7));
            for y in 0..7 {
                let fy = if up { 6 - y } else { y };
                for x in 0..5 {
                    for c in 0..3 {
                        let got = f16::from_bits(px[(y * 5 + x) * 3 + c]).to_f32();
                        assert!((got - val(c, x, fy)).abs() < 1e-3, "{bits} {x},{y},{c}: {got}");
                    }
                }
            }
        }
        std::fs::write(&p, b"hello").unwrap();
        assert!(read_rgb(&p).is_err());
        std::fs::remove_file(&p).unwrap();
    }
}
