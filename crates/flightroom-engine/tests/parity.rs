//! The stage 1 gate: 4.0's renderer draws what 3.x draws. Needs recordings
//! (parity/record.mjs) and the photos: set FR4_DATA to the folder holding
//! photos/, in/ and rec/ (skipped without it). On a software GPU, add FR4_SOFTWARE=1.

use flightroom_engine::{gpu::Gpu, parity};
use std::path::PathBuf;

#[test]
fn draws_what_3x_draws() {
    let Ok(data) = std::env::var("FR4_DATA") else {
        eprintln!("FR4_DATA not set: parity skipped");
        return;
    };
    let data = PathBuf::from(data);
    let gpu = Gpu::new(std::env::var("FR4_SOFTWARE").is_ok()).expect("graphics");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(data.join("rec")).unwrap().filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    cases.sort();
    // FR4_CASES=a,b: only the cases whose names contain one of these.
    if let Ok(only) = std::env::var("FR4_CASES") {
        let only: Vec<&str> = only.split(',').collect();
        cases.retain(|c| only.iter().any(|o| c.file_stem().unwrap().to_string_lossy().contains(o)));
    }
    assert!(!cases.is_empty(), "no recordings in {}", data.join("rec").display());
    let mut failed = Vec::new();
    for c in &cases {
        let rec: serde_json::Value = serde_json::from_slice(&std::fs::read(c).unwrap()).unwrap();
        let export = rec["export"].as_bool().unwrap_or(false);
        let bin = std::fs::read(c.with_extension("bin")).unwrap();
        let want = std::fs::read(c.with_extension(if export { "rgb" } else { "rgba" })).unwrap();
        let r = parity::check(&gpu, &rec, &bin, &want, &data.join("in"), 2).unwrap();
        let name = c.file_stem().unwrap().to_string_lossy().to_string();
        // FR4_SAVE=1: 4.0's picture beside 3.x's, for looking at the differences.
        if std::env::var("FR4_SAVE").is_ok() {
            std::fs::write(c.with_extension("fr4.rgba"), &r.pixels).unwrap();
        }
        let mask_grain = rec["s"]["masks"].as_array().is_some_and(|ms| ms.iter().any(|m| m["hidden"] != true && m["adj"]["grain"].as_f64().unwrap_or(0.0) > 0.0));
        let grain = rec["s"]["grain"].as_f64().unwrap_or(0.0) > 0.0 || mask_grain;
        // Within one 8-bit step (a handful of pixels in 10 million may be 2-3 off: deep night shadows,
        // where two chips' float rounding meets noise reduction); grain, a sine hash each chip
        // computes its own way, statistically.
        // Retouch layers chain many 8-bit passes (as 3.x does), so two chips' rounding shows
        // along stroke edges, and a pencil dab's edge pixel can flip: alike on average, and
        // hardly a pixel in 100,000 more than 16 steps off.
        let layers = [&rec["s"]["layers"], &rec["set"]["layers"]].iter().any(|v| v.as_array().is_some_and(|l| !l.is_empty()));
        let wanted: Vec<u8> = if export { want.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect() } else { want.clone() };
        let far = r.pixels.chunks_exact(4).zip(wanted.chunks_exact(4)).filter(|(a, b)| (0..3).any(|c| (a[c] as i32 - b[c] as i32).abs() > 16)).count();
        // Type is drawn from the font files by each version's own rasteriser: its edges differ.
        let text = rec["set"]["layers"].as_array().is_some_and(|l| l.iter().any(|l| l["kind"] == "text"));
        let pixels_ok = if layers {
            r.mean < 0.3 && r.detail < 0.01 && (text || far * 100_000 <= r.pixels.len() / 4)
        } else if grain { r.mean < 0.75 && r.detail < 0.03 } else { r.max <= 4 && r.over_one * 100_000 <= r.pixels.len() };
        eprintln!("{name}: max {} over one {} mean {:.2} detail {:.3}, {} differences", r.max, r.over_one, r.mean, r.detail, r.calls.len());
        if !r.calls.is_empty() || !pixels_ok {
            failed.push(format!("{name}: max {} mean {:.2} detail {:.3} {:?}", r.max, r.mean, r.detail, r.calls.iter().take(3).collect::<Vec<_>>()));
        }
    }
    assert!(failed.is_empty(), "{} of {} cases differ:\n{}", failed.len(), cases.len(), failed.join("\n"));
}
