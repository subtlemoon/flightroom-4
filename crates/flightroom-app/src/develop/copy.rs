//! Copy Settings, Paste and presets (3.x develop/copy.js, components/copy.jsx):
//! which parts of a photo's settings travel, grouped as in Lightroom's Copy
//! Settings dialog. Parts are kept as 3.x keeps them (JSON with 3.x's names), so
//! presets come over from 3.x as they are.

use flightroom_engine::color::TempTint;
use flightroom_engine::params::{sliders, Settings};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// (id, label, checked to begin with)
pub const COPY_GROUPS: &[(&str, &str, bool)] = &[
    ("wb", "White Balance", true),
    ("tone", "Basic Tone", true),
    ("tonemap", "Tone Mapping", true),
    ("presence", "Presence", true),
    ("profile", "Profile, Look and Treatment", true),
    ("curve", "Tone Curve", true),
    ("color", "Color Mixer", true),
    ("grading", "Color Grading", true),
    ("sharpen", "Sharpening", true),
    ("nr", "Noise Reduction", true),
    ("aiDenoise", "AI Denoise", false),
    ("lens", "Lens Corrections", true),
    ("transform", "Transform", true),
    ("vignette", "Vignetting", true),
    ("grain", "Grain", true),
    ("glow", "Glow", true),
    ("calibration", "Calibration", true),
    ("masks", "Masking", false),
    ("crop", "Crop", false),
];

pub fn default_groups() -> Vec<String> {
    COPY_GROUPS.iter().filter(|g| g.2).map(|g| g.0.to_string()).collect()
}

fn prefixed(p: &str) -> Vec<String> {
    sliders().iter().filter(|s| s.key.starts_with(p)).map(|s| s.key.to_string()).collect()
}

/// The settings a group carries (3.x names).
pub fn group_keys(id: &str) -> Vec<String> {
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match id {
        "wb" => list(&["wb", "temp", "tint"]),
        "tone" => list(&["exposure", "contrast", "highlights", "shadows", "whites", "blacks"]),
        "tonemap" => {
            let mut v = list(&["toneMap"]);
            for p in ["sigmoid", "agx", "filmic"] {
                v.extend(prefixed(p));
            }
            v
        }
        "presence" => list(&["texture", "clarity", "dehaze", "vibrance", "saturation"]),
        "profile" => list(&["profile", "bw", "look", "lookAmount"]),
        "curve" => {
            let mut v = super::section_keys("curve");
            v.extend(list(&["curve", "curveR", "curveG", "curveB"]));
            v
        }
        "color" | "grading" | "calibration" => super::section_keys(id),
        "sharpen" => prefixed("sharpen"),
        "nr" => prefixed("nr"),
        "aiDenoise" => list(&["aiDenoise"]),
        "lens" => {
            let mut v = super::section_keys("lens");
            v.extend(list(&["removeCA", "lensProfile"]));
            v
        }
        "transform" => super::section_keys("transform"),
        "vignette" => {
            let mut v = list(&["vignetteStyle"]);
            v.extend(prefixed("vignette"));
            v
        }
        "grain" => prefixed("grain"),
        "glow" => {
            let mut v = list(&["glowStyle"]);
            v.extend(prefixed("glow"));
            v
        }
        "masks" => list(&["masks", "masksOwned"]),
        "crop" => list(&["crop", "constrainCrop"]),
        _ => Vec::new(),
    }
}

/// One setting as 3.x writes it in a copy or preset.
fn value_of(s: &Settings, k: &str) -> Option<Value> {
    let curve = |i: usize| json!(s.curves[i]);
    Some(match k {
        "wb" => json!(s.wb),
        "profile" => json!(s.profile),
        "look" => json!(s.look),
        "toneMap" => json!(s.tone_map),
        "bw" => json!(s.bw),
        "removeCA" => json!(s.remove_ca),
        "lensProfile" => json!(s.lens_profile),
        "constrainCrop" => json!(s.constrain_crop),
        "curve" => curve(0),
        "curveR" => curve(1),
        "curveG" => curve(2),
        "curveB" => curve(3),
        "crop" => s.crop.map_or(Value::Null, |c| json!({ "left": c.left, "top": c.top, "right": c.right, "bottom": c.bottom, "angle": c.angle, "aspect": c.aspect })),
        "masks" => Value::Array(s.masks.clone()),
        "masksOwned" => json!(s.masks_owned),
        _ => json!(*s.n.get(k)?),
    })
}

