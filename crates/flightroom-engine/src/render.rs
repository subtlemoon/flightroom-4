//! Develop's renderer (3.x src/develop/renderer.js): the photo's geometry,
//! the white balance and profile, and the draws that develop the overview on
//! the graphics card (the guide, colour noise, glow, then the develop pass).
//! The same draws with the same uniforms as 3.x, so the pictures match.

use crate::color::{color_transform, inv3, mul3, neutral_to_xy, temp_tint_to_xy, xy_to_temp_tint, js_round, TempTint, M3};
use crate::gpu::{Data, Filter, Fmt, Gpu, Target, Tex, Wrap, U};
use crate::info::{HueSat, Info};
use crate::luts::{self, GlowPlan, CURVE_SIZE, HUE_SIZE, LEVELS};
use crate::params::{Crop, Settings};
use crate::profile::{self, adobe_rendering, dcp_transform, hue_sat_for, hue_sat_pixels, tone_table, Rendering, TONE_SIZE};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

const GUIDE_EDGE: f64 = 320.0;
const CNR_DIV: f64 = 110.0;
pub use crate::masks::MAX_MASKS;
/// Rows of the hue texture: the mixer's, then a look's table (looks.js HUE_ROWS).
pub const HUE_ROWS: u32 = 764;

// --- 3x3 affine matrices, row-major ------------------------------------------

pub type Mat = [f64; 9];
pub fn mat(a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> Mat {
    [a, b, c, d, e, f, 0.0, 0.0, 1.0]
}
pub fn mm(a: &Mat, b: &Mat) -> Mat {
    let mut o = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            for k in 0..3 {
                o[r * 3 + c] += a[r * 3 + k] * b[k * 3 + c];
            }
        }
    }
    o
}
pub fn ap(m: &Mat, x: f64, y: f64) -> [f64; 2] {
    [m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]]
}
/// Column-major, as the shaders take it.
pub fn gl_mat(m: &Mat) -> Vec<f32> {
    [m[0], m[3], m[6], m[1], m[4], m[7], m[2], m[5], m[8]].iter().map(|v| *v as f32).collect()
}

/// A crop frame: centre, half size (oriented pixels) and angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub cx: f64,
    pub cy: f64,
    pub hw: f64,
    pub hh: f64,
    pub angle: f64,
}

pub struct LensFor {
    pub k: [f64; 4],
    pub c: [f64; 2],
    pub n: [f64; 2],
}

/// The photo's geometry: sensor size, orientation and crop, in the upright ("oriented") space.
pub struct Geometry {
    pub sw: f64,
    pub sh: f64,
    pub lens: Option<flightroom_core::lens::Lens>,
    pub rot: u32,
    pub ow: f64,
    pub oh: f64,
    pub o2s: Mat,
    pub s2o: Mat,
}

pub fn rotation(orientation: u32) -> u32 {
    match orientation {
        3 | 4 => 180,
        5 | 6 => 90,
        7 | 8 => 270,
        _ => 0,
    }
}

impl Geometry {
    pub fn new(sw: f64, sh: f64, orientation: u32, lens: Option<flightroom_core::lens::Lens>) -> Geometry {
        let rot = rotation(orientation);
        let (ow, oh) = if rot % 180 != 0 { (sh, sw) } else { (sw, sh) };
        let (o2s, s2o) = match rot {
            90 => (mat(0.0, 1.0, 0.0, -1.0, 0.0, sh), mat(0.0, -1.0, sh, 1.0, 0.0, 0.0)),
            180 => (mat(-1.0, 0.0, sw, 0.0, -1.0, sh), mat(-1.0, 0.0, sw, 0.0, -1.0, sh)),
            270 => (mat(0.0, -1.0, sw, 1.0, 0.0, 0.0), mat(0.0, 1.0, 0.0, -1.0, 0.0, sw)),
            _ => (mat(1.0, 0.0, 0.0, 0.0, 1.0, 0.0), mat(1.0, 0.0, 0.0, 0.0, 1.0, 0.0)),
        };
        Geometry { sw, sh, lens, rot, ow, oh, o2s, s2o }
    }

    pub fn frame(&self, crop: Option<&Crop>) -> Frame {
        let Some(c) = crop else { return Frame { cx: self.ow / 2.0, cy: self.oh / 2.0, hw: self.ow / 2.0, hh: self.oh / 2.0, angle: 0.0 } };
        let [x0, y0] = ap(&self.s2o, c.left * self.sw, c.top * self.sh);
        let [x1, y1] = ap(&self.s2o, c.right * self.sw, c.bottom * self.sh);
        Frame { cx: (x0 + x1) / 2.0, cy: (y0 + y1) / 2.0, hw: (x1 - x0).abs() / 2.0, hh: (y1 - y0).abs() / 2.0, angle: c.angle }
    }

    /// A frame (oriented pixels) back to a stored crop (3.x toCrop).
    pub fn to_crop(&self, f: &Frame, aspect: Option<f64>) -> Crop {
        let [a0, b0] = ap(&self.o2s, f.cx - f.hw, f.cy - f.hh);
        let [a1, b1] = ap(&self.o2s, f.cx + f.hw, f.cy + f.hh);
        Crop { left: a0.min(a1) / self.sw, right: a0.max(a1) / self.sw, top: b0.min(b1) / self.sh, bottom: b0.max(b1) / self.sh, angle: f.angle, aspect }
    }

    pub fn frame_to_oriented(&self, f: &Frame) -> Mat {
        let a = (f.angle * std::f64::consts::PI) / 180.0;
        let (c, s) = (a.cos(), a.sin());
        mat(c * f.hw, -s * f.hh, f.cx, s * f.hw, c * f.hh, f.cy)
    }

    pub fn lens_for(&self, s: &Settings) -> Option<LensFor> {
        let l = self.lens.as_ref()?;
        if !(l.required || s.lens_profile) {
            return None;
        }
        let hd = crate::color::js_hypot(&[self.sw, self.sh]) / 2.0;
        Some(LensFor { k: [l.k[0], l.k[1], l.k[2], 1.0 / (1.0 + l.q)], c: [0.5 + l.dx / self.sw, 0.5 + l.dy / self.sh], n: [self.sw / hd, self.sh / hd] })
    }

    pub fn oriented_to_photo(&self) -> Mat {
        mm(&mat(1.0 / self.sw, 0.0, 0.0, 0.0, 1.0 / self.sh, 0.0), &self.o2s)
    }
}

/// Output pixels (y up) -> crop frame (-1..1) for a w x h target at `scale` output px per oriented px.
pub fn out_to_frame(w: f64, h: f64, f: &Frame, scale: f64, u: f64, v: f64) -> Mat {
    let k = scale;
    mat(1.0 / (k * f.hw), 0.0, -w / 2.0 / (k * f.hw) + u, 0.0, -1.0 / (k * f.hh), h / 2.0 / (k * f.hh) + v)
}

/// The Transform panel: the finished photo back to the source (centred units).
pub fn perspective(s: &Settings) -> M3 {
    let v = s.g("perspVertical") / 100.0;
    let h = s.g("perspHorizontal") / 100.0;
    let a = (s.g("perspRotate") * std::f64::consts::PI) / 180.0;
    let (c, sn) = (a.cos(), a.sin());
    let ax = 2f64.powf((s.g("perspAspect") / 100.0) * 0.5);
    let sc = s.or("perspScale", 100.0) / 100.0;
    let mut f: Mat = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, h * 0.35, -v * 0.35, 1.0];
    f = mm(&[c, -sn, 0.0, sn, c, 0.0, 0.0, 0.0, 1.0], &f);
    f = mm(&[ax * sc, 0.0, 0.0, 0.0, sc / ax, 0.0, 0.0, 0.0, 1.0], &f);
    f = mm(&[1.0, 0.0, s.g("perspX") / 100.0, 0.0, 1.0, -s.g("perspY") / 100.0, 0.0, 0.0, 1.0], &f);
    inv3(&f)
}

