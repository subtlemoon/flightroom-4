//! Develop settings written to the sidecar (3.x params.js toXmp and develop.rs
//! develop_save): Lightroom's names in crs:, Flightroom's own in fr:, and
//! everything else in the file kept as it was.

use crate::color::js_round;
use crate::params::{sliders, Settings, CURVE_CHANNELS, LINEAR_CURVE};
use flightroom_core::{adobe, xmp};
use std::collections::BTreeMap;

/// What to write: crs: values to set and remove, point curves, and fr: values (empty removes one).
#[derive(Debug, Default, PartialEq)]
pub struct Xmp {
    pub set: BTreeMap<String, String>,
    pub remove: Vec<String>,
    pub seqs: BTreeMap<String, Vec<String>>,
    pub own: BTreeMap<String, String>,
    /// Structured crs: values (Lightroom's mask records), as XML inside the element; empty removes one.
    pub xml: BTreeMap<String, String>,
}

/// JavaScript's Number.prototype.toFixed (ties go away from zero, as JS's do).
pub fn to_fixed(v: f64, d: usize) -> String {
    if !v.is_finite() {
        return format!("{v}");
    }
    if v < 0.0 {
        let t = to_fixed(-v, d);
        return if t.chars().all(|c| c == '0' || c == '.') { t } else { format!("-{t}") };
    }
    // The exact decimal value, then rounded half up by hand.
    let exact = format!("{v:.40}");
    let (int, frac) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes().take(d)).map(|b| b - b'0').collect();
    let next = frac.as_bytes().get(d).map_or(0, |b| b - b'0');
    if next >= 5 {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, 1);
                break;
            }
            i -= 1;
            if digits[i] == 9 {
                digits[i] = 0;
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let n = digits.len() - d;
    let s: String = digits.iter().map(|x| (x + b'0') as char).collect();
    let int = s[..n].trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    if d == 0 {
        int.to_string()
    } else {
        format!("{int}.{}", &s[n..])
    }
}

/// Lightroom's numbers carry their sign: "+0.35", "-20", "0".
fn signed(v: f64, d: usize) -> String {
    let t = to_fixed(v, d);
    let n: f64 = t.parse().unwrap_or(0.0);
    if n > 0.0 {
        format!("+{t}")
    } else if n == 0.0 {
        to_fixed(0.0, d)
    } else {
        t
    }
}

/// Decimals a slider's value is written with (params.js `decimals`).
pub fn decimals(key: &str) -> usize {
    match key {
        "exposure" | "sigmoidContrast" | "sigmoidSkew" | "agxContrast" | "agxSat" | "filmicContrast" => 2,
        "filmicWhiteEv" | "filmicBlackEv" | "sharpenRadius" | "perspRotate" | "perspX" | "perspY" => 1,
        _ => 0,
    }
}

fn tone_mapper(key: &str) -> Option<&'static str> {
    ["sigmoid", "agx", "filmic"].into_iter().find(|p| key.starts_with(p))
}

/// Lightroom's point curve presets.
fn curve_name(c: &[[f64; 2]]) -> &'static str {
    let is = |p: &[[f64; 2]]| c == p;
    if is(&LINEAR_CURVE) {
        "Linear"
    } else if is(&[[0.0, 0.0], [32.0, 22.0], [64.0, 56.0], [128.0, 128.0], [192.0, 196.0], [255.0, 255.0]]) {
        "Medium Contrast"
    } else if is(&[[0.0, 0.0], [32.0, 16.0], [64.0, 50.0], [128.0, 128.0], [192.0, 202.0], [255.0, 255.0]]) {
        "Strong Contrast"
    } else {
        "Custom"
    }
}

