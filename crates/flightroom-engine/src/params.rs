//! Develop settings (3.x src/develop/params.js): every slider with its range,
//! default and its name in the .xmp sidecar (Lightroom's crs: names), and the
//! settings read from a sidecar.

use crate::color::{js_round, TempTint};
use serde_json::Value;
use std::collections::HashMap;

/// A slider: key, crs name, min, max, default (None: the photo's As Shot), and
/// where it's kept: Lightroom's settings, or Flightroom's own (tone mappers, Glow, the look's amount).
#[derive(Clone, Copy)]
pub struct Slider {
    pub key: &'static str,
    pub crs: &'static str,
    pub min: f64,
    pub max: f64,
    pub def: Option<f64>,
    pub own: bool,
}

const fn s(key: &'static str, crs: &'static str, min: f64, max: f64, def: f64) -> Slider {
    Slider { key, crs, min, max, def: Some(def), own: false }
}
const fn own(key: &'static str, crs: &'static str, min: f64, max: f64, def: f64) -> Slider {
    Slider { key, crs, min, max, def: Some(def), own: true }
}

/// In params.js's SLIDERS order (sections, then the colour mixer's).
pub const SLIDERS: &[Slider] = &[
    Slider { key: "temp", crs: "Temperature", min: 2000.0, max: 50000.0, def: None, own: false },
    Slider { key: "tint", crs: "Tint", min: -150.0, max: 150.0, def: None, own: false },
    s("exposure", "Exposure2012", -5.0, 5.0, 0.0),
    s("contrast", "Contrast2012", -100.0, 100.0, 0.0),
    s("highlights", "Highlights2012", -100.0, 100.0, 0.0),
    s("shadows", "Shadows2012", -100.0, 100.0, 0.0),
    s("whites", "Whites2012", -100.0, 100.0, 0.0),
    s("blacks", "Blacks2012", -100.0, 100.0, 0.0),
    own("sigmoidContrast", "SigmoidContrast", 0.5, 3.5, 1.5),
    own("sigmoidSkew", "SigmoidSkew", -1.0, 1.0, 0.0),
    own("sigmoidHue", "SigmoidHuePreservation", 0.0, 100.0, 0.0),
    own("agxContrast", "AgxContrast", 0.5, 2.0, 1.0),
    own("agxSat", "AgxSaturation", 0.5, 2.0, 1.0),
    own("agxDesat", "AgxHighlightRolloff", 0.0, 100.0, 35.0),
    own("filmicWhiteEv", "FilmicWhiteEV", 1.0, 10.0, 4.0),
    own("filmicBlackEv", "FilmicBlackEV", -14.0, -2.0, -8.0),
    own("filmicContrast", "FilmicContrast", 0.5, 2.5, 1.3),
    own("filmicHue", "FilmicHuePreservation", 0.0, 100.0, 100.0),
    s("texture", "Texture", -100.0, 100.0, 0.0),
    s("clarity", "Clarity2012", -100.0, 100.0, 0.0),
    s("dehaze", "Dehaze", -100.0, 100.0, 0.0),
    s("vibrance", "Vibrance", -100.0, 100.0, 0.0),
    s("saturation", "Saturation", -100.0, 100.0, 0.0),
    own("lookAmount", "LookAmount", 0.0, 200.0, 100.0),
    s("pHighlights", "ParametricHighlights", -100.0, 100.0, 0.0),
    s("pLights", "ParametricLights", -100.0, 100.0, 0.0),
    s("pDarks", "ParametricDarks", -100.0, 100.0, 0.0),
    s("pShadows", "ParametricShadows", -100.0, 100.0, 0.0),
    s("pSplitS", "ParametricShadowSplit", 10.0, 70.0, 25.0),
    s("pSplitM", "ParametricMidtoneSplit", 20.0, 80.0, 50.0),
    s("pSplitH", "ParametricHighlightSplit", 30.0, 90.0, 75.0),
    s("refineSat", "CurveRefineSaturation", 0.0, 100.0, 100.0),
    s("gBlending", "ColorGradeBlending", 0.0, 100.0, 50.0),
    s("gBalance", "SplitToningBalance", -100.0, 100.0, 0.0),
    s("gShadowHue", "SplitToningShadowHue", 0.0, 359.0, 0.0),
    s("gShadowSat", "SplitToningShadowSaturation", 0.0, 100.0, 0.0),
    s("gShadowLum", "ColorGradeShadowLum", -100.0, 100.0, 0.0),
    s("gMidHue", "ColorGradeMidtoneHue", 0.0, 359.0, 0.0),
    s("gMidSat", "ColorGradeMidtoneSat", 0.0, 100.0, 0.0),
    s("gMidLum", "ColorGradeMidtoneLum", -100.0, 100.0, 0.0),
    s("gHighHue", "SplitToningHighlightHue", 0.0, 359.0, 0.0),
    s("gHighSat", "SplitToningHighlightSaturation", 0.0, 100.0, 0.0),
    s("gHighLum", "ColorGradeHighlightLum", -100.0, 100.0, 0.0),
    s("gGlobalHue", "ColorGradeGlobalHue", 0.0, 359.0, 0.0),
    s("gGlobalSat", "ColorGradeGlobalSat", 0.0, 100.0, 0.0),
    s("gGlobalLum", "ColorGradeGlobalLum", -100.0, 100.0, 0.0),
    s("sharpen", "Sharpness", 0.0, 150.0, 40.0),
    s("sharpenRadius", "SharpenRadius", 0.5, 3.0, 1.0),
    s("sharpenDetail", "SharpenDetail", 0.0, 100.0, 25.0),
    s("sharpenMasking", "SharpenEdgeMasking", 0.0, 100.0, 0.0),
    s("nrLuminance", "LuminanceSmoothing", 0.0, 100.0, 0.0),
    s("nrLumDetail", "LuminanceNoiseReductionDetail", 0.0, 100.0, 50.0),
    s("nrLumContrast", "LuminanceNoiseReductionContrast", 0.0, 100.0, 0.0),
    s("nrColor", "ColorNoiseReduction", 0.0, 100.0, 25.0),
    s("nrColorDetail", "ColorNoiseReductionDetail", 0.0, 100.0, 50.0),
    s("nrColorSmooth", "ColorNoiseReductionSmoothness", 0.0, 100.0, 50.0),
    s("distortion", "LensManualDistortionAmount", -100.0, 100.0, 0.0),
    s("defringePurple", "DefringePurpleAmount", 0.0, 20.0, 0.0),
    s("defringeGreen", "DefringeGreenAmount", 0.0, 20.0, 0.0),
    s("lensVignette", "VignetteAmount", -100.0, 100.0, 0.0),
    s("lensVignetteMid", "VignetteMidpoint", 0.0, 100.0, 50.0),
    s("perspVertical", "PerspectiveVertical", -100.0, 100.0, 0.0),
    s("perspHorizontal", "PerspectiveHorizontal", -100.0, 100.0, 0.0),
    s("perspRotate", "PerspectiveRotate", -10.0, 10.0, 0.0),
    s("perspAspect", "PerspectiveAspect", -100.0, 100.0, 0.0),
    s("perspScale", "PerspectiveScale", 50.0, 150.0, 100.0),
    s("perspX", "PerspectiveX", -100.0, 100.0, 0.0),
    s("perspY", "PerspectiveY", -100.0, 100.0, 0.0),
    s("vignette", "PostCropVignetteAmount", -100.0, 100.0, 0.0),
    s("vignetteMidpoint", "PostCropVignetteMidpoint", 0.0, 100.0, 50.0),
    s("vignetteRoundness", "PostCropVignetteRoundness", -100.0, 100.0, 0.0),
    s("vignetteFeather", "PostCropVignetteFeather", 0.0, 100.0, 50.0),
    s("vignetteHighlights", "PostCropVignetteHighlightContrast", 0.0, 100.0, 0.0),
    s("grain", "GrainAmount", 0.0, 100.0, 0.0),
    s("grainSize", "GrainSize", 0.0, 100.0, 25.0),
    s("grainRough", "GrainFrequency", 0.0, 100.0, 50.0),
    own("glow", "GlowAmount", 0.0, 100.0, 0.0),
    own("glowRange", "GlowRange", 0.0, 100.0, 50.0),
    own("glowSpread", "GlowSpread", 0.0, 100.0, 50.0),
    own("glowWarmth", "GlowWarmth", -100.0, 100.0, 0.0),
    own("glowDirection", "GlowDirection", -180.0, 180.0, 0.0),
    own("glowSoftness", "GlowSoftness", 0.0, 100.0, 50.0),
    s("shadowTint", "ShadowTint", -100.0, 100.0, 0.0),
    s("redHue", "RedHue", -100.0, 100.0, 0.0),
    s("redSat", "RedSaturation", -100.0, 100.0, 0.0),
    s("greenHue", "GreenHue", -100.0, 100.0, 0.0),
    s("greenSat", "GreenSaturation", -100.0, 100.0, 0.0),
    s("blueHue", "BlueHue", -100.0, 100.0, 0.0),
    s("blueSat", "BlueSaturation", -100.0, 100.0, 0.0),
];