pub fn lens_warp(l: &LensFor, [px, py]: [f64; 2]) -> [f64; 2] {
    let vx = (px - l.c[0]) * l.n[0];
    let vy = (py - l.c[1]) * l.n[1];
    let r2 = vx * vx + vy * vy;
    let f = (1.0 + r2 * (l.k[0] + r2 * (l.k[1] + r2 * l.k[2]))) * l.k[3];
    [l.c[0] + (px - l.c[0]) * f, l.c[1] + (py - l.c[1]) * f]
}

/// Maps a point of the finished photo (oriented px) to photo coordinates (0-1).
pub fn source_map(geo: &Geometry, s: &Settings) -> impl Fn(f64, f64) -> [f64; 2] {
    let (cx, cy, half) = (geo.ow / 2.0, geo.oh / 2.0, geo.ow.max(geo.oh) / 2.0);
    let p = perspective(s);
    let corner = (cx * cx + cy * cy) / (half * half);
    let k = (s.g("distortion") / 100.0) * 0.25;
    let o2p = geo.oriented_to_photo();
    let l = geo.lens_for(s);
    move |x, y| {
        let (mut nx, mut ny) = ((x - cx) / half, (y - cy) / half);
        let w = p[6] * nx + p[7] * ny + p[8];
        (nx, ny) = ((p[0] * nx + p[1] * ny + p[2]) / w, (p[3] * nx + p[4] * ny + p[5]) / w);
        let f = 1.0 - k * ((nx * nx + ny * ny) / corner);
        let pt = ap(&o2p, nx * f * half + cx, ny * f * half + cy);
        match &l {
            Some(l) => lens_warp(l, pt),
            None => pt,
        }
    }
}

/// 3.x constrainedCrop: the largest crop of the photo's shape, about the centre,
/// that Transform and the angle leave without empty corners (None: the whole photo).
pub fn constrained_crop(geo: &Geometry, s: &Settings) -> Option<Crop> {
    let map = source_map(geo, s);
    let angle = s.crop.map_or(0.0, |c| c.angle);
    let fits = |k: f64| {
        let m = geo.frame_to_oriented(&Frame { cx: geo.ow / 2.0, cy: geo.oh / 2.0, hw: k * geo.ow / 2.0, hh: k * geo.oh / 2.0, angle });
        for i in 0..=8 {
            let t = -1.0 + i as f64 / 4.0;
            for (u, v) in [(t, -1.0), (t, 1.0), (-1.0, t), (1.0, t)] {
                let [ox, oy] = ap(&m, u, v);
                let [x, y] = map(ox, oy);
                if x < -1e-4 || y < -1e-4 || x > 1.0001 || y > 1.0001 {
                    return false;
                }
            }
        }
        true
    };
    let (mut lo, mut hi) = (0.05, 1.0);
    if fits(1.0) {
        lo = 1.0;
    } else {
        for _ in 0..24 {
            let m = (lo + hi) / 2.0;
            if fits(m) {
                lo = m;
            } else {
                hi = m;
            }
        }
    }
    if lo == 1.0 && angle == 0.0 {
        return None;
    }
    Some(geo.to_crop(&Frame { cx: geo.ow / 2.0, cy: geo.oh / 2.0, hw: lo * geo.ow / 2.0, hh: lo * geo.oh / 2.0, angle }, s.crop.and_then(|c| c.aspect)))
}

/// exportSize: the scale and pixel size of a frame at a long edge (0: full size).
pub fn export_size(f: &Frame, long_edge: f64) -> (f64, u32, u32) {
    let full = 2.0 * f.hw.max(f.hh);
    let scale = if long_edge > 0.0 { 1f64.min(long_edge / full) } else { 1.0 };
    (scale, 1f64.max(js_round(2.0 * f.hw * scale)) as u32, 1f64.max(js_round(2.0 * f.hh * scale)) as u32)
}

// --- The base rendering ----------------------------------------------------

const KEY_REF: f64 = -3.97;
const KEY_SPAN: f64 = 0.86;
const HL_TOP: f64 = 0.55;
const SPAN_MID: f64 = 3.63;
const SPAN_W: f64 = 0.775;
const PIVOT: f64 = 0.6;
const PIVOT_DROP: f64 = 0.2;
const PIVOT_FROM: f64 = 2.4;
const PIVOT_SPAN: f64 = 1.64;
const PIVOT_POW: f64 = 1.5;

pub fn lift_scale(span: Option<f64>) -> f64 {
    span.map_or(1.0, |s| 1.0 / (1.0 + ((s - SPAN_MID) / SPAN_W).exp()))
}
pub fn contrast_pivot(span: Option<f64>) -> f64 {
    span.map_or(PIVOT, |s| PIVOT - PIVOT_DROP * 1f64.min(0f64.max((s - PIVOT_FROM) / PIVOT_SPAN)).powf(PIVOT_POW))
}
pub fn highlight_top(key: Option<f64>) -> f64 {
    key.map_or(HL_TOP, |k| HL_TOP * 1f64.min(0f64.max(1.0 - (k - KEY_REF) / KEY_SPAN)))
}

#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub exposure: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub base_sat: f64,
}

pub fn look_for(info: &Info, s: &Settings) -> Look {
    if info.rendered {
        return Look { exposure: 0.0, contrast: 0.0, saturation: 1.0, base_sat: 1.0 };
    }
    match adobe_rendering(info, &s.profile) {
        Some(r) => Look { exposure: r.exposure + 0.08, contrast: 0.19, saturation: 1.0, base_sat: if r.dcp.built_in { 1.05 } else { 1.12 } },
        None => {
            let (exposure, contrast, saturation) = match s.profile.as_str() {
                "camera" => (0.95, 0.4, 1.25),
                "agx" => (1.0, 0.3, 1.3),
                _ => (1.05, 0.4, 0.9),
            };
            Look { exposure, contrast, saturation, base_sat: 1.0 }
        }
    }
}

pub const BUILT_IN_WB: f64 = 0.6;

fn as_shot_ok(info: &Info) -> bool {
    info.as_shot.iter().all(|m| *m > 0.0)
}

fn white_xy(info: &Info, s: &Settings) -> [f64; 2] {
    if s.wb == "As Shot" && as_shot_ok(info) {
        return neutral_to_xy(&info.matrices, info.as_shot.map(|m| 1.0 / m));
    }
    temp_tint_to_xy(s.g("temp"), s.g("tint"))
}

fn soft_wb(r: Option<&Rendering>) -> bool {
    r.map_or(true, |r| !r.dcp.illuminants.iter().any(|i| i.forward.is_some()))
}

fn as_shot_tt(info: &Info) -> Option<TempTint> {
    if !as_shot_ok(info) || info.matrices.is_empty() {
        return None;
    }
    Some(xy_to_temp_tint(neutral_to_xy(&info.matrices, info.as_shot.map(|m| 1.0 / m))))
}

fn between(from: TempTint, t: TempTint, k: f64) -> TempTint {
    let mired = 500f64.min(20f64.max(1e6 / from.temp + k * (1e6 / t.temp - 1e6 / from.temp)));
    TempTint { temp: 1e6 / mired, tint: 150f64.min((-150f64).max(from.tint + k * (t.tint - from.tint))) }
}

pub fn render_white(info: &Info, s: &Settings, r: Option<&Rendering>) -> [f64; 2] {
    let xy = white_xy(info, s);
    let shot = if soft_wb(r) { as_shot_tt(info) } else { None };
    let Some(shot) = shot else { return xy };
    let t = between(shot, xy_to_temp_tint(xy), BUILT_IN_WB);
    temp_tint_to_xy(t.temp, t.tint)
}

/// Temp and Tint that render camera colour `neutral` as grey (the white balance
/// selector, Auto): undoes the softening, so the spot picked really comes out neutral.
pub fn temp_tint_for(info: &Info, profile: &str, neutral: [f64; 3]) -> TempTint {
    let t = xy_to_temp_tint(neutral_to_xy(&info.matrices, neutral));
    let shot = if soft_wb(adobe_rendering(info, profile).as_ref()) { as_shot_tt(info) } else { None };
    match shot {
        Some(shot) => between(shot, t, 1.0 / BUILT_IN_WB),
        None => t,
    }
}

