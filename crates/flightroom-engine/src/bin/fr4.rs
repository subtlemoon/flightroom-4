//! Flightroom 4.0's command-line tool (stage 1: no window yet).
//!
//!   fr4 inputs <photo> [<sidecar.xmp>] <out dir>
//!       What 3.x's Develop gets for a photo: info.json (as develop_open
//!       answers) and overview.frim (the whole photo, 2048 px, as export reads it).
//!   fr4 replay <case.json>...
//!       Runs 3.x's recorded drawing calls (parity/record.mjs) on wgpu and
//!       compares the pictures read back.
//!   fr4 export <photo> [<sidecar.xmp>] <out.jpg> [edge] [quality]
//!       Develops and exports a RAW file with its sidecar's settings, as 3.x's
//!       Export does (long edge in pixels, 0 = full size; quality 10-100).
//!   fr4 region <photo> <x> <y> <w> <h> <ow> <oh> <out.frim>
//!       A part of the photo, demosaiced, as 3.x's develop/region answers.
//!   fr4 check <case.json>...
//!       Draws the recorded cases with 4.0's own renderer (inputs from
//!       <case dir>/../in) and compares the draws and the pictures with 3.x's.

use flightroom_core::{adobe, raw, xmp};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let res = match args.first().map(String::as_str) {
        Some("inputs") if args.len() >= 3 => {
            let (xmp_path, out) = if args.len() >= 4 { (Some(PathBuf::from(&args[2])), PathBuf::from(&args[3])) } else { (None, PathBuf::from(&args[2])) };
            inputs(Path::new(&args[1]), xmp_path.as_deref(), &out)
        }
        Some("replay") if args.len() >= 2 => replay(&args[1..]),
        Some("check") if args.len() >= 2 => check(&args[1..]),
        Some("export") if args.len() >= 3 => export(&args[1..]),
        Some("region") if args.len() == 9 => region(&args[1..]),
        _ => Err("usage: fr4 inputs <photo> [<sidecar.xmp>] <out dir>\n       fr4 replay <case.json>... (3.x's recorded calls, on wgpu)\n       fr4 check <case.json>... (4.0's renderer against 3.x's recordings)\n       fr4 export <photo> [<sidecar.xmp>] <out.jpg> [edge] [quality]\n       fr4 region <photo> <x> <y> <w> <h> <ow> <oh> <out.frim>".into()),
    };
    if let Err(e) = res {
        eprintln!("fr4: {e}");
        std::process::exit(1);
    }
}

/// develop_open's answer for a photo (src-tauri develop.rs Opened), with
/// nothing denoised. Serialized the same way, so the numbers read the same.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    width: usize,
    height: usize,
    orientation: u32,
    as_shot: [f32; 3],
    matrices: Vec<(f32, [f32; 9])>,
    camera: String,
    #[serde(flatten)]
    saved: xmp::Saved,
    adobe: adobe::Adobe,
    denoised: bool,
    lens: Option<flightroom_core::lens::Lens>,
    rendered: bool,
    psd: Option<serde_json::Value>,
}

pub fn info(r: &raw::Raw, path: &Path, sidecar: Option<&str>) -> Info {
    let cameras = adobe::camera_names(&r.make, &r.model, &r.exif_model);
    let looks = std::env::temp_dir().join("fr4-looks");
    Info {
        width: r.w,
        height: r.h,
        orientation: raw::orientation(path),
        as_shot: r.wb,
        matrices: r.matrices.clone(),
        camera: format!("{} {}", r.make, r.model),
        saved: xmp::saved(sidecar),
        adobe: adobe::for_camera(&cameras, sidecar, &looks),
        denoised: false,
        lens: r.lens.clone(),
        rendered: r.rendered(),
        psd: None,
    }
}

fn inputs(photo: &Path, sidecar: Option<&Path>, out: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let r = raw::Raw::decode_raw(photo, String::new())?;
    let text = match sidecar {
        Some(p) => Some(std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?),
        None => None,
    };
    let info = info(&r, photo, text.as_deref());
    std::fs::write(out.join("info.json"), serde_json::to_vec_pretty(&info).unwrap()).map_err(|e| e.to_string())?;
    let (w, h, data) = r.overview(2048, None);
    std::fs::write(out.join("overview.frim"), raw::frame(w, h, &data)).map_err(|e| e.to_string())?;
    eprintln!("{}: {}x{} sensor, overview {w}x{h}", photo.display(), r.w, r.h);
    Ok(())
}

fn replay(cases: &[String]) -> Result<(), String> {
    let gpu = flightroom_engine::gpu::Gpu::new(std::env::var("FR4_SOFTWARE").is_ok())?;
    eprintln!("graphics: {}", gpu.adapter_name);
    let mut worst = 0f32;
    for c in cases {
        let path = Path::new(c);
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(path).map_err(|e| format!("{c}: {e}"))?).map_err(|e| e.to_string())?;
        let bin = std::fs::read(path.with_extension("bin")).map_err(|e| e.to_string())?;
        let log = json["log"].as_array().ok_or("no log")?;
        let t = std::time::Instant::now();
        let diffs = flightroom_engine::replay::replay(&gpu, log, &bin)?;
        for d in &diffs {
            worst = worst.max(d.max);
            println!(
                "{}: {}x{} read, max diff {}, {:.4}% values differ, {:.4}% by more than 1 ({} ms)",
                path.file_stem().unwrap().to_string_lossy(),
                d.w,
                d.h,
                d.max,
                100.0 * d.changed as f64 / d.total.max(1) as f64,
                100.0 * d.over_one as f64 / d.total.max(1) as f64,
                t.elapsed().as_millis()
            );
            if !d.got_u8.is_empty() {
                std::fs::write(path.with_extension("fr4.rgba"), &d.got_u8).map_err(|e| e.to_string())?;
            }
        }
    }
    println!("worst: {worst}");
    Ok(())
}