pub const COLORS: [&str; 8] = ["Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta"];

/// Every slider: the table above, then the colour mixer's (hue, sat, lum per colour) and the black & white mix.
pub fn sliders() -> &'static [Slider] {
    use std::sync::OnceLock;
    static ALL: OnceLock<Vec<Slider>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v: Vec<Slider> = SLIDERS.to_vec();
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        for (kind, word) in [("hue", "Hue"), ("sat", "Saturation"), ("lum", "Luminance")] {
            for (i, c) in COLORS.iter().enumerate() {
                v.push(Slider { key: leak(format!("{kind}{i}")), crs: leak(format!("{word}Adjustment{c}")), min: -100.0, max: 100.0, def: Some(0.0), own: false });
            }
        }
        for (i, c) in COLORS.iter().enumerate() {
            v.push(Slider { key: leak(format!("gray{i}")), crs: leak(format!("GrayMixer{c}")), min: -100.0, max: 100.0, def: Some(0.0), own: false });
        }
        v
    })
}

pub type Curve = Vec<[f64; 2]>;
pub const LINEAR_CURVE: [[f64; 2]; 2] = [[0.0, 0.0], [255.0, 255.0]];
/// key and the sidecar's ToneCurvePV2012 suffix.
pub const CURVE_CHANNELS: [(&str, &str); 4] = [("curve", ""), ("curveR", "Red"), ("curveG", "Green"), ("curveB", "Blue")];

