//! Kit checks against 3.x's compat.js: 309 kits (3.x's seed and own kits, and
//! random ones) recorded with 3.x (tests/gearparity.json.gz).
use flightroom_core::compat::{apply_resolved, check_kit};
use serde_json::Value;
use std::io::Read;

#[test]
fn kit_checks_match_3x() {
    let mut text = String::new();
    flate2::read::GzDecoder::new(&include_bytes!("gearparity.json.gz")[..]).read_to_string(&mut text).unwrap();
    let rec: Value = serde_json::from_str(&text).unwrap();
    let cat: Value = serde_json::from_str(include_str!("../data/catalog.json")).unwrap();
    let mut gear: Vec<Value> = cat["gear"].as_array().unwrap().clone();
    for g in &mut gear {
        if let Some(fw) = rec["firmware"].get(g["id"].as_str().unwrap()) {
            g["firmware"] = fw.clone();
        }
    }
    let mut bad = 0;
    for (i, c) in rec["cases"].as_array().unwrap().iter().enumerate() {
        let apps: Option<Vec<String>> = c["settings"]["apps"].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect());
        let mut r = check_kit(&c["preset"], &gear, apps.as_deref());
        if i % 5 == 0 && !r.checks.is_empty() {
            let k = r.checks[0].key();
            r = apply_resolved(r, &[k]);
        }
        let want = &c["result"];
        let mine = serde_json::json!({
            "overall": r.overall,
            "counts": r.counts,
            "checks": r.checks.iter().map(|c| serde_json::json!({ "level": c.level, "category": c.category, "title": c.title, "detail": c.detail, "resolved": c.resolved })).collect::<Vec<_>>(),
            "matrix": r.matrix,
            "resolvedCount": r.resolved_count,
        });
        let theirs = serde_json::json!({
            "overall": want["overall"],
            "counts": want["counts"],
            "checks": want["checks"].as_array().unwrap().iter().map(|c| serde_json::json!({ "level": c["level"], "category": c["category"], "title": c["title"], "detail": c["detail"], "resolved": c.get("resolved").cloned().unwrap_or(Value::Bool(false)) })).collect::<Vec<_>>(),
            "matrix": want["matrix"],
            "resolvedCount": want.get("resolvedCount").cloned().unwrap_or(serde_json::json!(0)),
        });
        if mine != theirs {
            bad += 1;
            if bad <= 3 {
                let (a, b) = (serde_json::to_string_pretty(&mine).unwrap(), serde_json::to_string_pretty(&theirs).unwrap());
                for (x, y) in a.lines().zip(b.lines()) {
                    if x != y {
                        eprintln!("case {i}: mine {x}\n        3.x  {y}");
                        break;
                    }
                }
            }
        }
    }
    assert_eq!(bad, 0, "{bad} kits differ from 3.x");
}