/// params.js toXmp, without Retouch layers (4.0 doesn't edit those yet, so they're left as they are).
pub fn to_xmp(s: &Settings) -> Xmp {
    let mut x = Xmp::default();
    let set = &mut x.set;
    let mut put = |k: &str, v: String| {
        set.insert(k.to_string(), v);
    };
    put("Version", "15.0".into());
    put("ProcessVersion", "11.0".into());
    put("HasSettings", "True".into());
    put("AlreadyApplied", "False".into());
    put("WhiteBalance", s.wb.clone());
    put("ToneCurveName2012", curve_name(&s.curves[0]).into());
    put("ConvertToGrayscale", if s.bw { "True" } else { "False" }.into());
    put("AutoLateralCA", if s.remove_ca { "1" } else { "0" }.into());
    put("LensProfileEnable", if s.lens_profile { "1" } else { "0" }.into());
    put("PostCropVignetteStyle", format!("{}", js_round(s.or("vignetteStyle", 1.0)).max(1.0) as i64));
    for sl in sliders() {
        let v = s.g(sl.key);
        if let Some(tm) = tone_mapper(sl.key).filter(|_| sl.own) {
            x.own.insert(sl.crs.into(), if s.tone_map == tm { to_fixed(v, decimals(sl.key)) } else { String::new() });
        } else if sl.own {
            let on = if sl.key == "lookAmount" { !s.look.is_empty() } else { s.g("glow") != 0.0 };
            x.own.insert(sl.crs.into(), if on { format!("{}", js_round(v) as i64) } else { String::new() });
        } else if sl.key == "temp" {
            x.set.insert(sl.crs.into(), format!("{}", js_round(v) as i64));
        } else if sl.key == "sharpenRadius" {
            x.set.insert(sl.crs.into(), signed(v, 1));
        } else if sl.min >= 0.0 {
            x.set.insert(sl.crs.into(), format!("{}", js_round(v) as i64));
        } else {
            x.set.insert(sl.crs.into(), signed(v, decimals(sl.key)));
        }
    }
    match s.profile.as_str() {
        "camera" => {
            x.set.insert("CameraProfile".into(), "Camera Standard".into());
        }
        "standard" => {
            x.set.insert("CameraProfile".into(), "Adobe Standard".into());
        }
        _ => x.remove.push("CameraProfile".into()),
    }
    if s.profile == "standard" || s.profile == "camera" {
        x.remove.push("Look".into());
    }
    if s.lens_profile {
        x.set.insert("LensProfileSetup".into(), "LensDefaults".into());
    }
    match &s.crop {
        Some(c) => {
            for (k, v) in [("HasCrop", "True".to_string()), ("CropLeft", to_fixed(c.left, 6)), ("CropTop", to_fixed(c.top, 6)), ("CropRight", to_fixed(c.right, 6)), ("CropBottom", to_fixed(c.bottom, 6)), ("CropAngle", to_fixed(c.angle, 2)), ("CropConstrainToWarp", if s.constrain_crop { "1" } else { "0" }.to_string())] {
                x.set.insert(k.into(), v);
            }
        }
        None => {
            x.set.insert("HasCrop".into(), "False".into());
            x.remove.extend(["CropLeft", "CropTop", "CropRight", "CropBottom", "CropAngle"].map(String::from));
        }
    }
    for (i, (_, suffix)) in CURVE_CHANNELS.iter().enumerate() {
        let pts = s.curves[i].iter().map(|[a, b]| format!("{}, {}", js_round(*a) as i64, js_round(*b) as i64)).collect();
        x.seqs.insert(format!("ToneCurvePV2012{suffix}"), pts);
    }
    x.own.insert("Profile".into(), if s.profile == "agx" || s.profile == "adobe" { s.profile.clone() } else { String::new() });
    x.own.insert("ToneMap".into(), if s.tone_map != "none" { s.tone_map.clone() } else { String::new() });
    x.own.insert("GlowStyle".into(), if s.g("glow") != 0.0 { format!("{}", s.or("glowStyle", 2.0) as i64) } else { String::new() });
    x.own.insert("Look".into(), s.look.clone());
    x.own.insert("Masks".into(), masks_to_json(&s.masks));
    let dn = s.g("aiDenoise");
    x.own.insert("Denoise".into(), if dn != 0.0 { format!("{}", dn) } else { String::new() });
    if !s.masks.is_empty() || s.masks_owned {
        x.xml = masks_to_crs(&s.masks);
        if !s.masks.is_empty() {
            x.xml.insert("MaskGroupBasedCorrections".into(), String::new());
        }
    }
    x
}

/// A number as JSON writes it from JavaScript (whole numbers without ".0").
fn js_num(v: f64) -> serde_json::Value {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        serde_json::Value::from(v as i64)
    } else {
        serde_json::Value::from(v)
    }
}