/// Lightroom's crop: edges as fractions of the unrotated sensor image, plus the straighten angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub angle: f64,
    /// The crop tool's aspect (3.x crop.aspect, not in the sidecar): None = the photo's own, Some(0) = free.
    pub aspect: Option<f64>,
}

/// Set from the app's settings; empty = Adobe Color.
static START_PROFILE: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

#[derive(Clone, Debug)]
pub struct Settings {
    /// Every slider, and vignetteStyle, glowStyle, aiDenoise.
    pub n: HashMap<String, f64>,
    pub wb: String,
    pub profile: String,
    pub look: String,
    pub tone_map: String,
    pub bw: bool,
    pub remove_ca: bool,
    pub lens_profile: bool,
    pub constrain_crop: bool,
    /// RGB, red, green, blue point curves (0-255).
    pub curves: [Curve; 4],
    pub crop: Option<Crop>,
    pub masks: Vec<Value>,
    /// The sidecar has Flightroom's own masks (so Lightroom's mask records are Flightroom's to write).
    pub masks_owned: bool,
    pub layers: Vec<Value>,
}

const WB_PRESETS: [&str; 9] = ["As Shot", "Auto", "Daylight", "Cloudy", "Shade", "Tungsten", "Fluorescent", "Flash", "Custom"];
const TONE_MAPPERS: [&str; 4] = ["none", "sigmoid", "agx", "filmic"];

impl Settings {
    /// A number (`s.k || 0`).
    pub fn g(&self, k: &str) -> f64 {
        self.n.get(k).copied().unwrap_or(0.0)
    }
    /// A number with its own fallback (`s.k ?? d`).
    pub fn or(&self, k: &str, d: f64) -> f64 {
        self.n.get(k).copied().unwrap_or(d)
    }
    pub fn set(&mut self, k: &str, v: f64) {
        self.n.insert(k.to_string(), v);
    }
    pub fn curve(&self, i: usize) -> &Curve {
        &self.curves[i]
    }

    /// The settings a photo starts with (`profile`: the one new photos start with).
    pub fn defaults(as_shot: TempTint, profile: &str) -> Settings {
        let mut n = HashMap::new();
        for sl in sliders() {
            n.insert(sl.key.to_string(), sl.def.unwrap_or(0.0));
        }
        n.insert("temp".into(), as_shot.temp);
        n.insert("tint".into(), as_shot.tint);
        n.insert("vignetteStyle".into(), 1.0);
        n.insert("glowStyle".into(), 2.0);
        n.insert("aiDenoise".into(), 0.0);
        Settings {
            n,
            wb: "As Shot".into(),
            profile: profile.into(),
            look: String::new(),
            tone_map: "none".into(),
            bw: false,
            remove_ca: false,
            lens_profile: false,
            constrain_crop: false,
            curves: std::array::from_fn(|_| LINEAR_CURVE.to_vec()),
            crop: None,
            masks: Vec::new(),
            masks_owned: false,
            layers: Vec::new(),
        }
    }