/// The exposure Auto tone aims with (3.x lookFor's `auto`, else its exposure).
pub fn auto_exposure(info: &Info, s: &Settings) -> f64 {
    if info.rendered {
        return 0.0;
    }
    match adobe_rendering(info, &s.profile) {
        Some(r) => 1.05 + r.exposure - profile::BASELINE_EXPOSURE,
        None => look_for(info, s).exposure,
    }
}

/// Multipliers, camera RGB -> linear sRGB, and how the profile's illuminants mix.
pub fn camera_transform(info: &Info, s: &Settings) -> ([f64; 3], M3, f64) {
    let r = adobe_rendering(info, &s.profile);
    let xy = render_white(info, s, r.as_ref());
    if let Some(r) = &r {
        let t = dcp_transform(&r.dcp, xy);
        return (t.wb, t.matrix, t.g);
    }
    let t = xy_to_temp_tint(xy);
    let (wb, m) = color_transform(&info.matrices, t.temp, t.tint);
    (wb, m, f64::NAN)
}

// --- Draw logs (to compare with 3.x's) -------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum LV {
    N(Vec<f32>),
    T(u32, u32, Fmt),
}

#[derive(Clone, Debug)]
pub enum Logged {
    Draw { name: String, target: (u32, u32, Fmt), u: Vec<(String, LV)> },
    /// A texture made with float data, or float data uploaded to one (its size, the rectangle, the data).
    Data { tex: (u32, u32, Fmt), rect: [u32; 4], data: Vec<f32> },
}

// --- The renderer ------------------------------------------------------------

pub(crate) enum Uv<'a> {
    F(f64),
    V(Vec<f64>),
    W(Vec<f32>),
    T(&'a Tex),
}
pub(crate) type Us<'a> = Vec<(&'static str, Uv<'a>)>;

fn v<const N: usize>(a: [f64; N]) -> Uv<'static> {
    Uv::V(a.to_vec())
}

struct Prof {
    dcp: *const crate::info::Dcp,
    tone: Tex,
    hsm: Option<Tex>,
    hsm_g: f64,
    la: Option<(*const HueSat, Tex)>,
    lb: Option<(*const HueSat, Tex)>,
}

struct Color {
    key: String,
    wb: [f64; 3],
    cam: Vec<f32>,
    rendered: bool,
    /// The profile's tables in use (None: no Adobe rendering).
    dcp: Option<(Option<[f64; 4]>, Option<[f64; 4]>, Option<[f64; 4]>)>,
}

struct GlowLevel {
    a: Target,
    b: Target,
    w: u32,
    h: u32,
}

struct Glow {
    w: u32,
    h: u32,
    levels: Vec<GlowLevel>,
    res: Vec<Option<Target>>,
    out: Target,
    key: String,
}

/// The overview: half floats, camera RGB, w x h.
pub struct Source {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u16>,
}

pub struct Renderer<'g> {
    pub(crate) gpu: &'g Gpu,
    composer: Option<Box<crate::compose::Composer>>,
    /// Saving a document: the layers drawn (hidden ones too, psdsave.js saveDrawList) and what's read back.
    pub save_list: Option<Vec<serde_json::Value>>,
    pub capture: Option<crate::compose::Capture>,
    pub log: Option<RefCell<Vec<Logged>>>,
    curve_tex: Tex,
    hue_tex: Tex,
    blank: Tex,
    src: Option<(Tex, Source)>,
    /// A full-resolution part of the photo: its texture, rect and safe rect (photo 0-1).
    hi: Option<(Tex, [f64; 4], [f64; 4])>,
    /// Exports: sharp copies of what Retouch clones and stretches copy from, by op (or layer) id.
    op_hi: HashMap<String, (Tex, [f64; 4])>,
    guide: Option<[Target; 3]>,
    guide_key: String,
    chroma: Option<[Target; 2]>,
    chroma_key: String,
    chroma_on: bool,
    noise: Option<[f32; 12]>,
    noise_key: String,
    glow: Option<Glow>,
    glow_on: bool,
    glow_plan: Option<GlowPlan>,
    prof: Option<Prof>,
    color: Option<Color>,
    curve_key: Option<String>,
    hue_key: Option<Vec<f64>>,
    /// The look in the hue texture's lower rows, and its size (0: none).
    look_key: Option<usize>,
    look_n: f64,
    lum_sorted: Option<Vec<f32>>,
    /// The guide as another graphics chip read it (comparing with 3.x: its read-back stands in for this chip's).
    pub guide_read: Option<Vec<f32>>,
    air_y: Option<f64>,
    key_l: Option<f64>,
    span_l: f64,
    /// The shown masks of the settings being drawn (copied: the settings hold them as JSON).
    masks: Vec<serde_json::Value>,
    rasters: crate::masks::Rasters,
    /// Mask textures, four masks to one (RGBA), with the images in them.
    mask_tex: Vec<(Tex, Vec<Arc<Vec<u8>>>)>,
    mask_curve_key: Vec<Option<[Vec<[f64; 2]>; 4]>>,
    /// How the selected mask is shown on screen (none: not shown).
    pub mask_view: Option<MaskView>,
    /// The histogram's render: counted in Lightroom's Melissa RGB (ProPhoto colours, sRGB tones), as 3.x's.
    pub melissa: bool,
    /// J: clipped shadows and highlights shown in colour (3.x uShowClip).
    pub show_clip: bool,
}

/// The mask overlay (renderer.js maskUniforms' `view`).
#[derive(Clone, Debug, PartialEq)]
pub struct MaskView {
    /// The mask's id.
    pub id: String,
    pub color: [f64; 3],
    pub opacity: f64,
    /// 0 color, 1 both, 2 outline, 3 matte, 4 image (MASK_STYLES).
    pub style: f64,
    pub line: f64,
    /// An AI selection (drawn without the soft edge).
    pub ai: bool,
    /// Showing what Point Color picks.
    pub point: bool,
    pub no_overlay: bool,
}