/// masks.js masksToJson: Flightroom's own fr:Masks (brush points to 4 decimals).
pub fn masks_to_json(masks: &[serde_json::Value]) -> String {
    use serde_json::Value;
    if masks.is_empty() {
        return String::new();
    }
    let r4 = |v: &Value| js_num((v.as_f64().unwrap_or(0.0) * 1e4).round() / 1e4);
    let out: Vec<Value> = masks
        .iter()
        .map(|m| {
            let mut m = m.clone();
            if let Some(parts) = m.get_mut("parts").and_then(|p| p.as_array_mut()) {
                for p in parts.iter_mut().filter(|p| p["type"] == "brush") {
                    if let Some(strokes) = p.get_mut("strokes").and_then(|v| v.as_array_mut()) {
                        for st in strokes {
                            if let Some(pts) = st.get_mut("pts").and_then(|v| v.as_array_mut()) {
                                for q in pts.iter_mut() {
                                    *q = Value::Array(vec![r4(&q[0]), r4(&q[1])]);
                                }
                            }
                        }
                    }
                }
            }
            m
        })
        .collect();
    serde_json::to_string(&out).unwrap_or_default()
}

/// Lightroom's names for the mask sliders (masks.js LOCAL_SECTIONS `crs`), in order.
const LOCAL_CRS: [(&str, &str); 17] = [
    ("exposure", "LocalExposure2012"),
    ("contrast", "LocalContrast2012"),
    ("highlights", "LocalHighlights2012"),
    ("shadows", "LocalShadows2012"),
    ("whites", "LocalWhites2012"),
    ("blacks", "LocalBlacks2012"),
    ("temp", "LocalTemperature"),
    ("tint", "LocalTint"),
    ("hue", "LocalHue"),
    ("saturation", "LocalSaturation"),
    ("texture", "LocalTexture"),
    ("clarity", "LocalClarity2012"),
    ("dehaze", "LocalDehaze"),
    ("sharpness", "LocalSharpness"),
    ("noise", "LocalLuminanceNoise"),
    ("moire", "LocalMoire"),
    ("defringe", "LocalDefringe"),
];