    /// The profile a photo starts with (3.x rememberProfile): the one last picked.
    pub fn start_profile() -> String {
        START_PROFILE.read().ok().map(|p| p.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| "adobe".into())
    }

    /// Remembers `p` as the profile new photos start with.
    pub fn set_start_profile(p: &str) {
        if ["adobe", "standard", "camera", "agx"].contains(&p) {
            if let Ok(mut g) = START_PROFILE.write() {
                *g = p.to_string();
            }
        }
    }

    /// Settings from a sidecar (params.js fromXmp).
    pub fn from_xmp(crs: &HashMap<String, String>, curves: &HashMap<String, Vec<String>>, as_shot: TempTint, own: &HashMap<String, String>, look: Option<&str>) -> Settings {
        let mut s = Settings::defaults(as_shot, &Settings::start_profile());
        let parse = |v: Option<&String>| -> Option<f64> { v.filter(|t| !t.is_empty()).and_then(|t| js_number(t)).filter(|x| x.is_finite()) };
        let num = |k: &str| parse(crs.get(k));
        let tm_keys = ["sigmoid", "agx", "filmic"];
        for sl in sliders() {
            let tm = tm_keys.iter().any(|p| sl.key.starts_with(p));
            let raw = if tm || sl.own { own.get(sl.crs) } else { crs.get(sl.crs) };
            if let Some(v) = parse(raw) {
                s.set(sl.key, sl.max.min(sl.min.max(v)));
            }
        }
        let cp = crs.get("CameraProfile").map(String::as_str).unwrap_or("");
        let lower = cp.to_ascii_lowercase();
        if lower.starts_with("camera ") {
            s.profile = "camera".into();
        } else if lower.starts_with("adobe standard") {
            s.profile = if look == Some("Adobe Color") { "adobe" } else { "standard" }.into();
        } else if look == Some("Adobe Color") {
            s.profile = "adobe".into();
        }
        if let Some(p) = own.get("Profile").filter(|p| *p == "agx" || *p == "adobe") {
            s.profile = p.clone();
        }
        match own.get("ToneMap") {
            Some(tm) if TONE_MAPPERS.contains(&tm.as_str()) => s.tone_map = tm.clone(),
            _ if s.profile == "agx" => s.tone_map = "agx".into(),
            _ => {}
        }
        s.bw = crs.get("ConvertToGrayscale").map(String::as_str) == Some("True");
        s.remove_ca = num("AutoLateralCA") == Some(1.0);
        s.lens_profile = num("LensProfileEnable") == Some(1.0);
        s.constrain_crop = num("CropConstrainToWarp") == Some(1.0);
        if let Some(v) = num("PostCropVignetteStyle").filter(|v| [1.0, 2.0, 3.0].contains(v)) {
            s.set("vignetteStyle", v);
        }
        if let Some(l) = own.get("Look").filter(|l| !l.is_empty()) {
            s.look = l.clone();
        }
        if let Some(v) = own.get("GlowStyle").and_then(|t| js_number(t)).filter(|v| [1.0, 2.0, 3.0, 4.0, 5.0].contains(v)) {
            s.set("glowStyle", v);
        }
        match crs.get("WhiteBalance") {
            Some(wb) if wb != "As Shot" && num("Temperature").is_some() => {
                s.wb = if WB_PRESETS.contains(&wb.as_str()) { wb.clone() } else { "Custom".into() };
            }
            _ => {
                s.set("temp", as_shot.temp);
                s.set("tint", as_shot.tint);
            }
        }
        for (i, (_, suffix)) in CURVE_CHANNELS.iter().enumerate() {
            let Some(seq) = curves.get(&format!("ToneCurvePV2012{suffix}")) else { continue };
            if seq.len() < 2 {
                continue;
            }
            let pts: Vec<[f64; 2]> = seq
                .iter()
                .filter_map(|p| {
                    let v: Vec<f64> = p.split(',').map(|x| js_number(x).unwrap_or(f64::NAN)).collect();
                    (v.len() == 2 && v.iter().all(|x| x.is_finite())).then(|| [v[0], v[1]])
                })
                .collect();
            let pts = clean_curve(&pts);
            if pts.len() >= 2 {
                s.curves[i] = pts;
            }
        }
        if crs.get("HasCrop").map(String::as_str) == Some("True") {
            let c = Crop {
                left: num("CropLeft").unwrap_or(0.0),
                top: num("CropTop").unwrap_or(0.0),
                right: num("CropRight").unwrap_or(1.0),
                bottom: num("CropBottom").unwrap_or(1.0),
                angle: num("CropAngle").unwrap_or(0.0),
                aspect: None,
            };
            if c.right > c.left && c.bottom > c.top {
                s.crop = Some(c);
            }
        }
        if let Some(m) = own.get("Masks") {
            s.masks_owned = true;
            s.masks = serde_json::from_str::<Value>(m)
                .ok()
                .and_then(|v| v.as_array().cloned())
                .map(|a| a.into_iter().filter(|x| x["parts"].is_array()).take(16).collect())
                .unwrap_or_default();
        }
        // Retouch layers (Flightroom's own; Lightroom has nothing like them).
        if let Some(l) = own.get("Layers").filter(|l| !l.is_empty()) {
            s.layers = crate::retouch::layers_from_text(l);
        }
        if let Some(dn) = own.get("Denoise").and_then(|t| js_number(t)) {
            if dn > 0.0 && dn <= 100.0 {
                s.set("aiDenoise", js_round(dn));
            }
        }
        s
    }