impl<'g> Renderer<'g> {
    pub fn new(gpu: &'g Gpu, log: bool) -> Renderer<'g> {
        let log = log.then(|| RefCell::new(Vec::new()));
        let mut r = Renderer {
            gpu,
            composer: None,
            save_list: None,
            capture: None,
            op_hi: HashMap::new(),
            curve_tex: gpu.tex(Fmt::Rgba16f, 1, 1, None),
            hue_tex: gpu.tex(Fmt::Rgba16f, 1, 1, None),
            blank: gpu.tex(Fmt::Rgb16f, 1, 1, Some(Data::F32(&[0.0; 3]))),
            log,
            src: None,
            hi: None,
            guide: None,
            guide_key: String::new(),
            chroma: None,
            chroma_key: String::new(),
            chroma_on: false,
            noise: None,
            noise_key: String::new(),
            glow: None,
            glow_on: false,
            glow_plan: None,
            prof: None,
            color: None,
            curve_key: None,
            hue_key: None,
            look_key: None,
            look_n: 0.0,
            lum_sorted: None,
            guide_read: None,
            air_y: None,
            key_l: None,
            span_l: 0.0,
            masks: Vec::new(),
            rasters: Default::default(),
            mask_tex: Vec::new(),
            mask_curve_key: Vec::new(),
            mask_view: None,
            melissa: false,
            show_clip: false,
        };
        let rows = 1 + MAX_MASKS as u32;
        r.curve_tex = r.texture(Fmt::Rgba16f, CURVE_SIZE as u32, rows, &vec![0.0; CURVE_SIZE * rows as usize * 4], Filter::Linear, Wrap::Clamp);
        r.hue_tex = r.texture(Fmt::Rgba16f, HUE_SIZE as u32, HUE_ROWS, &vec![0.0; HUE_SIZE * HUE_ROWS as usize * 4], Filter::Linear, Wrap::Repeat);
        r.blank = r.texture(Fmt::Rgb16f, 1, 1, &[0.0; 3], Filter::Linear, Wrap::Clamp);
        r
    }

    pub(crate) fn note(&self, l: Logged) {
        if let Some(log) = &self.log {
            log.borrow_mut().push(l);
        }
    }

    fn texture(&self, fmt: Fmt, w: u32, h: u32, data: &[f32], filter: Filter, wrap: Wrap) -> Tex {
        self.note(Logged::Data { tex: (w, h, fmt), rect: [0, 0, w, h], data: data.to_vec() });
        self.gpu.texture(fmt, w, h, Some(Data::F32(data)), filter, wrap, false)
    }

    fn upload(&self, t: &Tex, x: u32, y: u32, w: u32, h: u32, data: &[f32]) {
        self.note(Logged::Data { tex: (t.w, t.h, t.fmt), rect: [x, y, w, h], data: data.to_vec() });
        self.gpu.upload(t, x, y, w, h, Data::F32(data));
    }

    fn target(&self, w: u32, h: u32, fmt: Fmt) -> Target {
        self.gpu.target(w, h, fmt, false)
    }

    pub(crate) fn draw(&self, name: &str, target: &Target, us: &Us) {
        let owned: Vec<Vec<f32>> = us
            .iter()
            .map(|(_, u)| match u {
                Uv::F(x) => vec![*x as f32],
                Uv::V(a) => a.iter().map(|x| *x as f32).collect(),
                Uv::W(a) => a.clone(),
                Uv::T(_) => Vec::new(),
            })
            .collect();
        let mut list: Vec<(&str, U)> = Vec::with_capacity(us.len());
        for ((k, u), o) in us.iter().zip(&owned) {
            list.push((k, match u {
                Uv::F(_) => U::F(o[0]),
                Uv::T(t) => U::T(t),
                _ => U::V(o),
            }));
        }
        if let Some(log) = &self.log {
            let u = us
                .iter()
                .zip(&owned)
                .map(|((k, u), o)| (k.to_string(), if let Uv::T(t) = u { LV::T(t.w, t.h, t.fmt) } else { LV::N(o.clone()) }))
                .collect();
            log.borrow_mut().push(Logged::Draw { name: name.into(), target: (target.w, target.h, target.fmt), u });
        }
        self.gpu.draw(name, target, &list, None);
    }

    fn src(&self) -> &(Tex, Source) {
        self.src.as_ref().expect("no photo")
    }

    /// The whole photo (the overview).
    pub fn set_source(&mut self, frame: Source) {
        let tex = self.gpu.tex(Fmt::Rgb16f, frame.w, frame.h, Some(Data::Half(&frame.data)));
        self.src = Some((tex, frame));
        self.guide_key.clear();
        self.noise_key.clear();
        self.key_l = None;
        if let Some(g) = &mut self.glow {
            g.key.clear();
        }
    }

    /// A full-resolution part of the photo (rect in photo coordinates, 0-1), or none.
    pub fn set_hi(&mut self, part: Option<(&Source, [f64; 4])>) {
        self.hi = part.map(|(f, rect)| (self.gpu.tex(Fmt::Rgb16f, f.w, f.h, Some(Data::Half(&f.data))), rect, rect));
    }

    /// Sharp parts of the photo for Retouch clones and stretches (id, part, rect in photo coordinates).
    pub fn set_op_hi(&mut self, parts: Vec<(String, Source, [f64; 4])>) {
        self.op_hi = parts.into_iter().map(|(id, f, rect)| (id, (self.gpu.tex(Fmt::Rgb16f, f.w, f.h, Some(Data::Half(&f.data))), rect))).collect();
    }

    fn color_key(s: &Settings) -> String {
        format!("{}|{}|{}|{}|{}|{}|{}|{}|{}|{}", s.profile, s.wb, s.g("temp"), s.g("tint"), s.g("redHue"), s.g("redSat"), s.g("greenHue"), s.g("greenSat"), s.g("blueHue"), s.g("blueSat"))
    }

    fn update_color(&mut self, info: &Info, s: &Settings) {
        let key = Self::color_key(s);
        if self.color.as_ref().is_some_and(|c| c.key == key) {
            return;
        }
        let (wb, matrix, g) = camera_transform(info, s);
        let cam = gl_mat(&mul3(&luts::calibration_matrix(s), &matrix));
        let r = adobe_rendering(info, &s.profile);
        let dcp = r.map(|r| self.update_profile(&r, g));
        self.color = Some(Color { key, wb, cam, rendered: info.rendered, dcp });
    }

    /// The profile's tables on the graphics card; returns the dims of the hue/sat map and the two look tables.
    fn update_profile(&mut self, r: &Rendering, g: f64) -> (Option<[f64; 4]>, Option<[f64; 4]>, Option<[f64; 4]>) {
        let id = Arc::as_ptr(&r.dcp);
        let table = |me: &Self, w, h, data: &[f32], fmt| me.texture(fmt, w, h, data, Filter::Nearest, Wrap::Clamp);
        let map_tex = |me: &Self, m: &HueSat| {
            let (w, h, px) = hue_sat_pixels(m);
            table(me, w, h, &px, Fmt::Rgba32f)
        };
        let dims = |m: &HueSat| [m.dims[0] as f64, m.dims[1] as f64, m.dims[2] as f64, if m.srgb { 1.0 } else { 0.0 }];
        let same = self.prof.as_ref().is_some_and(|p| p.dcp == id);
        if !same {
            let tone = table(self, TONE_SIZE as u32, 1, &tone_table(&r.dcp), Fmt::R32f);
            let (hsm, la, lb) = match self.prof.take() {
                Some(o) => (o.hsm, o.la, o.lb),
                None => (None, None, None),
            };
            self.prof = Some(Prof { dcp: id, tone, hsm, hsm_g: f64::NAN, la, lb });
        }
        let hsm = hue_sat_for(&r.dcp, g);
        if let Some(m) = &hsm {
            let p = self.prof.as_ref().unwrap();
            if !same || p.hsm_g != g {
                let t = map_tex(self, m);
                let p = self.prof.as_mut().unwrap();
                p.hsm = Some(t);
                p.hsm_g = g;
            }
        }
        let la = r.tables.first();
        let lb = r.tables.get(1);
        for (k, t) in [(0, la), (1, lb)] {
            let ptr = t.map(|x| x as *const HueSat);
            let p = self.prof.as_ref().unwrap();
            let cur = if k == 0 { &p.la } else { &p.lb };
            if cur.as_ref().map(|c| c.0) != ptr {
                let new = t.map(|m| (m as *const HueSat, map_tex(self, m)));
                let p = self.prof.as_mut().unwrap();
                if k == 0 {
                    p.la = new;
                } else {
                    p.lb = new;
                }
            }
        }
        (hsm.as_ref().map(dims), la.map(dims), lb.map(dims))
    }

    /// The colour uniforms (update_color first).
    fn color_us(&self) -> Us<'_> {
        let c = self.color.as_ref().unwrap();
        let mut us: Us = vec![("uWB", v(c.wb)), ("uPicture", Uv::F(if c.rendered { 1.0 } else { 0.0 })), ("uCam", Uv::W(c.cam.clone()))];
        let none = [0.0; 4];
        let b = &self.blank;
        match (&c.dcp, &self.prof) {
            (Some((hsm, la, lb)), Some(p)) => {
                us.push(("uDcp", Uv::F(1.0)));
                us.push(("uHsm", Uv::T(if hsm.is_some() { p.hsm.as_ref().unwrap() } else { b })));
                us.push(("uHsmDims", v(hsm.unwrap_or(none))));
                us.push(("uLookA", Uv::T(if la.is_some() { &p.la.as_ref().unwrap().1 } else { b })));
                us.push(("uLookADims", v(la.unwrap_or(none))));
                us.push(("uLookB", Uv::T(if lb.is_some() { &p.lb.as_ref().unwrap().1 } else { b })));
                us.push(("uLookBDims", v(lb.unwrap_or(none))));
                us.push(("uTone", Uv::T(&p.tone)));
                us.push(("uS2P", Uv::W(gl_mat(&profile::srgb_to_pp()))));
                us.push(("uP2S", Uv::W(gl_mat(&profile::pp_to_srgb()))));
            }
            _ => {
                us.push(("uDcp", Uv::F(0.0)));
                for k in ["uHsm", "uLookA", "uLookB", "uTone"] {
                    us.push((k, Uv::T(b)));
                }
                for k in ["uHsmDims", "uLookADims", "uLookBDims"] {
                    us.push((k, v(none)));
                }
            }
        }
        us
    }

