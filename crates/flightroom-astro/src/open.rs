//! Opens one photo for the Astro tab: any file becomes Siril's `f.fit` (full
//! size) and `p.fit` (small, for quick edits) in its folder, upright.

use crate::siril::{disk, News, Siril};
use crate::stack::{kind, turn_cmd, turn_of, Kind};
use crate::Cancel;
use half::f16;
use rayon::prelude::*;
use std::path::Path;

/// The small picture's long side.
pub const SMALL: usize = 1800;

pub struct Opened {
    /// Straight from the camera or a stack: dark until it's stretched.
    pub linear: bool,
    /// Full size, upright.
    pub w: usize,
    pub h: usize,
}

pub fn open(s: &mut Siril, path: &Path, cancel: &Cancel, at: &mut dyn FnMut(f32)) -> Result<Opened, String> {
    for f in ["f.fit", "p.fit"] {
        let _ = std::fs::remove_file(s.dir.join(f));
    }
    let k = kind(path);
    let fits = crate::fits::is_fits(&flightroom_core::photolib::ext_of(&path.to_string_lossy()));
    let raw = matches!(k, Kind::Raw | Kind::Bayer);
    let inbox = s.dir.join("in");
    if inbox.exists() {
        std::fs::remove_dir_all(&inbox).map_err(disk)?;
    }
    let mut c: Vec<String> = Vec::new();
    if raw || fits {
        crate::stack::gather(&[path.to_path_buf()], &inbox, cancel)?;
        c.extend(["cd in".into(), format!("convert x{}", if raw { " -debayer" } else { "" }), "load x_00001".into(), "mirrorx -bottomup".into()]);
    } else {
        std::fs::create_dir_all(&inbox).map_err(disk)?;
        picture(path, &inbox.join("x.fit"))?;
        c.extend(["cd in".into(), "load x".into()]);
    }
    if cancel.on() {
        return Err(crate::STOPPED.into());
    }
    if !fits {
        c.extend(turn_cmd(turn_of(path)));
    }
    c.extend(["save ../f".into(), "cd ..".into()]);
    let r = s.run(&c, cancel, &mut |n| if let News::Part(p) = n { at(p) });
    let _ = std::fs::remove_dir_all(&inbox);
    r?;
    let hd = crate::fits::Header::read(&s.dir.join("f.fit"))?;
    let (w, h) = (hd.num("NAXIS1").unwrap_or(0.0) as usize, hd.num("NAXIS2").unwrap_or(0.0) as usize);
    let shrink = if w.max(h) > SMALL { format!("resample -maxdim={SMALL} -interp=area") } else { String::new() };
    s.run(&[vec!["load f".to_string()], vec![shrink], vec!["save p".into()]].concat().into_iter().filter(|c| !c.is_empty()).collect::<Vec<_>>(), cancel, &mut |_| {})?;
    let linear = raw || {
        // A finished picture's sky isn't this dark.
        let (_, _, px) = crate::fits::read_rgb(&s.dir.join("p.fit"))?;
        let mut v: Vec<f32> = px.iter().step_by(px.len() / 60_000 + 1).map(|v| f16::from_bits(*v).to_f32()).collect();
        let deep = fits || matches!(flightroom_core::photolib::ext_of(&path.to_string_lossy()).as_str(), ".tif" | ".tiff" | ".png");
        deep && crate::maths::median(&mut v) < 0.05
    };
    Ok(Opened { linear, w, h })
}

/// A finished picture (JPEG, TIFF, HEIC...) as a FITS file in sRGB.
fn picture(from: &Path, to: &Path) -> Result<(), String> {
    let ext = flightroom_core::photolib::ext_of(&from.to_string_lossy());
    let bytes = std::fs::read(from).map_err(|e| e.to_string())?;
    let pic = flightroom_core::formats::decode_deep(&bytes, &ext)?;
    drop(bytes);
    // Flat patches of exactly one value break Siril's noise reduction (whole
    // blocks turn to garbage), and 8-bit files are full of them: noise far
    // below what can be seen fills in what lies between the steps.
    let step = if pic.rgb.par_iter().all(|v| v % 257 == 0) { 1.0 / 255.0 } else { 1.0 / 65535.0 };
    let conv = pic.icc.as_deref().and_then(to_srgb);
    let (w, h) = (pic.w, pic.h);
    crate::fits::write_rgb(to, w, h, |y, line| {
        for (x, o) in line.chunks_exact_mut(3).enumerate() {
            let i = (y * w + x) * 3;
            let p = [pic.rgb[i], pic.rgb[i + 1], pic.rgb[i + 2]];
            let v = match &conv {
                Some(c) => c(p),
                None => p.map(|v| v as f32 / 65535.0),
            };
            for c in 0..3 {
                o[c] = (v[c] + (noise((i + c) as u64) - 0.5) * step).clamp(0.0, 1.0);
            }
        }
    })
}