/// The chosen parts of a photo's settings.
pub fn pick(s: &Settings, groups: &[String]) -> Map<String, Value> {
    let mut out = Map::new();
    for g in groups {
        for k in group_keys(g) {
            if let Some(v) = value_of(s, &k) {
                out.insert(k, v);
            }
        }
    }
    out
}

/// A fresh id for a mask or mask part (as masks.js newId).
fn new_id(seq: &mut u64) -> String {
    *seq += 1;
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    format!("{}{}", super::masking::base36(ms), super::masking::base36(*seq + 1000))
}

/// Settings with `part` put on top. "As Shot" white balance means this photo's
/// own as-shot colour (when known), not the copied one's. Masks get new ids so
/// the same mask on two photos stays two masks.
pub fn apply_to(old: &Settings, part: &Map<String, Value>, as_shot: Option<TempTint>) -> Settings {
    let mut s = old.clone();
    let _ = s.apply(&Value::Object(part.clone()));
    if part.get("wb").and_then(Value::as_str) == Some("As Shot") {
        if let Some(a) = as_shot {
            s.set("temp", a.temp);
            s.set("tint", a.tint);
        }
    }
    if let Some(ms) = part.get("masks").and_then(Value::as_array) {
        let mut seq = 0;
        s.masks = ms
            .iter()
            .map(|m| {
                let mut m = m.clone();
                m["id"] = json!(new_id(&mut seq));
                if let Some(parts) = m["parts"].as_array_mut() {
                    for p in parts {
                        p["id"] = json!(new_id(&mut seq));
                    }
                }
                m
            })
            .collect();
        if !ms.is_empty() {
            s.masks_owned = true;
        }
    }
    s
}

/// A sidecar's text with `part` put on its settings, for a photo that isn't
/// open (its as-shot colour isn't known without decoding, so "As Shot" is
/// written as just that, as 3.x does).
pub fn paste_into_sidecar(old: Option<String>, part: &Map<String, Value>) -> String {
    let sv = flightroom_core::xmp::saved(old.as_deref());
    let none = TempTint { temp: 0.0, tint: 0.0 };
    let base = Settings::from_xmp(&sv.settings, &sv.curves, none, &sv.own, sv.look.as_deref());
    let mut x = flightroom_engine::save::to_xmp(&apply_to(&base, part, None));
    if x.set.get("WhiteBalance").map(String::as_str) == Some("As Shot") {
        x.set.remove("Temperature");
        x.set.remove("Tint");
        x.remove.extend(["Temperature".to_string(), "Tint".to_string()]);
    }
    flightroom_engine::save::apply(old, &x)
}