    /// Applies settings given as JSON (Object.assign of a settings object, as the rig's `set`).
    pub fn apply(&mut self, set: &Value) -> Result<(), String> {
        let Some(o) = set.as_object() else { return Ok(()) };
        for (k, v) in o {
            let str = || v.as_str().map(String::from).ok_or(format!("{k}: not text"));
            let curve = || -> Result<Curve, String> {
                v.as_array().ok_or(format!("{k}: not a curve"))?.iter().map(|p| Ok([p[0].as_f64().ok_or("curve point")?, p[1].as_f64().ok_or("curve point")?])).collect()
            };
            match k.as_str() {
                "wb" => self.wb = str()?,
                "profile" => self.profile = str()?,
                "look" => self.look = str()?,
                "toneMap" => self.tone_map = str()?,
                "bw" => self.bw = v.as_bool().unwrap_or(false),
                "removeCA" => self.remove_ca = v.as_bool().unwrap_or(false),
                "lensProfile" => self.lens_profile = v.as_bool().unwrap_or(false),
                "constrainCrop" => self.constrain_crop = v.as_bool().unwrap_or(false),
                "curve" => self.curves[0] = curve()?,
                "curveR" => self.curves[1] = curve()?,
                "curveG" => self.curves[2] = curve()?,
                "curveB" => self.curves[3] = curve()?,
                "crop" => {
                    self.crop = if v.is_null() {
                        None
                    } else {
                        let f = |n: &str| v[n].as_f64().unwrap_or(0.0);
                        Some(Crop { left: f("left"), top: f("top"), right: f("right"), bottom: f("bottom"), angle: f("angle"), aspect: v["aspect"].as_f64() })
                    }
                }
                "masks" => self.masks = v.as_array().cloned().unwrap_or_default(),
                "layers" => self.layers = v.as_array().cloned().unwrap_or_default(),
                "masksOwned" => self.masks_owned = v.as_bool().unwrap_or(false),
                _ => match v {
                    Value::Number(x) => self.set(k, x.as_f64().unwrap_or(0.0)),
                    Value::Bool(b) => self.set(k, if *b { 1.0 } else { 0.0 }),
                    _ => return Err(format!("{k}: unknown setting")),
                },
            }
        }
        Ok(())
    }
}

/// JavaScript's Number(text) for the numbers sidecars hold ("+0.35", " 12", "").
pub fn js_number(t: &str) -> Option<f64> {
    let t = t.trim();
    if t.is_empty() {
        return Some(0.0);
    }
    let t = t.strip_prefix('+').unwrap_or(t);
    if t.chars().any(|c| c.is_ascii_alphabetic() && c != 'e' && c != 'E') {
        return None;
    }
    t.parse::<f64>().ok()
}

/// A point curve as the editor needs it: in range, by input, one point per input.
pub fn clean_curve(pts: &[[f64; 2]]) -> Curve {
    let mut v: Vec<[f64; 2]> = pts.iter().map(|[x, y]| [255f64.min(0f64.max(js_round(*x))), 255f64.min(0f64.max(js_round(*y)))]).collect();
    v.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
    let mut out: Curve = Vec::new();
    for p in v {
        if out.last().map_or(true, |l| l[0] != p[0]) {
            out.push(p);
        }
    }
    out
}