fn check(cases: &[String]) -> Result<(), String> {
    let gpu = flightroom_engine::gpu::Gpu::new(std::env::var("FR4_SOFTWARE").is_ok())?;
    eprintln!("graphics: {}", gpu.adapter_name);
    let tol: u32 = std::env::var("FR4_TOL").ok().and_then(|t| t.parse().ok()).unwrap_or(2);
    let mut bad = 0;
    for c in cases {
        let path = Path::new(c);
        let rec: serde_json::Value = serde_json::from_slice(&std::fs::read(path).map_err(|e| format!("{c}: {e}"))?).map_err(|e| e.to_string())?;
        let bin = std::fs::read(path.with_extension("bin")).map_err(|e| e.to_string())?;
        let want = std::fs::read(path.with_extension(if rec["export"].as_bool().unwrap_or(false) { "rgb" } else { "rgba" })).map_err(|e| e.to_string())?;
        let inputs = path.parent().unwrap_or(Path::new(".")).join("../in");
        let name = path.file_stem().unwrap().to_string_lossy();
        let r = flightroom_engine::parity::check(&gpu, &rec, &bin, &want, &inputs, tol)?;
        let n = r.pixels.len().max(1) as f64;
        println!(
            "{name}: {}x{} in {} ms, max diff {}, {:.4}% values differ, {:.4}% by more than 1 (means within {:.2} levels, detail {:.1}%); {} call differences",
            r.w,
            r.h,
            r.ms,
            r.max,
            100.0 * r.changed as f64 / n,
            100.0 * r.over_one as f64 / n,
            r.mean,
            100.0 * r.detail,
            r.calls.len()
        );
        for d in r.calls.iter().take(12) {
            println!("    {d}");
        }
        if !r.calls.is_empty() {
            bad += 1;
        }
        std::fs::write(path.with_extension("own.rgba"), &r.pixels).map_err(|e| e.to_string())?;
    }
    println!("{bad} of {} cases drew differently", cases.len());
    Ok(())
}

/// The sidecar next to a photo (name.xmp or name.ext.xmp), if there is one.
fn sidecar_of(photo: &Path) -> Option<PathBuf> {
    let a = photo.with_extension("xmp");
    let b = PathBuf::from(format!("{}.xmp", photo.display()));
    [a, b].into_iter().find(|p| p.exists())
}

fn export(args: &[String]) -> Result<(), String> {
    use flightroom_engine::{color, export, info::Info, params::Settings, render};
    let photo = Path::new(&args[0]);
    let is_xmp = |a: &String| a.to_ascii_lowercase().ends_with(".xmp");
    let (side, rest) = if args.len() >= 3 && is_xmp(&args[1]) { (Some(PathBuf::from(&args[1])), &args[2..]) } else { (sidecar_of(photo), &args[1..]) };
    let out = PathBuf::from(&rest[0]);
    let edge: f64 = rest.get(1).map(|e| e.parse().map_err(|_| "bad edge")).transpose()?.unwrap_or(0.0);
    let quality: u8 = rest.get(2).map(|q| q.parse().map_err(|_| "bad quality")).transpose()?.unwrap_or(92);
    let t = std::time::Instant::now();
    let r = raw::Raw::decode_raw(photo, String::new())?;
    let text = match &side {
        Some(p) => Some(std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?),
        None => None,
    };
    // Through JSON, so every number is what 3.x's window gets.
    let info = Info::parse(&serde_json::to_string(&info(&r, photo, text.as_deref())).unwrap())?;
    let as_shot = color::as_shot_temp_tint(info.as_shot, &info.matrices);
    let sv = &info.saved;
    let s = Settings::from_xmp(&sv.settings, &sv.curves, as_shot, &sv.own, sv.look.as_deref());
    let gpu = flightroom_engine::gpu::Gpu::new(std::env::var("FR4_SOFTWARE").is_ok())?;
    eprintln!("graphics: {}; decoded in {} ms", gpu.adapter_name, t.elapsed().as_millis());
    let mut ren = render::Renderer::new(&gpu, false);
    let (w, h, data) = r.overview(2048, None);
    ren.set_source(render::Source { w: w as u32, h: h as u32, data });
    let pic = export::export(&mut ren, &info, &s, edge, gpu.max_tex, &mut &r, |i, n| eprint!("\rtile {i} of {n}"))?;
    eprintln!();
    let jpg = export::jpeg(&pic, quality)?;
    std::fs::write(&out, jpg).map_err(|e| format!("{}: {e}", out.display()))?;
    eprintln!("{}: {}x{} in {} ms", out.display(), pic.w, pic.h, t.elapsed().as_millis());
    Ok(())
}

fn region(args: &[String]) -> Result<(), String> {
    use flightroom_engine::export::Regions;
    let r = raw::Raw::decode_raw(Path::new(&args[0]), String::new())?;
    let n: Vec<usize> = args[1..7].iter().map(|a| a.parse::<f64>().map(|v| v.max(0.0) as usize).map_err(|_| format!("bad number {a}"))).collect::<Result<_, _>>()?;
    let f = (&r).part(n[0], n[1], n[2], n[3], n[4], n[5])?;
    std::fs::write(&args[7], raw::frame(f.w as usize, f.h as usize, &f.data)).map_err(|e| e.to_string())
}