/// masks.js masksToCrs: Lightroom's own (version 6 to 10) mask records, which
/// current Lightroom still reads: one correction per mask, filed under its
/// first shape's kind.
pub fn masks_to_crs(masks: &[serde_json::Value]) -> BTreeMap<String, String> {
    use crate::masks::adj_of;
    let f6 = |v: f64| to_fixed(v, 6);
    let n = |p: &serde_json::Value, k: &str| p[k].as_f64().unwrap_or(0.0);
    let attrs = |o: &[(&str, String)]| o.iter().map(|(k, v)| format!(" crs:{k}=\"{v}\"")).collect::<String>();
    let truthy = |v: &serde_json::Value| match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Null => false,
        serde_json::Value::Number(x) => x.as_f64().is_some_and(|f| f != 0.0),
        serde_json::Value::String(s) => !s.is_empty(),
        _ => true,
    };
    let mut groups: Vec<(&str, Vec<String>)> = vec![("GradientBasedCorrections", vec![]), ("CircularGradientBasedCorrections", vec![]), ("PaintBasedCorrections", vec![])];
    for m in masks {
        let empty = Vec::new();
        let shapes: Vec<&serde_json::Value> = m["parts"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter(|p| p["type"] != "luminance" && p["type"] != "ai" && p["placed"] != serde_json::Value::Bool(false))
            .collect();
        if shapes.is_empty() {
            continue;
        }
        let mut local: Vec<(&str, String)> = LOCAL_CRS.iter().map(|(k, crs)| (*crs, f6(if *k == "exposure" { adj_of(m, k) / 4.0 } else { adj_of(m, k) / 100.0 }))).collect();
        if m["tint"].is_object() && !truthy(&m["off"]["color"]) {
            local.push(("LocalToningHue", f6(n(&m["tint"], "hue"))));
            local.push(("LocalToningSaturation", f6(n(&m["tint"], "sat") / 100.0)));
        }
        let mut entries = Vec::new();
        for p in &shapes {
            let value = if p["mode"] == "subtract" { 0.0 } else { 1.0 };
            match p["type"].as_str().unwrap_or("") {
                "linear" => entries.push(format!(
                    "<rdf:li{}/>",
                    attrs(&[("What", "Mask/Gradient".into()), ("MaskValue", f6(value)), ("ZeroX", f6(n(p, "x1"))), ("ZeroY", f6(n(p, "y1"))), ("FullX", f6(n(p, "x0"))), ("FullY", f6(n(p, "y0")))])
                )),
                "radial" => {
                    let (cx, cy, rx, ry) = (n(p, "cx"), n(p, "cy"), n(p, "rx"), n(p, "ry"));
                    // As 3.x compares them (a mask without `invert` counts as differing from a part's false).
                    let flipped = m.get("invert") != p.get("invert");
                    entries.push(format!(
                        "<rdf:li{}/>",
                        attrs(&[
                            ("What", "Mask/CircularGradient".into()),
                            ("MaskValue", f6(value)),
                            ("Top", f6(cy - ry)),
                            ("Left", f6(cx - rx)),
                            ("Bottom", f6(cy + ry)),
                            ("Right", f6(cx + rx)),
                            ("Angle", f6(n(p, "angle"))),
                            ("Midpoint", "50".into()),
                            ("Roundness", "0".into()),
                            ("Feather", format!("{}", js_round(n(p, "feather")) as i64)),
                            ("Flipped", if flipped { "true" } else { "false" }.into()),
                        ])
                    ));
                }
                _ => {
                    for st in p["strokes"].as_array().unwrap_or(&empty) {
                        let dabs: String = st["pts"].as_array().unwrap_or(&empty).iter().map(|q| format!("<rdf:li>d {} {}</rdf:li>", f6(q[0].as_f64().unwrap_or(0.0)), f6(q[1].as_f64().unwrap_or(0.0)))).collect();
                        let erase = truthy(&st["erase"]) || p["mode"] == "subtract";
                        entries.push(format!(
                            "<rdf:li{}><crs:Dabs><rdf:Seq>{dabs}</rdf:Seq></crs:Dabs></rdf:li>",
                            attrs(&[
                                ("What", "Mask/Paint".into()),
                                ("MaskValue", f6(if erase { 0.0 } else { 1.0 })),
                                ("Radius", f6(n(st, "size"))),
                                ("Flow", f6(n(st, "flow") / 100.0)),
                                ("CenterWeight", f6(1.0 - n(st, "feather") / 100.0)),
                            ])
                        ));
                    }
                }
            }
        }
        let kind = match shapes[0]["type"].as_str() {
            Some("linear") => 0,
            Some("radial") => 1,
            _ => 2,
        };
        let name: String = m["name"].as_str().unwrap_or("").chars().filter(|c| !"<>&\"".contains(*c)).collect();
        let head = attrs(&[
            ("What", "Correction".into()),
            ("CorrectionAmount", f6(m["amount"].as_f64().unwrap_or(100.0) / 100.0)),
            ("CorrectionActive", if truthy(&m["hidden"]) { "false" } else { "true" }.into()),
            ("CorrectionName", name),
        ]);
        groups[kind].1.push(format!("<rdf:li><rdf:Description{head}{}><crs:CorrectionMasks><rdf:Seq>{}</rdf:Seq></crs:CorrectionMasks></rdf:Description></rdf:li>", attrs(&local), entries.join("")));
    }
    groups.into_iter().map(|(k, list)| (k.to_string(), if list.is_empty() { String::new() } else { format!("<rdf:Seq>{}</rdf:Seq>", list.join("")) })).collect()
}