    /// Rebuilds the blurred brightness guide when the photo or white balance changes.
    pub fn update_guide(&mut self, info: &Info, s: &Settings) {
        let key = Self::color_key(s);
        if self.guide.is_some() && key == self.guide_key {
            return;
        }
        let (sw, sh) = (self.src().1.w as f64, self.src().1.h as f64);
        let scale = GUIDE_EDGE / sw.max(sh);
        let gw = 8f64.max(js_round(sw * scale)) as u32;
        let gh = 8f64.max(js_round(sh * scale)) as u32;
        if !self.guide.as_ref().is_some_and(|g| g[0].w == gw && g[0].h == gh) {
            self.guide = Some([0, 1, 2].map(|_| self.target(gw, gh, Fmt::Rgba16f)));
        }
        self.update_color(info, s);
        let [a, b, c] = self.guide.as_ref().unwrap();
        let mut us: Us = vec![("uSrc", Uv::T(&self.src().0)), ("uOutSize", v([gw as f64, gh as f64]))];
        us.extend(self.color_us());
        self.draw("down", a, &us);
        let sigma = gw.max(gh) as f64 / 45.0;
        self.draw("blur", b, &vec![("uTex", Uv::T(&a.tex)), ("uStep", v([1.0 / gw as f64, 0.0])), ("uSigma", Uv::F(sigma))]);
        self.draw("blur", c, &vec![("uTex", Uv::T(&b.tex)), ("uStep", v([0.0, 1.0 / gh as f64])), ("uSigma", Uv::F(sigma))]);
        self.air_y = None;
        self.lum_sorted = None;
        self.guide_key = key;
        self.chroma_key.clear();
    }