/// What a copy or preset holds, for its tooltip.
pub fn describe(groups: &[String]) -> String {
    COPY_GROUPS.iter().filter(|g| groups.iter().any(|x| x == g.0)).map(|g| g.1).collect::<Vec<_>>().join(", ")
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Preset {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub groups: Vec<String>,
    pub part: Map<String, Value>,
}

fn built(id_prefix: &str, name: &str, part: Value) -> Preset {
    let part = part.as_object().cloned().unwrap_or_default();
    let groups = COPY_GROUPS.iter().filter(|g| group_keys(g.0).iter().any(|k| part.contains_key(k))).map(|g| g.0.to_string()).collect();
    Preset { id: format!("{id_prefix}{name}"), name: name.into(), groups, part }
}

/// Presets that come with Flightroom (3.x BUILT_IN). Each sets only what it lists.
pub fn built_in() -> Vec<Preset> {
    let fade = json!([[0, 28], [64, 72], [192, 194], [255, 242]]);
    vec![
        built("fr-", "Vivid", json!({ "contrast": 15, "clarity": 10, "vibrance": 25, "saturation": 5 })),
        built("fr-", "Punchy", json!({ "contrast": 30, "clarity": 15, "dehaze": 5, "whites": 10, "blacks": -10, "vibrance": 10 })),
        built("fr-", "Soft", json!({ "contrast": -15, "highlights": -20, "blacks": 15, "clarity": -10, "saturation": -10 })),
        built("fr-", "Matte", json!({ "contrast": -10, "curve": fade, "saturation": -8 })),
        built("fr-", "Warm", json!({ "gGlobalHue": 40, "gGlobalSat": 14 })),
        built("fr-", "Cool", json!({ "gGlobalHue": 215, "gGlobalSat": 12 })),
        built("fr-", "Black & white", json!({ "bw": true, "contrast": 15, "clarity": 10 })),
        built("fr-", "Black & white contrast", json!({ "bw": true, "contrast": 40, "whites": 20, "blacks": -25, "clarity": 20 })),
    ]
}

/// Lightroom Classic's Glow presets (3.x glow.js GLOW_PRESETS).
pub fn glow_built_in() -> Vec<Preset> {
    vec![
        built("fr-", "Sheer", json!({ "glowStyle": 1, "glow": 30, "glowRange": 60, "glowSpread": 40, "glowWarmth": 0 })),
        built("fr-", "Dream", json!({ "glowStyle": 1, "glow": 70, "glowRange": 70, "glowSpread": 65, "glowWarmth": 15 })),
        built("fr-", "Soft Bloom", json!({ "glowStyle": 2, "glow": 25, "glowRange": 40, "glowSpread": 50, "glowWarmth": 0 })),
        built("fr-", "Strong Bloom", json!({ "glowStyle": 2, "glow": 60, "glowRange": 55, "glowSpread": 70, "glowWarmth": 10 })),
        built("fr-", "Gentle Aura", json!({ "glowStyle": 2, "glow": 20, "glowRange": 30, "glowSpread": 85, "glowWarmth": 25 })),
        built("fr-", "Cinematic Glow", json!({ "glowStyle": 3, "glow": 50, "glowRange": 35, "glowSpread": 55, "glowWarmth": 30 })),
    ]
}

fn presets_file() -> std::path::PathBuf {
    crate::config::data_dir().join("presets.json")
}

/// Your presets: 4.0's file, or on the first start 3.x's (read once, then kept here).
pub fn load_presets() -> Vec<Preset> {
    #[derive(Deserialize)]
    struct Stored {
        #[serde(default)]
        list: Vec<Preset>,
    }
    if let Ok(b) = std::fs::read(presets_file()) {
        return serde_json::from_slice::<Stored>(&b).map(|s| s.list).unwrap_or_default();
    }
    let from3 = if std::env::var("FR4_HOME").is_err() {
        flightroom_core::webstore::flightroom3_dir()
            .and_then(|d| flightroom_core::webstore::read(&d, |k| k == "flightroom-presets").ok())
            .and_then(|m| m.get("flightroom-presets").cloned())
            .and_then(|t| serde_json::from_str::<Stored>(&t).ok())
            .map(|s| s.list)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    save_presets(&from3);
    from3
}

pub fn save_presets(list: &[Preset]) {
    let _ = std::fs::create_dir_all(crate::config::data_dir());
    if let Ok(b) = serde_json::to_vec_pretty(&json!({ "list": list })) {
        let _ = flightroom_core::library::atomic_write(&presets_file(), &b);
    }
}

pub fn new_preset_id() -> String {
    let mut seq = 0;
    new_id(&mut seq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_only_the_chosen_groups() {
        let a = TempTint { temp: 5000.0, tint: 10.0 };
        let mut s = Settings::defaults(a, "adobe");
        s.set("exposure", 0.7);
        s.set("clarity", 20.0);
        s.look = "fr:warm-film".into();
        s.curves[0] = vec![[0.0, 10.0], [255.0, 255.0]];
        let part = pick(&s, &["tone".into(), "profile".into(), "curve".into()]);
        assert_eq!(part["exposure"], json!(0.7));
        assert_eq!(part["look"], json!("fr:warm-film"));
        assert!(!part.contains_key("clarity"));
        let b = TempTint { temp: 3200.0, tint: -4.0 };
        let mut other = Settings::defaults(b, "adobe");
        other.set("clarity", -5.0);
        let out = apply_to(&other, &part, Some(b));
        assert_eq!(out.g("exposure"), 0.7);
        assert_eq!(out.g("clarity"), -5.0);
        assert_eq!(out.look, "fr:warm-film");
        assert_eq!(out.curves[0], vec![[0.0, 10.0], [255.0, 255.0]]);
        // As Shot white balance is the other photo's own.
        let wb = pick(&s, &["wb".into()]);
        let out = apply_to(&other, &wb, Some(b));
        assert_eq!((out.g("temp"), out.g("tint")), (3200.0, -4.0));
    }

    #[test]
    fn pastes_into_a_closed_photos_sidecar() {
        let a = TempTint { temp: 5000.0, tint: 10.0 };
        let mut s = Settings::defaults(a, "adobe");
        s.set("exposure", 1.25);
        let part = pick(&s, &["wb".into(), "tone".into()]);
        let out = paste_into_sidecar(None, &part);
        assert!(out.contains("crs:Exposure2012=\"+1.25\""), "{out}");
        assert!(out.contains("crs:WhiteBalance=\"As Shot\""));
        assert!(!out.contains("crs:Temperature"));
        let sv = flightroom_core::xmp::saved(Some(&out));
        assert_eq!(sv.settings["Exposure2012"], "+1.25");
    }

    #[test]
    fn copying_onto_itself_changes_nothing() {
        let a = TempTint { temp: 5000.0, tint: 10.0 };
        let mut s = Settings::defaults(a, "adobe");
        s.set("exposure", 0.7);
        s.set("contrast", 25.0);
        s.look = "fr:warm-film".into();
        s.set("lookAmount", 70.0);
        let part = pick(&s, &default_groups());
        let out = apply_to(&s, &part, Some(a));
        let (x, y) = (flightroom_engine::save::to_xmp(&s), flightroom_engine::save::to_xmp(&out));
        assert_eq!(format!("{:?}{:?}", x.set, x.own), format!("{:?}{:?}", y.set, y.own));
        let mut keys: Vec<_> = s.n.keys().collect();
        keys.sort();
        for k in keys {
            assert_eq!(s.g(k), out.g(k), "{k}");
        }
    }

    #[test]
    fn pasted_masks_get_new_ids() {
        let a = TempTint { temp: 5000.0, tint: 10.0 };
        let mut s = Settings::defaults(a, "adobe");
        s.masks = vec![json!({ "id": "m1", "parts": [{ "id": "p1" }] })];
        let part = pick(&s, &["masks".into()]);
        let out = apply_to(&Settings::defaults(a, "adobe"), &part, Some(a));
        assert_ne!(out.masks[0]["id"], json!("m1"));
        assert_ne!(out.masks[0]["parts"][0]["id"], json!("p1"));
        assert!(out.masks_owned);
    }

    #[test]
    fn built_in_presets_name_their_groups() {
        let p = built_in();
        assert_eq!(p[3].groups, vec!["tone".to_string(), "presence".into(), "curve".into()]);
        assert_eq!(glow_built_in()[0].groups, vec!["glow".to_string()]);
        // 3.x's preset JSON reads as is.
        let x: Preset = serde_json::from_str(r#"{"id":"a","name":"Mine","groups":["tone"],"part":{"exposure":0.5}}"#).unwrap();
        assert_eq!(x.part["exposure"], json!(0.5));
    }
}