/// develop_save: the sidecar's text with these settings in it (`old`: what's there now).
pub fn apply(old: Option<String>, x: &Xmp) -> String {
    let base = old.filter(|t| t.contains("<rdf:Description")).unwrap_or_else(xmp::empty);
    // Lightroom's look is set aside while editing, and put back unless it's removed.
    let (base, look) = adobe::split_look(&base);
    let mut doc = xmp::Doc::new(&base);
    for name in &x.remove {
        doc.remove("crs", name);
    }
    for (name, v) in &x.set {
        doc.set_attr("crs", name, v, xmp::CRS_NS);
    }
    for (name, items) in &x.seqs {
        doc.set_seq("crs", name, items, xmp::CRS_NS);
    }
    for (name, inner) in &x.xml {
        doc.set_xml("crs", name, inner, xmp::CRS_NS);
    }
    for (name, v) in &x.own {
        if v.is_empty() {
            doc.remove("fr", name);
        } else {
            doc.set_attr("fr", name, v, xmp::FR_NS);
        }
    }
    match look.filter(|_| !x.remove.iter().any(|n| n == "Look")) {
        Some(look) => adobe::put_look(&doc.text, &look),
        None => doc.text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::TempTint;

    #[test]
    fn numbers_print_as_javascript_does() {
        assert_eq!(to_fixed(0.125, 2), "0.13");
        assert_eq!(to_fixed(1.005, 2), "1.00"); // 1.00499999...
        assert_eq!(to_fixed(-0.001, 2), "0.00");
        assert_eq!(to_fixed(9.999, 2), "10.00");
        assert_eq!(to_fixed(0.5, 0), "1");
        assert_eq!(signed(0.35, 2), "+0.35");
        assert_eq!(signed(-20.0, 0), "-20");
        assert_eq!(signed(-0.0001, 2), "0.00");
    }

    #[test]
    fn settings_come_back_from_the_sidecar() {
        let tt = TempTint { temp: 5200.0, tint: 4.0 };
        let mut s = Settings::defaults(tt, "adobe");
        s.set("exposure", 0.35);
        s.set("contrast", -20.0);
        s.set("hue2", 15.0);
        s.wb = "Custom".into();
        s.set("temp", 6100.4);
        s.curves[0] = vec![[0.0, 0.0], [128.0, 140.0], [255.0, 255.0]];
        let text = apply(None, &to_xmp(&s));
        assert!(text.contains("crs:Exposure2012=\"+0.35\""));
        let saved = flightroom_core::xmp::saved(Some(&text));
        let back = Settings::from_xmp(&saved.settings, &saved.curves, tt, &saved.own, saved.look.as_deref());
        assert_eq!(back.g("exposure"), 0.35);
        assert_eq!(back.g("contrast"), -20.0);
        assert_eq!(back.g("hue2"), 15.0);
        assert_eq!(back.g("temp"), 6100.0);
        assert_eq!(back.curves[0], s.curves[0]);
        assert_eq!(back.profile, "adobe");
        // Written twice: the same text.
        assert_eq!(apply(Some(text.clone()), &to_xmp(&back)), text);
    }

    #[test]
    fn stars_and_other_apps_data_stay() {
        let old = flightroom_core::photolib::set_rating(None, 4);
        let s = Settings::defaults(TempTint { temp: 5000.0, tint: 0.0 }, "adobe");
        let text = apply(Some(old), &to_xmp(&s));
        assert_eq!(flightroom_core::photolib::read_rating(&text), Some(4));
    }
}

/// FR4_TOXMP=<3.x's toXmp answer as JSON> cargo test --release -p flightroom-engine matches_3x_to_xmp -- --ignored
#[cfg(test)]
#[test]
#[ignore]
fn matches_3x_to_xmp() {
    use crate::color::TempTint;
    let want: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(std::env::var("FR4_TOXMP").unwrap()).unwrap()).unwrap();
    let mut s = Settings::defaults(TempTint { temp: 5200.0, tint: 4.0 }, "adobe");
    for (k, v) in [("exposure", 0.35), ("contrast", -20.0), ("hue2", 15.0), ("temp", 6100.4), ("sharpenRadius", 1.25), ("perspRotate", -0.05), ("agxContrast", 1.234), ("glow", 12.0), ("glowRange", 40.6), ("vignette", -7.5)] {
        s.set(k, v);
    }
    s.wb = "Custom".into();
    s.tone_map = "agx".into();
    s.curves[0] = vec![[0.0, 0.0], [128.0, 140.0], [255.0, 255.0]];
    s.masks = want["masks"].as_array().cloned().unwrap_or_default();
    s.set("aiDenoise", 40.0);
    let x = to_xmp(&s);
    let got = serde_json::json!({ "set": x.set, "remove": x.remove, "seqs": x.seqs, "own": x.own, "xml": x.xml });
    let mut bad = Vec::new();
    for part in ["set", "own", "seqs", "xml"] {
        let (w, g) = (want[part].as_object().unwrap(), got[part].as_object().unwrap());
        for (k, v) in w {
            if g.get(k) != Some(v) {
                bad.push(format!("{part}.{k}: 3.x {v}, 4.0 {:?}", g.get(k)));
            }
        }
        for k in g.keys().filter(|k| !w.contains_key(*k)) {
            bad.push(format!("{part}.{k}: only in 4.0"));
        }
    }
    assert_eq!(want["remove"], got["remove"], "remove");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