    fn update_chroma(&mut self, info: &Info, s: &Settings) {
        if !(s.g("nrColor") > 0.0 || self.masks.iter().any(|m| crate::masks::adj_of(m, "moire") > 0.0)) {
            self.chroma_on = false;
            return;
        }
        self.chroma_on = true;
        let remeasure = self.noise_key != self.guide_key;
        if self.chroma.is_some() && self.chroma_key == self.guide_key && !remeasure {
            return;
        }
        let (sw, sh) = (self.src().1.w as f64, self.src().1.h as f64);
        let cw = 8f64.max(js_round(sw / 2.0)) as u32;
        let ch = 8f64.max(js_round(sh / 2.0)) as u32;
        if !self.chroma.as_ref().is_some_and(|c| c[0].w == cw && c[0].h == ch) {
            self.chroma = Some([0, 1].map(|_| self.target(cw, ch, Fmt::Rgba16f)));
        }
        self.update_color(info, s);
        if remeasure || self.noise.is_none() {
            let c = self.color.as_ref().unwrap();
            let cam: [f32; 9] = std::array::from_fn(|i| c.cam[i]);
            let f = &self.src().1;
            self.noise = Some(luts::noise_model(f.w as usize, f.h as usize, &f.data, c.wb, cam));
            self.noise_key = self.guide_key.clone();
        }
        let sigma = 1.5f64.max(cw.max(ch) as f64 / CNR_DIV);
        let [a, b] = self.chroma.as_ref().unwrap();
        let mut us: Us = vec![("uSrc", Uv::T(&self.src().0)), ("uOutSize", v([cw as f64, ch as f64]))];
        us.extend(self.color_us());
        self.draw("cnrDown", a, &us);
        let noise = self.noise.unwrap().to_vec();
        let div = (sw / cw as f64) * (sh / ch as f64);
        fn blur<'a>(t: &'a Tex, step: [f64; 2], sigma: f64, noise: &[f32], div: f64) -> Us<'a> {
            vec![("uTex", Uv::T(t)), ("uStep", v(step)), ("uSigma", Uv::F(sigma)), ("uRange", Uv::F(1.0)), ("uNoise", Uv::W(noise.to_vec())), ("uNoiseDiv", Uv::F(div))]
        }
        self.draw("cnrBlur", b, &blur(&a.tex, [1.0 / cw as f64, 0.0], sigma, &noise, div));
        self.draw("cnrBlur", a, &blur(&b.tex, [0.0, 1.0 / ch as f64], sigma, &noise, div));
        self.chroma_key = self.guide_key.clone();
    }

    fn update_glow(&mut self, info: &Info, s: &Settings, geo: &Geometry) {
        if !(luts::glow_used(s) || self.masks.iter().any(|m| crate::masks::adj_of(m, "glow") > 0.0)) {
            self.glow_on = false;
            return;
        }
        self.glow_on = true;
        let look = look_for(info, s);
        let exposure = s.g("exposure") + look.exposure;
        let plan = luts::glow_plan(s, exposure, &geo.oriented_to_photo());
        let key = format!("{}|{}|{:?}", self.guide_key, geo.rot, GlowPlan { amount: 0.0, ..plan.clone() });
        self.glow_plan = Some(plan.clone());
        if self.glow.as_ref().is_some_and(|g| g.key == key) {
            return;
        }
        let (sw, sh) = (self.src().1.w as f64, self.src().1.h as f64);
        let scale = 1f64.min(luts::GLOW_EDGE / sw.max(sh));
        let w0 = 8f64.max(js_round(sw * scale)) as u32;
        let h0 = 8f64.max(js_round(sh * scale)) as u32;
        if !self.glow.as_ref().is_some_and(|g| g.w == w0 && g.h == h0) {
            let mut levels = Vec::new();
            let (mut w, mut h) = (w0, h0);
            for _ in 0..LEVELS {
                levels.push(GlowLevel { a: self.target(w, h, Fmt::Rgba16f), b: self.target(w, h, Fmt::Rgba16f), w, h });
                w = 4.max(w.div_ceil(2));
                h = 4.max(h.div_ceil(2));
            }
            let out = self.target(w0, h0, Fmt::Rgba16f);
            self.glow = Some(Glow { w: w0, h: h0, levels, res: Vec::new(), out, key: String::new() });
        }
        self.update_color(info, s);
        let edge = w0.max(h0) as f64;
        let w = [plan.w[0], plan.w[1], plan.w[2], 1f64.max(plan.pre * edge * 12f64.sqrt())];
        {
            let g = self.glow.as_ref().unwrap();
            let mut us: Us = vec![
                ("uSrc", Uv::T(&self.src().0)),
                ("uOutSize", v([w0 as f64, h0 as f64])),
                ("uGlowGain", Uv::F(plan.gain)),
                ("uGlowMode", Uv::F(plan.mode)),
                ("uGlowW", v(w)),
                ("uContrast", Uv::F(look.contrast)),
            ];
            us.extend(self.color_us());
            self.draw("glowSrc", &g.levels[0].a, &us);
        }
        let level_for = |px: f64, per: f64| 0f64.max(((LEVELS - 1) as f64).min((px / per).log2().floor())) as usize;
        let mut need = 0;
        let mut jobs: Vec<Option<usize>> = vec![None, None];
        if let Some(_) = plan.dir {
            let i = 0f64.max(((LEVELS - 1) as f64).min((plan.len * edge / 48.0).log2().ceil())) as usize;
            jobs[0] = Some(i);
            need = i;
        } else {
            for k in 0..2 {
                if plan.mix[k] > 0.0 {
                    let i = level_for(plan.blur[k] * edge, 3.0);
                    jobs[k] = Some(i);
                    need = need.max(i);
                }
            }
        }
        {
            let g = self.glow.as_ref().unwrap();
            for i in 1..=need {
                let l = &g.levels[i];
                self.draw("glowDown", &l.a, &vec![("uTex", Uv::T(&g.levels[i - 1].a.tex)), ("uOutSize", v([l.w as f64, l.h as f64]))]);
            }
        }
        // A result target per blur, at the size of the level it ran at.
        for k in 0..2 {
            let Some(i) = jobs[k] else { continue };
            let g = self.glow.as_ref().unwrap();
            let (lw, lh) = (g.levels[i].w, g.levels[i].h);
            let fits = g.res.get(k).and_then(|r| r.as_ref()).is_some_and(|r| r.w == lw && r.h == lh);
            if !fits {
                let t = self.target(lw, lh, Fmt::Rgba16f);
                let g = self.glow.as_mut().unwrap();
                while g.res.len() <= k {
                    g.res.push(None);
                }
                g.res[k] = Some(t);
            }
        }
        let g = self.glow.as_ref().unwrap();
        let mut tex: [&Tex; 2] = [&self.blank, &self.blank];
        if let Some(dir) = plan.dir {
            let i = jobs[0].unwrap();
            let l = &g.levels[i];
            let le = l.w.max(l.h) as f64;
            let (tx, ty) = (dir[0] * l.w as f64, dir[1] * l.h as f64);
            let n = crate::color::js_hypot(&[tx, ty]);
            let n = if n == 0.0 { 1.0 } else { n };
            let u = [tx / n, ty / n];
            let vv = [-u[1], u[0]];
            self.draw("blur", &l.b, &vec![("uTex", Uv::T(&l.a.tex)), ("uStep", v([vv[0] / l.w as f64, vv[1] / l.h as f64])), ("uSigma", Uv::F(0.05f64.max(plan.across * le)))]);
            let r = g.res[0].as_ref().unwrap();
            self.draw("glowLine", r, &vec![("uTex", Uv::T(&l.b.tex)), ("uStep", v([u[0] / l.w as f64, u[1] / l.h as f64])), ("uLen", Uv::F(plan.len * le)), ("uOneSided", Uv::F(plan.one))]);
            tex[0] = &r.tex;
        } else {
            for k in 0..2 {
                let Some(i) = jobs[k] else { continue };
                let l = &g.levels[i];
                let sigma = 0.05f64.max(plan.blur[k] * l.w.max(l.h) as f64);
                let r = g.res[k].as_ref().unwrap();
                self.draw("blur", &l.b, &vec![("uTex", Uv::T(&l.a.tex)), ("uStep", v([1.0 / l.w as f64, 0.0])), ("uSigma", Uv::F(sigma))]);
                self.draw("blur", r, &vec![("uTex", Uv::T(&l.b.tex)), ("uStep", v([0.0, 1.0 / l.h as f64])), ("uSigma", Uv::F(sigma))]);
                tex[k] = &r.tex;
            }
        }
        self.draw("glowMix", &g.out, &vec![("uG0", Uv::T(tex[0])), ("uG1", Uv::T(tex[1])), ("uGlowW", v(plan.mix)), ("uGlowTint", v(plan.tint)), ("uOutSize", v([w0 as f64, h0 as f64]))]);
        self.glow.as_mut().unwrap().key = key;
    }

    /// The guide's brightness (log2 scene light), sorted; read back once per guide.
    fn guide_lum(&mut self) -> &[f32] {
        if self.lum_sorted.is_none() {
            let a = &self.guide.as_ref().unwrap()[0];
            let px = match &self.guide_read {
                Some(p) if p.len() == (a.w * a.h * 4) as usize => p.clone(),
                _ => self.gpu.read_f32(a, 0, 0, a.w, a.h),
            };
            let mut lum: Vec<f32> = px.chunks_exact(4).map(|p| p[0]).collect();
            lum.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
            self.lum_sorted = Some(lum);
        }
        self.lum_sorted.as_ref().unwrap()
    }

    /// What the adaptive sliders need from the photo itself (Dehaze's airlight, the middle brightness).
    fn measure(&mut self, s: &Settings) {
        let mask_dehaze = self.masks.iter().any(|m| m["adj"]["dehaze"].as_f64().is_some_and(|v| v != 0.0));
        if (s.g("dehaze") != 0.0 || mask_dehaze) && self.air_y.is_none() {
            let lum = self.guide_lum();
            let v = lum[(lum.len() as f64 * 0.995).floor() as usize] as f64;
            self.air_y = Some(1f64.min(2f64.powf(v)));
        }
        if (s.g("shadows") > 0.0 || s.g("highlights") < 0.0 || s.g("contrast") != 0.0) && self.key_l.is_none() {
            let lum = self.guide_lum();
            let n = lum.len();
            let key = lum[n >> 1] as f64;
            let top = lum[(n - 1).min((n as f64 * 0.999).floor() as usize)] as f64;
            self.span_l = top - key;
            self.key_l = Some(key);
        }
    }

    /// Everything a render of these settings measures.
    pub fn prepare(&mut self, info: &Info, s: &Settings) -> Result<(), String> {
        self.update_guide(info, s);
        self.masks = crate::masks::shown(&s.masks).into_iter().cloned().collect();
        self.measure(s);
        Ok(())
    }

    fn update_luts(&mut self, s: &Settings, info: &Info) {
        let look = adobe_rendering(info, &s.profile).and_then(|r| r.curve);
        let ck = format!("{:?}|{}|{}|{}|{}|{}|{}|{}|{:?}", s.curves, s.g("pShadows"), s.g("pDarks"), s.g("pLights"), s.g("pHighlights"), s.or("pSplitS", 25.0), s.or("pSplitM", 50.0), s.or("pSplitH", 75.0), look);
        if self.curve_key.as_deref() != Some(&ck) {
            let t = luts::curve_table(s, look.as_deref());
            self.upload(&self.curve_tex, 0, 0, CURVE_SIZE as u32, 1, &t);
            self.curve_key = Some(ck);
        }
        let mut h = Vec::new();
        for i in 0..8 {
            for k in ["hue", "sat", "lum", "gray"] {
                h.push(s.g(&format!("{k}{i}")));
            }
        }
        if self.hue_key.as_ref() != Some(&h) {
            let t = luts::hue_table(s);
            self.upload(&self.hue_tex, 0, 0, HUE_SIZE as u32, 1, &t);
            self.hue_key = Some(h);
        }
        // The look's table sits in the rows below (looks.rs).
        let t = crate::looks::look_table(&s.look);
        if let Some(t) = &t {
            let k = Arc::as_ptr(t) as usize;
            if self.look_key != Some(k) {
                let (rows, data) = crate::looks::pack_look(t);
                self.upload(&self.hue_tex, 0, 1, crate::looks::LOOK_W as u32, rows as u32, &data);
                self.look_key = Some(k);
            }
        }
        self.look_n = t.map_or(0.0, |t| t.n as f64);
    }

    pub fn render(&mut self, info: &Info, s: &Settings, geo: &Geometry, frame: &Frame, out2frame: &Mat, target: &Target) -> Result<(), String> {
        self.prepare(info, s)?;
        self.update_luts(s, info);
        self.update_masks(geo);
        self.update_glow(info, s, geo);
        self.update_chroma(info, s);
        if !self.masks.is_empty() {
            self.update_mask_curves();
        }
        self.measure(s);
        let out2ori = mm(&geo.frame_to_oriented(frame), out2frame);
        // Retouch layers on top (compose.rs).
        let layers = self.save_list.clone().unwrap_or_else(|| crate::retouch::render_layers(&s.layers, None));
        if layers.is_empty() {
            self.draw_photo(info, s, geo, frame, out2frame, &out2ori, target);
            return Ok(());
        }
        let mut comp = self.composer.take().unwrap_or_default();
        let mut base = |r: &mut Renderer<'g>, t: &Target, m: Option<Mat>, op: Option<&str>| match m {
            None => r.draw_photo(info, s, geo, frame, out2frame, &out2ori, t),
            Some(m) => {
                // A clone's source or a photo layer: no mask overlay; a sharper source for that op where there is one.
                let view = r.mask_view.take();
                let sharp = op.and_then(|id| r.op_hi.get(id)).map(|(tex, rect)| (tex.clone(), *rect, *rect));
                let swap = sharp.is_some();
                let saved = if swap { std::mem::replace(&mut r.hi, sharp) } else { None };
                r.draw_photo(info, s, geo, frame, out2frame, &m, t);
                if swap {
                    r.hi = saved;
                }
                r.mask_view = view;
            }
        };
        comp.capture = self.capture.take();
        comp.render(self, &mut base, &layers, geo, &out2ori, target);
        self.capture = comp.capture.take();
        self.composer = Some(comp);
        Ok(())
    }

    fn draw_photo(&mut self, info: &Info, s: &Settings, geo: &Geometry, frame: &Frame, out2frame: &Mat, out2ori: &Mat, target: &Target) {
        self.update_color(info, s);
        let look = look_for(info, s);
        let key = self.key_l;
        let span = key.map(|_| self.span_l);
        let lift = lift_scale(span);
        let (cx, cy, half) = (geo.ow / 2.0, geo.oh / 2.0, geo.ow.max(geo.oh) / 2.0);
        let [ts, tm, th, tg] = luts::grade_tints(s);
        let grade_lum = [s.g("gShadowLum"), s.g("gMidLum"), s.g("gHighLum"), s.g("gGlobalLum")].map(|v| v / 100.0);
        let grade_on = [ts, tm, th, tg].iter().any(|t| t[2] != 0.0) || grade_lum.iter().any(|v| *v != 0.0);
        let defringe: f64 = if s.remove_ca { 0.5 } else { 0.0 };
        let crop = geo.frame(s.crop.as_ref());
        let out2vig = mm(&inv3(&geo.frame_to_oriented(&crop)), &mm(&geo.frame_to_oriented(frame), out2frame));
        let lens = geo.lens_for(s);
        let tmu = luts::tonemap_uniforms(s);
        let tone_map = if info.rendered && tmu.mode == 0.0 { 4.0 } else { tmu.mode };
        let src = &self.src().0;
        let b = &self.blank;
        let chroma = self.chroma.as_ref().filter(|_| self.chroma_on);
        let glow = self.glow.as_ref().filter(|_| self.glow_on);
        let plan = self.glow_plan.as_ref();
        let grain_px = (0.5 + (s.or("grainSize", 25.0) / 100.0) * 3.5) * 1f64.max(geo.ow.max(geo.oh) / 4000.0);
        let f = Uv::F;
        let mut us: Us = vec![
            ("uSrc", Uv::T(src)),
            ("uHi", Uv::T(self.hi.as_ref().map_or(b, |h| &h.0))),
            ("uHiRect", v(self.hi.as_ref().map_or([0.0; 4], |h| h.1))),
            ("uHiSafe", v(self.hi.as_ref().map_or([0.0; 4], |h| h.2))),
            ("uGuide", Uv::T(&self.guide.as_ref().unwrap()[2].tex)),
            ("uChroma", Uv::T(chroma.map_or(b, |c| &c[0].tex))),
            ("uChromaPx", v(chroma.map_or([0.0, 0.0], |c| [1.0 / c[0].w as f64, 1.0 / c[0].h as f64]))),
            ("uChromaOn", f(if chroma.is_some() { 1.0 } else { 0.0 })),
            ("uNoise", Uv::W(self.noise.map_or(vec![0.0; 12], |n| n.to_vec()))),
            ("uNoiseFull", f(if self.hi.is_some() { 1f64.max((geo.sw / self.src().1.w as f64) * (geo.sh / self.src().1.h as f64)) } else { 1.0 })),
            ("uGlow", Uv::T(glow.map_or(b, |g| &g.out.tex))),
            ("uGlowMix", v(match (glow, plan) {
                (Some(_), Some(p)) => [p.amount, p.mode, 0.0, 1.0],
                _ => [0.0; 4],
            })),
            ("uGlowF", v(match (glow, plan) {
                (Some(_), Some(p)) => p.fin,
                _ => [0.0; 4],
            })),
            ("uGlowF2", v(match (glow, plan) {
                (Some(_), Some(p)) => p.fin2,
                _ => [0.0; 4],
            })),
            ("uCurve", Uv::T(&self.curve_tex)),
            ("uHue", Uv::T(&self.hue_tex)),
            ("uLook", v([self.look_n, s.or("lookAmount", 100.0) / 100.0])),
            ("uOut2Ori", Uv::W(gl_mat(out2ori))),
            ("uOri2Photo", Uv::W(gl_mat(&geo.oriented_to_photo()))),
            ("uOriCenter", v([cx, cy])),
            ("uOriHalf", f(half)),
            ("uCornerR2", f((cx * cx + cy * cy) / (half * half))),
            ("uPersp", Uv::W(gl_mat(&perspective(s)))),
            ("uDistort", f((s.g("distortion") / 100.0) * 0.25)),
            ("uLensK", v(lens.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |l| l.k))),
            ("uLensC", v(lens.as_ref().map_or([0.5, 0.5], |l| l.c))),
            ("uLensN", v(lens.as_ref().map_or([1.0, 1.0], |l| l.n))),
            ("uLensVig", f(s.g("lensVignette") / 100.0)),
            ("uLensVigMid", f(s.or("lensVignetteMid", 50.0) / 100.0)),
            ("uDefringeP", f(defringe.max(s.g("defringePurple") / 20.0))),
            ("uDefringeG", f(defringe.max(s.g("defringeGreen") / 20.0))),
            ("uShadowTint", f(s.g("shadowTint") / 100.0)),
            ("uNrLumDetail", f(s.or("nrLumDetail", 50.0) / 100.0)),
            ("uNrLumContrast", f(s.g("nrLumContrast") / 100.0)),
            ("uNrColorDetail", f(s.or("nrColorDetail", 50.0) / 100.0)),
            ("uNrColorSmooth", f(s.or("nrColorSmooth", 50.0) / 100.0)),
            ("uVigStyle", f(if s.g("vignetteStyle") != 0.0 { s.g("vignetteStyle") } else { 1.0 })),
            ("uVigHighlights", f(s.g("vignetteHighlights") / 100.0)),
            ("uRefineSat", f(s.or("refineSat", 100.0) / 100.0)),
            ("uBW", f(if s.bw { 1.0 } else { 0.0 })),
            ("uGradeOn", f(if grade_on { 1.0 } else { 0.0 })),
            ("uGradeS", v(ts)),
            ("uGradeM", v(tm)),
            ("uGradeH", v(th)),
            ("uGradeG", v(tg)),
            ("uGradeLum", v(grade_lum)),
            ("uGradeShape", v([s.or("gBlending", 50.0) / 100.0, s.g("gBalance") / 100.0])),
            ("uGrain", v([s.g("grain") / 100.0, grain_px, s.or("grainRough", 50.0) / 100.0])),
            ("uOut2Crop", Uv::W(gl_mat(out2frame))),
            ("uPhotoPx", v([1.0 / geo.sw, 1.0 / geo.sh])),
            ("uOut2Vig", Uv::W(gl_mat(&out2vig))),
            ("uCropAspect", f(crop.hw / crop.hh)),
            ("uBg", v([0.2275, 0.2275, 0.2275])),
        ];
        us.extend(self.color_us());
        let contrast = s.g("contrast");
        us.extend([
            ("uExposure", f(s.g("exposure") + look.exposure)),
            ("uContrast", f(look.contrast)),
            ("uContrastSat", f(contrast / 100.0)),
            ("uConPivot", f(if contrast < 0.0 { contrast_pivot(span) } else { contrast_pivot(None) })),
            ("uToneMap", f(tone_map)),
            ("uTmA", v(tmu.a)),
            ("uTmB", v(tmu.b)),
            ("uTmHue", f(tmu.hue)),
            ("uHighlights", f(s.g("highlights") / 100.0)),
            ("uHlTop", f(highlight_top(key))),
            ("uShadows", f((if s.g("shadows") > 0.0 { s.g("shadows") * lift } else { s.g("shadows") }) / 100.0)),
            ("uWhites", f(s.g("whites") / 100.0)),
            ("uBlacks", f(s.g("blacks") / 100.0)),
            ("uTexture", f(s.g("texture") / 100.0)),
            ("uClarity", f(s.g("clarity") / 100.0)),
            ("uDehaze", f(s.g("dehaze") / 100.0)),
            ("uVibrance", f(s.g("vibrance") / 100.0)),
            ("uSaturation", f((1.0 + s.g("saturation") / 100.0) * look.saturation - 1.0)),
            ("uBaseSat", f(look.base_sat)),
            ("uAirY", f(self.air_y.filter(|a| *a != 0.0).unwrap_or(1.0))),
            ("uSharpen", f((s.g("sharpen") / 100.0) * 1.1)),
            ("uSharpenRadius", f(s.g("sharpenRadius"))),
            ("uSharpenDetail", f(s.g("sharpenDetail") / 100.0)),
            ("uSharpenMasking", f(s.g("sharpenMasking") / 100.0)),
            ("uNrLum", f(s.g("nrLuminance") / 100.0)),
            ("uNrColor", f(s.g("nrColor") / 100.0)),
            ("uVignette", f(s.g("vignette") / 100.0)),
            ("uVigMid", f(s.g("vignetteMidpoint") / 100.0)),
            ("uVigRound", f(s.g("vignetteRoundness") / 100.0)),
            ("uVigFeather", f(s.g("vignetteFeather") / 100.0)),
            ("uShowClip", f(if self.show_clip { 1.0 } else { 0.0 })),
            ("uMelissa", f(if self.melissa { 1.0 } else { 0.0 })),
            ("uOriSize", v([geo.ow, geo.oh])),
        ]);
        // maskUniforms, in its order.
        let shown: Vec<&serde_json::Value> = self.masks.iter().collect();
        let mut mu: HashMap<&str, Vec<f32>> = crate::masks::uniforms(&shown, geo.ow, geo.oh).into_iter().collect();
        for k in ["uME", "uMF", "uMP", "uMQ", "uMS"] {
            us.push((k, Uv::W(mu.remove(k).unwrap())));
        }
        let view = self.mask_view.as_ref();
        let sel = view.and_then(|w| self.masks.iter().position(|m| m["id"].as_str() == Some(&w.id))).map_or(-1.0, |i| i as f64);
        let n = self.masks.len();
        us.extend([("uPointView", f(if view.is_some_and(|w| w.point) { sel } else { -1.0 })), ("uMaskN", f(n as f64))]);
        for (i, k) in ["uMask0", "uMask1", "uMask2", "uMask3"].into_iter().enumerate() {
            us.push((k, Uv::T(if n > i * 4 { &self.mask_tex[i].0 } else { b })));
        }
        for k in ["uMA", "uMB", "uMC", "uMD", "uMR"] {
            us.push((k, Uv::W(mu.remove(k).unwrap())));
        }
        us.extend([
            ("uMaskView", f(if view.is_some_and(|w| w.no_overlay) { -1.0 } else { sel })),
            ("uMaskColor", v(view.map_or([1.0, 0.2, 0.3], |w| w.color))),
            ("uMaskOpacity", f(view.map_or(0.0, |w| w.opacity))),
            ("uMaskStyle", f(view.map_or(0.0, |w| w.style))),
            ("uMaskLine", f(view.map_or(1.5, |w| if w.line != 0.0 { w.line } else { 1.5 }))),
            ("uMaskFeather", f(if view.is_some_and(|w| w.ai) { 0.0 } else { 1.0 })),
        ]);
        self.draw("final", target, &us);
    }

    /// Puts the shown masks on the graphics card, four to a texture (one per
    /// channel); sent again only when a mask's shape changes.
    fn update_masks(&mut self, geo: &Geometry) {
        // Textures stay when fewer masks are shown (Before / After), until forget_masks.
        let groups = self.masks.len().div_ceil(4);
        if self.masks.is_empty() {
            return;
        }
        let rasters: Vec<crate::masks::Raster> = self.masks.iter().map(|m| self.rasters.get(m, geo.ow, geo.oh)).collect();
        for t in 0..groups {
            let group = &rasters[t * 4..(t * 4 + 4).min(rasters.len())];
            let (w, h) = (group[0].w, group[0].h);
            if let Some((tex, had)) = self.mask_tex.get(t) {
                if tex.w == w && tex.h == h && had.len() == group.len() && had.iter().zip(group).all(|(a, b)| Arc::ptr_eq(a, &b.data)) {
                    continue;
                }
            }
            let mut px = vec![0u8; (w * h * 4) as usize];
            for (c, r) in group.iter().enumerate() {
                for (i, v) in r.data.iter().enumerate() {
                    px[i * 4 + c] = *v;
                }
            }
            let data: Vec<Arc<Vec<u8>>> = group.iter().map(|r| r.data.clone()).collect();
            if self.log.is_some() {
                self.note(Logged::Data { tex: (w, h, Fmt::Rgba8), rect: [0, 0, w, h], data: px.iter().map(|v| *v as f32).collect() });
            }
            match self.mask_tex.get_mut(t) {
                Some((tex, had)) if tex.w == w && tex.h == h => {
                    self.gpu.upload(tex, 0, 0, w, h, Data::U8(&px));
                    *had = data;
                }
                _ => {
                    let tex = self.gpu.texture(Fmt::Rgba8, w, h, Some(Data::U8(&px)), Filter::Linear, Wrap::Clamp, false);
                    if t < self.mask_tex.len() {
                        self.mask_tex[t] = (tex, data);
                    } else {
                        self.mask_tex.push((tex, data));
                    }
                }
            }
        }
    }

    /// Each mask's own curve (Curve section), one row per mask after the photo's.
    fn update_mask_curves(&mut self) {
        let key: Vec<Option<[Vec<[f64; 2]>; 4]>> = self.masks.iter().map(crate::masks::curves).collect();
        if key == self.mask_curve_key {
            return;
        }
        for (i, c) in key.iter().enumerate() {
            if let Some(c) = c {
                let t = luts::curve_table_of(c);
                self.upload(&self.curve_tex, 0, i as u32 + 1, CURVE_SIZE as u32, 1, &t);
            }
        }
        self.mask_curve_key = key;
    }

    /// Lets go of the mask images (another photo, or leaving Develop).
    pub fn forget_masks(&mut self) {
        self.rasters.clear();
        self.mask_tex.clear();
        self.mask_curve_key.clear();
    }

    /// Renders a w x h tile and returns its 8-bit pixels (bottom row first).
    pub fn render_tile(&mut self, info: &Info, s: &Settings, geo: &Geometry, frame: &Frame, out2frame: &Mat, w: u32, h: u32) -> Result<Vec<u8>, String> {
        let t = self.target(w, h, Fmt::Rgba8);
        self.render(info, s, geo, frame, out2frame, &t)?;
        Ok(self.gpu.read_u8(&t, 0, 0, w, h))
    }
}

/// The overview file `fr4 inputs` writes ("FRIM", w, h, then half floats).
pub fn parse_frame(b: &[u8]) -> Result<Source, String> {
    if b.len() < 16 || u32::from_le_bytes([b[0], b[1], b[2], b[3]]) != 0x4d495246 {
        return Err("bad image data".into());
    }
    let w = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    let h = u32::from_le_bytes([b[8], b[9], b[10], b[11]]);
    let n = (w * h * 3) as usize;
    if b.len() < 16 + n * 2 {
        return Err("image data cut short".into());
    }
    let data = b[16..16 + n * 2].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Ok(Source { w, h, data })
}