/// 0..1, the same each time for a place.
fn noise(i: u64) -> f32 {
    let mut z = i.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

type Convert = Box<dyn Fn([u16; 3]) -> [f32; 3] + Sync>;

/// From a file's colour profile to sRGB; None when it is sRGB.
fn to_srgb(icc: &[u8]) -> Option<Convert> {
    use flightroom_core::icc;
    let (from, to) = (icc::read(Some(icc)), icc::srgb());
    let (a, b) = (from.to_xyz, icc::from_xyz(&to));
    let m: [f32; 9] = std::array::from_fn(|i| (0..3).map(|k| b[i / 3 * 3 + k] * a[k * 3 + i % 3]).sum());
    let one = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let same = m.iter().zip(one).all(|(a, b)| (a - b).abs() < 0.01) && [8000, 32768, 52000].iter().all(|&i| (0..3).all(|c| (from.curves[c][i] - to.curves[c][i]).abs() < 0.005));
    if same {
        return None;
    }
    let enc = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    };
    Some(Box::new(move |p| {
        let l: [f32; 3] = std::array::from_fn(|c| from.curves[c][p[c] as usize]);
        std::array::from_fn(|r| enc(m[r * 3] * l[0] + m[r * 3 + 1] * l[1] + m[r * 3 + 2] * l[2]))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Upright whichever way the camera was held, and noise reduction works on 8-bit files.
    #[test]
    #[ignore]
    fn opens_pictures() {
        let mut s = crate::siril::for_tests().expect("FR4_SIRIL");
        let go = Cancel::default();
        // Dark, but for its top left corner.
        let (w, h) = (400usize, 300usize);
        let px: Vec<u8> = (0..w * h).flat_map(|i| if i % w < 60 && i / w < 60 { [200, 100, 50] } else { [40 + (i % w / 50) as u8; 3] }).collect();
        for (n, o) in [(1u8, (0usize, 0usize)), (6, (1, 0)), (3, (1, 1)), (8, (0, 1))] {
            let p = s.dir.join(format!("t{n}.jpg"));
            let mut e = jpeg_encoder::Encoder::new_file(&p, 95).unwrap();
            let mut x = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
            x.extend([n, 0, 0, 0, 0, 0, 0]);
            e.add_app_segment(1, &x).unwrap();
            e.encode(&px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
            let r = open(&mut s, &p, &go, &mut |_| {}).unwrap();
            assert_eq!((r.w, r.h, r.linear), if n > 4 { (h, w, false) } else { (w, h, false) });
            let (w, h, px) = crate::fits::read_rgb(&s.dir.join("f.fit")).unwrap();
            let at = |x: usize, y: usize| f16::from_bits(px[(y * w + x) * 3]).to_f32();
            let lit = [(20, 20, 0, 0), (w - 20, 20, 1, 0), (20, h - 20, 0, 1), (w - 20, h - 20, 1, 1)].iter().find(|c| at(c.0, c.1) > 0.6).map(|c| (c.2, c.3));
            assert_eq!(lit, Some(o), "orientation {n}");
        }
        s.run(&["load p".into(), "denoise -mod=1".into(), "save d".into()], &go, &mut |_| {}).unwrap();
        let read = |n: &str| crate::fits::read_rgb(&s.dir.join(n)).unwrap().2.iter().map(|v| f16::from_bits(*v).to_f32()).collect::<Vec<f32>>();
        let worst = read("p.fit").iter().zip(read("d.fit")).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst < 0.15, "denoise is off by {worst}");
        // Real photos, if any: FR4_PHOTOS=<files, split by |>
        for p in std::env::var("FR4_PHOTOS").iter().flat_map(|v| v.split('|')) {
            let t = std::time::Instant::now();
            let r = open(&mut s, Path::new(p), &go, &mut |_| {}).unwrap_or_else(|e| panic!("{p}: {e}"));
            eprintln!("{p}: {}x{} linear {} in {:?}", r.w, r.h, r.linear, t.elapsed());
            if let Ok(o) = std::env::var("FR4_OUT") {
                let st = crate::steps::Steps { stretch: if r.linear { "auto" } else { "none" }.into(), ..Default::default() };
                let (f, _) = crate::steps::Chain::new("p", true).run(&mut s, &st, &go, &mut |_, _| {}).unwrap();
                let (w, h, px) = crate::nebula::Nebula::new(crate::doc::Doc::open(&f).unwrap()).full(&Default::default(), &mut |_| {});
                crate::doc::save(&Path::new(&o).join(format!("open-{}.jpg", Path::new(p).file_stem().unwrap().to_string_lossy())), w, h, px, Some(90)).unwrap();
            }
        }
    }
}
