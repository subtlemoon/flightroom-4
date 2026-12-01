//! What 3.x's Develop gets for a photo (the desktop side's `Opened` answer,
//! info.json from `fr4 inputs`), with the numbers as JavaScript sees them:
//! every f32 the desktop side sent arrives as the f64 its shortest printing
//! names (1.4496, not 1.44959998...).

use crate::color::M3;
use flightroom_core::adobe::{self, HueSatMap};
use flightroom_core::lens::Lens;
use flightroom_core::xmp::Saved;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

pub type HueSat = HueSatMap;

/// An f32 as JavaScript reads it from JSON.
pub fn js(v: f32) -> f64 {
    format!("{v}").parse().unwrap_or(v as f64)
}

#[derive(Clone, Debug)]
pub struct Illuminant {
    pub temp: f64,
    pub color: M3,
    pub forward: Option<M3>,
    pub hue_sat: Option<HueSat>,
}

/// A camera profile (adobe.js's dcp objects).
#[derive(Clone, Debug)]
pub struct Dcp {
    pub name: String,
    pub illuminants: Vec<Illuminant>,
    pub look: Option<HueSat>,
    pub tone: Option<Vec<f64>>,
    pub exposure_offset: f64,
    pub built_in: bool,
}

impl Dcp {
    fn from_core(d: &adobe::Dcp) -> Dcp {
        Dcp {
            name: d.name.clone(),
            illuminants: d
                .illuminants
                .iter()
                .map(|i| Illuminant { temp: i.temp, color: i.color, forward: i.forward, hue_sat: i.hue_sat.clone() })
                .collect(),
            look: d.look.clone(),
            tone: d.tone.as_ref().map(|t| t.iter().map(|v| js(*v)).collect()),
            exposure_offset: d.exposure_offset,
            built_in: false,
        }
    }

    /// adobe.js's dcpMatrices: each illuminant's temperature and XYZ -> camera matrix.
    pub fn matrices(&self) -> Vec<(f64, M3)> {
        self.illuminants.iter().map(|i| (i.temp, i.color)).collect()
    }
}

#[derive(Clone, Debug)]
pub struct Look {
    pub table: Option<HueSat>,
    pub curve: Vec<[f64; 2]>,
}

#[derive(Clone, Debug, Default)]
pub struct Adobe {
    pub profiles: HashMap<String, Arc<Dcp>>,
    pub looks: HashMap<String, Look>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    width: u32,
    height: u32,
    #[serde(default = "one")]
    orientation: u32,
    as_shot: [f64; 3],
    matrices: Vec<(f64, M3)>,
    #[serde(default)]
    camera: String,
    #[serde(flatten)]
    saved: Saved,
    #[serde(default)]
    adobe: adobe::Adobe,
    #[serde(default)]
    denoised: bool,
    lens: Option<Lens>,
    #[serde(default)]
    rendered: bool,
}

fn one() -> u32 {
    1
}

/// A photo as Develop knows it.
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub orientation: u32,
    pub as_shot: [f64; 3],
    /// (temperature, XYZ -> camera) per illuminant; Lightroom's Adobe Standard's when it's here (withAdobe).
    pub matrices: Vec<(f64, M3)>,
    pub camera: String,
    pub saved: Saved,
    pub adobe: Adobe,
    pub denoised: bool,
    pub lens: Option<Lens>,
    pub rendered: bool,
    built_in: OnceLock<Option<Arc<Dcp>>>,
}

impl Info {
    pub fn parse(text: &str) -> Result<Info, String> {
        let r: Raw = serde_json::from_str(text).map_err(|e| format!("info.json: {e}"))?;
        let profiles: HashMap<String, Arc<Dcp>> = r.adobe.profiles.iter().map(|(k, d)| (k.clone(), Arc::new(Dcp::from_core(d)))).collect();
        let looks = r
            .adobe
            .looks
            .iter()
            .map(|(k, l)| (k.clone(), Look { table: l.table.clone(), curve: l.curve.iter().map(|p| [js(p[0]), js(p[1])]).collect() }))
            .collect();
        // withAdobe: Lightroom's Adobe Standard's matrices win.
        let matrices = match profiles.get("Adobe Standard") {
            Some(d) => d.matrices(),
            None => r.matrices,
        };
        Ok(Info {
            width: r.width,
            height: r.height,
            orientation: r.orientation,
            as_shot: r.as_shot,
            matrices,
            camera: r.camera,
            saved: r.saved,
            adobe: Adobe { profiles, looks },
            denoised: r.denoised,
            lens: r.lens,
            rendered: r.rendered,
            built_in: OnceLock::new(),
        })
    }

    pub fn profile(&self, name: &str) -> Option<Arc<Dcp>> {
        self.adobe.profiles.get(name).cloned()
    }

    /// The built-in Adobe Standard: the photo's colour matrices only (first and last illuminant).
    pub fn built_in(&self) -> Option<Arc<Dcp>> {
        self.built_in
            .get_or_init(|| {
                if self.matrices.is_empty() {
                    return None;
                }
                let ill: Vec<Illuminant> = self.matrices.iter().map(|(temp, color)| Illuminant { temp: *temp, color: *color, forward: None, hue_sat: None }).collect();
                let illuminants = if ill.len() > 1 { vec![ill[0].clone(), ill[ill.len() - 1].clone()] } else { ill };
                Some(Arc::new(Dcp { name: "Adobe Standard".into(), illuminants, look: None, tone: None, exposure_offset: 0.0, built_in: true }))
            })
            .clone()
    }
}

/// develop_open's answer for a photo (src-tauri develop.rs Opened), with
/// nothing denoised. Serialized the same way, so the numbers read the same.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    width: usize,
    height: usize,
    orientation: u32,
    as_shot: [f32; 3],
    matrices: Vec<(f32, [f32; 9])>,
    camera: String,
    #[serde(flatten)]
    saved: flightroom_core::xmp::Saved,
    adobe: flightroom_core::adobe::Adobe,
    denoised: bool,
    lens: Option<flightroom_core::lens::Lens>,
    rendered: bool,
    psd: Option<serde_json::Value>,
}

pub fn opened(r: &flightroom_core::raw::Raw, path: &std::path::Path, sidecar: Option<&str>) -> Opened {
    let cameras = flightroom_core::adobe::camera_names(&r.make, &r.model, &r.exif_model);
    let looks = std::env::temp_dir().join("fr4-looks");
    Opened {
        width: r.w,
        height: r.h,
        orientation: flightroom_core::raw::orientation(path),
        as_shot: r.wb,
        matrices: r.matrices.clone(),
        camera: format!("{} {}", r.make, r.model),
        saved: flightroom_core::xmp::saved(sidecar),
        adobe: flightroom_core::adobe::for_camera(&cameras, sidecar, &looks),
        denoised: false,
        lens: r.lens.clone(),
        rendered: r.rendered(),
        psd: None,
    }
}


impl Info {
    /// The photo as 3.x's window gets it (through JSON, so every number is what JavaScript reads).
    pub fn open(r: &flightroom_core::raw::Raw, path: &std::path::Path, sidecar: Option<&str>) -> Result<Info, String> {
        Info::parse(&serde_json::to_string(&opened(r, path, sidecar)).map_err(|e| e.to_string())?)
    }
}
