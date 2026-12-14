//! Masks in Develop (3.x src/components/masks.jsx and ai.jsx): the mask list on
//! the left, the selected mask's sliders on the right, on-photo handles for
//! gradients, and AI selections (Subject, Sky, Background, People, Skin,
//! Landscape) worked out on this computer.

use super::engine::Job;
use super::{panels, Develop};
use crate::theme::*;
use crate::widgets;
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Ui};
use flightroom_ai::{Ai, Status};
use flightroom_engine::masks::MAX_MASKS;
use flightroom_engine::render::MaskView;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

pub(super) const OVERLAY_STYLES: [&str; 5] = ["Color overlay", "Color and outline", "Outline only", "White on black", "Image on black"];
const OVERLAY_COLORS: [[u8; 3]; 7] = [[0xff, 0x3b, 0x5c], [0xff, 0x9f, 0x1a], [0xff, 0xe1, 0x4d], [0x3d, 0xdc, 0x84], [0x3d, 0xb8, 0xff], [0x8b, 0x7b, 0xff], [0xff, 0xff, 0xff]];

/// A chevron toggle with a 13 px title (3.x .preset-toggle). True when clicked.
pub(super) fn section_toggle(ui: &mut Ui, title: &str, open: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(160.0), 20.0), Sense::click());
    let c = if resp.hovered() { TEXT } else { TEXT };
    crate::theme::icon(if *open { "chevD" } else { "chevR" }, 12.0, MUTED).paint_at(ui, Rect::from_center_size(egui::pos2(r.left() + 6.0, r.center().y), egui::vec2(12.0, 12.0)));
    ui.painter().text(egui::pos2(r.left() + 18.0, r.center().y), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(13.0), c);
    if resp.clicked() {
        *open = !*open;
        return true;
    }
    false
}

/// What each AI tool needs downloaded, and the task the models run.
pub(super) const AI_TYPES: [(&str, &str, &str, &str); 6] = [
    ("subject", "Subject", "subject", "subject"),
    ("sky", "Sky", "landscape", "landscape"),
    ("background", "Background", "subject", "subject"),
    ("people", "People", "people", "people"),
    ("skin", "Skin", "people", "people"),
    ("landscape", "Landscape", "landscape", "landscape"),
];
const FEATURE_LABEL: [(&str, &str); 5] = [
    ("subject", "Subject and Background"),
    ("landscape", "Sky and Landscape"),
    ("people", "People"),
    ("denoise", "AI Denoise"),
    ("grade", "AI grade (vision model)"),
];
pub(super) const PART_TYPES: [(&str, &str); 4] = [
    ("brush", "Brush"),
    ("linear", "Linear gradient"),
    ("radial", "Radial gradient"),
    ("luminance", "Luminance range"),
];
const PERSON_PARTS: [(&str, &str); 5] = [
    ("", "Entire person"),
    ("face", "Face skin"),
    ("skin", "Body skin"),
    ("hair", "Hair"),
    ("clothes", "Clothes"),
];
/// Lightroom's effect presets for masks.
pub(super) const PRESETS: [(&str, &[(&str, f64)]); 9] = [
    ("Burn (Darken)", &[("exposure", -0.3)]),
    ("Dodge (Lighten)", &[("exposure", 0.25)]),
    (
        "Iris Enhance",
        &[("exposure", 0.35), ("clarity", 40.0), ("saturation", 40.0)],
    ),
    ("Soften Skin", &[("clarity", -100.0), ("sharpness", 25.0)]),
    (
        "Soften Skin (Lite)",
        &[("clarity", -50.0), ("sharpness", 25.0)],
    ),
    (
        "Teeth Whitening",
        &[("exposure", 0.4), ("saturation", -60.0)],
    ),
    ("Clarity", &[("clarity", 50.0)]),
    ("Sharpness", &[("sharpness", 50.0)]),
    ("Saturation", &[("saturation", 50.0)]),
];

pub enum AiMsg {
    Status(Status),
    Progress {
        done: u64,
        total: u64,
    },
    Installed {
        feature: String,
        err: Option<String>,
    },
}

/// A one-time model download being asked about or running.
pub struct Download {
    feature: String,
    size: u64,
    run: Option<(u64, u64)>,
    err: Option<String>,
}

impl Download {
    pub fn new(feature: &str, size: u64) -> Download {
        Download {
            feature: feature.to_string(),
            size,
            run: None,
            err: None,
        }
    }
}

/// People and Landscape: what was found, to pick from.
pub struct Pick {
    kind: String,
    results: Vec<(String, u32, u32, Arc<Vec<u8>>)>,
    on: HashSet<String>,
    separate: bool,
    target: Option<(String, String)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    LinFull,
    LinZero,
    LinMove,
    RadMove,
    RadX,
    RadY,
    RadTurn,
}

pub struct Masking {
    /// The mask panel is shown (the M key or the Masks button).
    pub on: bool,
    /// The selected mask and part (ids).
    pub sel: Option<(String, String)>,
    pub overlay: bool,
    /// Outlines and pins on the photo (H), and the overlay's look (3.x OverlaySettings).
    pub pins: bool,
    pub ov_style: usize,
    pub ov_color: [u8; 3],
    pub ov_opacity: f64,
    pub ov_line: f64,
    pub ai: Arc<Ai>,
    tx: Sender<AiMsg>,
    rx: Receiver<AiMsg>,
    status: Option<Status>,
    pub download: Option<Download>,
    /// An AI tool waiting on its download or its result: kind, and the mask to add to (id, mode).
    want: Option<(String, Option<(String, String)>)>,
    /// What the AI is finding now, and since when.
    pub busy: Option<(String, Instant)>,
    pick: Option<Pick>,
    /// AI results by photo and task (the same selection is often used again).
    results: HashMap<(String, String), Vec<(String, u32, u32, Arc<Vec<u8>>)>>,
    drag: Option<Handle>,
    seq: u32,
    /// Said once the AI is done.
    pub toast: Option<String>,
    /// The brush (3.x "flightroom-brush") and the mask panel's options ("flightroom-mask-options").
    pub brush: Brush,
    pub opts: MaskOpts,
    /// The mask panel's Curve tab and Color tint pop-up.
    pub curve_tab: String,
    pub tint_open: bool,
    /// Picking a colour for Point Color on the photo.
    pub sampling: bool,
    /// Painting (the last pointer spot) or drawing a gradient (where it started, 0-1).
    pub(super) paint: Option<Pos2>,
    pub(super) draw: Option<(f64, f64)>,
    /// A mask being renamed (id, text), the Add / Subtract menu open under a mask.
    renaming: Option<(String, String)>,
    part_menu_for: Option<(String, &'static str)>,
    /// The masks' thumbnails (made from their parts), and decoded AI parts for them.
    thumbs: HashMap<String, (u64, egui::TextureHandle, Instant)>,
    thumb_ai: HashMap<String, Arc<Vec<u8>>>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Brush {
    pub size: f64,
    pub feather: f64,
    pub flow: f64,
    pub erase: bool,
}
impl Default for Brush {
    fn default() -> Self {
        Brush { size: 20.0, feather: 50.0, flow: 100.0, erase: false }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MaskOpts {
    #[serde(rename = "resetAuto")]
    pub reset_auto: bool,
    pub open: HashMap<String, bool>,
    pub visualize: bool,
}
impl Default for MaskOpts {
    fn default() -> Self {
        MaskOpts { reset_auto: true, open: [("tone".to_string(), true), ("color".to_string(), true)].into(), visualize: false }
    }
}

/// A small settings object kept between launches: 4.0's file, or on the first start 3.x's localStorage key.
fn stored<T: serde::de::DeserializeOwned + serde::Serialize + Default>(file: &str, key3: &str) -> T {
    let path = crate::config::data_dir().join(file);
    if let Ok(b) = std::fs::read(&path) {
        return serde_json::from_slice(&b).unwrap_or_default();
    }
    let v: T = if std::env::var("FR4_HOME").is_err() {
        flightroom_core::webstore::flightroom3_dir()
            .and_then(|d| flightroom_core::webstore::read(&d, |k| k == key3).ok())
            .and_then(|m| m.get(key3).cloned())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    } else {
        T::default()
    };
    keep(file, &v);
    v
}

pub(super) fn keep<T: serde::Serialize>(file: &str, v: &T) {
    let _ = std::fs::create_dir_all(crate::config::data_dir());
    if let Ok(b) = serde_json::to_vec(v) {
        let _ = flightroom_core::library::atomic_write(&crate::config::data_dir().join(file), &b);
    }
}

/// 3.x brushRadius: a fraction of the photo's long edge.
pub(super) fn brush_radius(b: &Brush) -> f64 {
    (b.size * 0.0015).max(0.001)
}

impl Masking {
    pub fn new(ai: Arc<Ai>) -> Masking {
        let (tx, rx) = channel();
        Masking {
            on: false,
            sel: None,
            overlay: true,
            pins: true,
            ov_style: 1,
            ov_color: [0xff, 0x3b, 0x5c],
            ov_opacity: 50.0,
            ov_line: 2.0,
            ai,
            tx,
            rx,
            status: None,
            download: None,
            want: None,
            busy: None,
            pick: None,
            results: HashMap::new(),
            drag: None,
            seq: 0,
            toast: None,
            brush: stored("brush.json", "flightroom-brush"),
            opts: stored("mask-options.json", "flightroom-mask-options"),
            curve_tab: "curve".into(),
            tint_open: false,
            sampling: false,
            paint: None,
            draw: None,
            renaming: None,
            part_menu_for: None,
            thumbs: HashMap::new(),
            thumb_ai: HashMap::new(),
        }
    }

    pub(super) fn new_id(&mut self) -> String {
        self.seq += 1;
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        format!("{}{}", base36(ms), base36(self.seq as u64))
    }

    /// Reads where AI runs and what's downloaded (may go online for the list), on its own thread.
    pub fn refresh_status(&self) {
        let (ai, tx) = (self.ai.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(AiMsg::Status(ai.status()));
        });
    }

    /// The AI subject found for a photo, if it was worked out already.
    pub fn subject_for(&self, id: &str) -> Option<(u32, u32, Arc<Vec<u8>>)> {
        let r = self.results.get(&(id.to_string(), "subject".to_string()))?;
        r.iter().find(|x| x.0 == "subject").map(|x| (x.1, x.2, x.3.clone()))
    }

    pub fn status(&self) -> Option<&Status> {
        self.status.as_ref()
    }

    /// Forgets a photo's AI results (another photo is shown).
    pub fn photo_changed(&mut self) {
        self.sel = None;
        self.pick = None;
        self.want = None;
        self.busy = None;
        self.results.retain(|_, _| false);
    }
}

pub(super) fn base36(mut n: u64) -> String {
    let d = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    loop {
        out.push(d[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8(out).unwrap()
}

fn kind_of(t: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static str)> {
    AI_TYPES.iter().find(|a| a.0 == t)
}

/// "person-2:face" -> "Person 2 · Face skin" (masks.js aiName).
pub fn ai_name(kind: &str) -> String {
    kind.split(':')
        .map(|k| match k {
            "subject" => "Subject".to_string(),
            "background" => "Background".into(),
            "sky" => "Sky".into(),
            "water" => "Water".into(),
            "vegetation" => "Vegetation".into(),
            "mountains" => "Mountains".into(),
            "architecture" => "Architecture".into(),
            "natural-ground" => "Natural ground".into(),
            "artificial-ground" => "Artificial ground".into(),
            "face" => "Face skin".into(),
            "skin" => "Body skin".into(),
            "allSkin" => "Skin".into(),
            "hair" => "Hair".into(),
            "clothes" => "Clothes".into(),
            k => k
                .strip_prefix("person-")
                .map_or(k.to_string(), |n| format!("Person {n}")),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn part_label(p: &Value) -> String {
    match p["type"].as_str().unwrap_or("") {
        "ai" => {
            let k = p["kind"].as_str().unwrap_or("");
            let first = k.split('+').next().unwrap_or("");
            format!(
                "{}{}",
                ai_name(first),
                if k.contains('+') { " +" } else { "" }
            )
        }
        t => PART_TYPES
            .iter()
            .find(|x| x.0 == t)
            .map_or("Brush".to_string(), |x| x.1.to_string()),
    }
}

/// An AI selection as a mask part: the image deflated, as base64 (masks.js newAiPart).
pub(super) fn ai_part(id: String, kind: &str, w: u32, h: u32, data: &[u8], mode: &str) -> Value {
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
    let _ = z.write_all(data);
    let packed = z.finish().unwrap_or_default();
    use base64::Engine as _;
    json!({ "id": id, "type": "ai", "mode": mode, "kind": kind, "w": w, "h": h, "data": base64::engine::general_purpose::STANDARD.encode(packed) })
}

pub(super) fn new_part(id: String, t: &str, mode: &str) -> Value {
    match t {
        "linear" => {
            json!({ "id": id, "type": "linear", "mode": mode, "x0": 0.5, "y0": 0.3, "x1": 0.5, "y1": 0.7, "placed": false })
        }
        "radial" => {
            json!({ "id": id, "type": "radial", "mode": mode, "cx": 0.5, "cy": 0.5, "rx": 0.2, "ry": 0.2, "angle": 0, "feather": 50, "invert": false, "placed": false })
        }
        "brush" => json!({ "id": id, "type": "brush", "mode": mode, "strokes": [] }),
        _ => {
            json!({ "id": id, "type": "luminance", "mode": "intersect", "lo": 0, "hi": 50, "smooth": 20 })
        }
    }
}

/// The rainbow outline every AI control has (3.x .ai-glow). It only moves while
/// the AI works or the pointer is on it, so an idle window never redraws for it.
/// 3.x's .ai-glow edge: a conic gradient (blue, violet, red, orange, yellow)
/// that turns once every 6 s (1.4 s while busy), round the control's rounded edge.
pub fn ai_ring(ui: &Ui, r: Rect, busy: bool) {
    const STOPS: [[u8; 3]; 6] = [[0x08, 0x94, 0xff], [0xc9, 0x59, 0xdd], [0xff, 0x2e, 0x54], [0xff, 0x90, 0x04], [0xff, 0xd8, 0x4d], [0x08, 0x94, 0xff]];
    let period = if busy { 1.4 } else { 6.0 };
    let turn = (ui.input(|i| i.time) / period).fract() as f32 * std::f32::consts::TAU;
    let conic = |p: Pos2| {
        // CSS conic: 0 at the top, clockwise.
        let d = p - r.center();
        let a = (d.x.atan2(-d.y) - turn).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU * 5.0;
        let i = (a.floor() as usize).min(4);
        let t = a - i as f32;
        let (x, y) = (STOPS[i], STOPS[i + 1]);
        let m = |k: usize| (x[k] as f32 + (y[k] as f32 - x[k] as f32) * t) as u8;
        egui::Color32::from_rgb(m(0), m(1), m(2))
    };
    let rad = 6.0f32.min(r.height() / 2.0);
    let mut pts = Vec::new();
    for (c, a0) in [
        (egui::pos2(r.right() - rad, r.top() + rad), -90.0f32),
        (egui::pos2(r.right() - rad, r.bottom() - rad), 0.0),
        (egui::pos2(r.left() + rad, r.bottom() - rad), 90.0),
        (egui::pos2(r.left() + rad, r.top() + rad), 180.0),
    ] {
        for k in 0..=8 {
            let a = (a0 + 90.0 * k as f32 / 8.0).to_radians();
            pts.push(c + egui::vec2(a.cos(), a.sin()) * rad);
        }
    }
    // Long edges in more steps, so the colours run smoothly along them.
    let mut path = Vec::new();
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let n = ((b - a).length() / 4.0).ceil().max(1.0) as usize;
        for k in 0..n {
            path.push(a + (b - a) * (k as f32 / n as f32));
        }
    }
    let p = ui.painter();
    for i in 0..path.len() {
        let (a, b) = (path[i], path[(i + 1) % path.len()]);
        p.line_segment([a, b], Stroke::new(1.5, conic(a + (b - a) * 0.5)));
    }
    // Smooth enough at 10 frames a second for a 6 s turn; faster while busy.
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(if busy { 33 } else { 100 }));
}

/// The soft glow under an AI control (3.x .ai-glow box-shadow: blue on the left, pink on the right).
/// Reserve its place with `ui.painter().add(egui::Shape::Noop)` before drawing the control.
pub fn ai_glow(ui: &Ui, slot: egui::layers::ShapeIdx, r: Rect, busy: bool) {
    let a = if busy { 1.3 } else { 1.0 };
    let sh = |dx: i8, c: [u8; 3], al: f32| {
        egui::epaint::Shadow { offset: [dx, 0], blur: if busy { 16 } else { 12 }, spread: 0, color: egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], (al * a * 255.0) as u8) }
            .as_shape(r.shrink(4.0), egui::CornerRadius::same(6))
    };
    // A box-shadow shows only outside the box: the panel's colour goes back under the control.
    let shapes = vec![
        egui::Shape::from(sh(-3, [8, 148, 255], 0.45)),
        egui::Shape::from(sh(3, [255, 70, 110], 0.38)),
        egui::Shape::rect_filled(r, egui::CornerRadius::same(6), crate::theme::BG2),
    ];
    ui.painter().set(slot, egui::Shape::Vec(shapes));
}

impl Develop {
    pub(super) fn masks(&self) -> &[Value] {
        self.open.as_ref().map_or(&[], |o| o.s.masks.as_slice())
    }

    pub(super) fn sel_mask(&self) -> Option<&Value> {
        let (id, _) = self.mk.sel.as_ref()?;
        self.masks().iter().find(|m| m["id"].as_str() == Some(id))
    }

    /// Changes the masks (one undo step), marking them as Flightroom's.
    pub(super) fn edit_masks(&mut self, f: impl FnOnce(&mut Vec<Value>), done: bool) {
        self.change(
            |s| {
                f(&mut s.masks);
                s.masks_owned = true;
            },
            done,
        );
    }

    pub(super) fn edit_mask(&mut self, id: &str, f: impl FnOnce(&mut Value), done: bool) {
        let id = id.to_string();
        self.edit_masks(
            move |ms| {
                if let Some(m) = ms.iter_mut().find(|m| m["id"].as_str() == Some(&id)) {
                    f(m);
                }
            },
            done,
        );
    }

    fn create_with(&mut self, part: Value, name: Option<String>) {
        if self.masks().len() >= MAX_MASKS {
            return;
        }
        let n = 1 + self
            .masks()
            .iter()
            .filter_map(|m| {
                m["name"]
                    .as_str()?
                    .strip_prefix("Mask ")?
                    .parse::<u32>()
                    .ok()
            })
            .max()
            .unwrap_or(0);
        let id = self.mk.new_id();
        let pid = part["id"].as_str().unwrap_or("").to_string();
        // Without "Reset Sliders Automatically", a new mask starts with the last one's sliders.
        let last = self.sel_mask().or_else(|| self.masks().last());
        let adj = match last {
            Some(l) if !self.mk.opts.reset_auto => l["adj"].clone(),
            _ => json!({}),
        };
        let adj = if adj.is_object() { adj } else { json!({}) };
        let m = json!({ "id": id, "name": name.unwrap_or(format!("Mask {n}")), "amount": 100, "invert": false, "hidden": false, "adj": adj, "parts": [part] });
        self.edit_masks(move |ms| ms.push(m), true);
        self.mk.sel = Some((id, pid));
    }

    pub(super) fn add_part(&mut self, mask: &str, part: Value) {
        let pid = part["id"].as_str().unwrap_or("").to_string();
        self.edit_mask(
            mask,
            move |m| {
                if let Some(a) = m["parts"].as_array_mut() {
                    a.push(part);
                }
            },
            true,
        );
        self.mk.sel = Some((mask.to_string(), pid));
    }

    pub(super) fn tool(&mut self, t: &str, target: Option<(String, String)>) {
        let id = self.mk.new_id();
        match target {
            Some((mask, mode)) => {
                let p = new_part(id, t, &mode);
                self.add_part(&mask, p);
            }
            None => {
                let p = new_part(id, t, "add");
                self.create_with(p, None);
            }
        }
    }

    /// An AI tool: downloads its models first if needed (asking), then finds it in the photo.
    pub(super) fn run_ai(&mut self, kind: &str, target: Option<(String, String)>) {
        let Some(&(_, _, feature, task)) = kind_of(kind) else {
            return;
        };
        self.mk.want = Some((kind.to_string(), target));
        if !self.mk.ai.ready(feature) {
            let size = self
                .mk
                .status
                .as_ref()
                .and_then(|s| s.sizes.get(feature).copied())
                .unwrap_or(0);
            self.mk.download = Some(Download {
                feature: feature.to_string(),
                size,
                run: None,
                err: None,
            });
            self.mk.refresh_status();
            return;
        }
        let Some(o) = &self.open else { return };
        let key = (o.id.clone(), task.to_string());
        if self.mk.results.contains_key(&key) {
            self.ai_done(task);
            return;
        }
        self.mk.busy = Some((
            kind_of(kind).map_or("", |k| k.1).to_string(),
            Instant::now(),
        ));
        let (id, s) = (o.id.clone(), Box::new(o.s.clone()));
        if let Some(e) = &self.engine {
            e.send(Job::Ai {
                id,
                s,
                task: task.to_string(),
            });
        }
    }

    /// Takes in AI masks the engine worked out.
    pub(super) fn ai_masks(
        &mut self,
        sh: &mut crate::app::Shared,
        id: String,
        task: String,
        w: u32,
        h: u32,
        masks: Vec<(String, Vec<u8>)>,
        secs: f64,
    ) {
        let list = masks
            .into_iter()
            .map(|(n, d)| (n, w, h, Arc::new(d)))
            .collect();
        self.mk.results.insert((id.clone(), task.clone()), list);
        if task != "subject" || !self.gr.running() {
            sh.ai_done("AI mask is ready", super::photo_name(&id));
        }
        if self.open.as_ref().is_none_or(|o| o.id != id) {
            return;
        }
        if secs > 6.0 {
            let dev = self
                .mk
                .status
                .as_ref()
                .and_then(|s| s.device.clone())
                .unwrap_or_else(|| "processor".into());
            sh.say(format!(
                "AI {} took {:.0} s on the {dev}",
                self.mk
                    .busy
                    .as_ref()
                    .map_or("", |b| b.0.as_str())
                    .to_lowercase(),
                secs
            ));
        }
        self.mk.busy = None;
        self.ai_done(&task);
        if let Some(t) = self.mk.toast.take() {
            sh.say(t);
        }
    }

    /// Makes the wanted AI mask from the results there are.
    fn ai_done(&mut self, task: &str) {
        let Some((kind, target)) = self.mk.want.clone() else {
            return;
        };
        let Some(&(_, _, _, t)) = kind_of(&kind) else {
            return;
        };
        if t != task {
            return;
        }
        self.mk.want = None;
        let Some(o) = &self.open else { return };
        let Some(r) = self
            .mk
            .results
            .get(&(o.id.clone(), task.to_string()))
            .cloned()
        else {
            return;
        };
        let named = |n: &str| r.iter().find(|x| x.0 == n).cloned();
        match kind.as_str() {
            "subject" | "background" => {
                if let Some((_, w, h, d)) = named("subject") {
                    let d = if kind == "background" {
                        Arc::new(d.iter().map(|v| 255 - v).collect())
                    } else {
                        d
                    };
                    self.make(vec![(kind.clone(), w, h, d)], target, false);
                }
            }
            "sky" => match named("sky") {
                Some(x) => self.make(vec![("sky".into(), x.1, x.2, x.3)], target, false),
                None => self.mk.toast = Some("No sky found in this photo".into()),
            },
            "skin" => {
                let parts: Vec<_> = r
                    .iter()
                    .filter(|x| x.0.ends_with(":face") || x.0.ends_with(":skin"))
                    .collect();
                if let Some(first) = parts.first() {
                    let mut d = first.3.to_vec();
                    for p in &parts[1..] {
                        for (a, b) in d.iter_mut().zip(p.3.iter()) {
                            *a = (*a).max(*b);
                        }
                    }
                    self.make(
                        vec![("allSkin".into(), first.1, first.2, Arc::new(d))],
                        target,
                        false,
                    );
                } else {
                    self.mk.toast = Some("No skin found in this photo".into());
                }
            }
            _ if r.is_empty() => {
                self.mk.toast = Some(
                    if kind == "people" {
                        "No people found in this photo"
                    } else {
                        "Nothing found to select"
                    }
                    .into(),
                )
            }
            _ => {
                self.mk.pick = Some(Pick {
                    kind,
                    results: r,
                    on: HashSet::new(),
                    separate: false,
                    target,
                })
            }
        }
    }

    /// New masks (or parts) from AI selections; several become one unless `separate`.
    fn make(
        &mut self,
        items: Vec<(String, u32, u32, Arc<Vec<u8>>)>,
        target: Option<(String, String)>,
        separate: bool,
    ) {
        if items.is_empty() {
            return;
        }
        if separate && target.is_none() {
            for (k, w, h, d) in items {
                let id = self.mk.new_id();
                let p = ai_part(id, &k, w, h, &d, "add");
                self.create_with(p, Some(ai_name(&k)));
            }
            return;
        }
        let (k0, w, h, d0) = items[0].clone();
        let mut d = d0.to_vec();
        for (_, _, _, x) in &items[1..] {
            for (a, b) in d.iter_mut().zip(x.iter()) {
                *a = (*a).max(*b);
            }
        }
        let kind = items
            .iter()
            .map(|x| x.0.as_str())
            .collect::<Vec<_>>()
            .join("+");
        let id = self.mk.new_id();
        let mode = target.as_ref().map_or("add".to_string(), |t| t.1.clone());
        let p = ai_part(id, &kind, w, h, &d, &mode);
        match target {
            Some((mask, _)) => self.add_part(&mask, p),
            None => self.create_with(p, (items.len() == 1).then(|| ai_name(&k0))),
        }
    }

    pub(super) fn ai_failed(&mut self, sh: &mut crate::app::Shared, err: String) {
        self.mk.busy = None;
        self.mk.want = None;
        sh.say(format!("AI masking didn't work: {err}"));
    }

    /// AI downloads and status, from their threads.
    pub(super) fn take_ai(&mut self, sh: &mut crate::app::Shared) {
        while let Ok(m) = self.mk.rx.try_recv() {
            match m {
                AiMsg::Status(st) => {
                    if let Some(d) = &mut self.mk.download {
                        if d.size == 0 {
                            d.size = st.sizes.get(&d.feature).copied().unwrap_or(0);
                        }
                        if d.run.is_none() && d.err.is_none() {
                            d.err = st.error.clone().filter(|_| d.size == 0);
                        }
                    }
                    self.mk.status = Some(st);
                }
                AiMsg::Progress { done, total } => {
                    if let Some(d) = &mut self.mk.download {
                        d.run = Some((done, total));
                    }
                }
                AiMsg::Installed { feature, err } => match err {
                    None => {
                        sh.say(format!("{} is downloaded", feature_label(&feature)));
                        sh.ai_done(format!("{} is downloaded", feature_label(&feature)), "");
                        self.mk.download = None;
                        self.mk.refresh_status();
                        if feature == "denoise" {
                            self.denoise_wanted = true;
                        } else if feature == "grade" {
                            self.gr.resume = true;
                        } else if let Some((kind, target)) = self.mk.want.clone() {
                            self.run_ai(&kind, target);
                        }
                    }
                    Some(e) => {
                        if let Some(d) = &mut self.mk.download {
                            d.run = None;
                            d.err = Some(e);
                        }
                    }
                },
            }
        }
    }

    /// The download question (a dialog over Develop).
    pub(super) fn download_dialog(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.mk.download else { return };
        let (feature, size, run, err) = (d.feature.clone(), d.size, d.run, d.err.clone());
        let label = feature_label(&feature);
        let mut close = false;
        let mut start = false;
        egui::Modal::new(egui::Id::unique("ai-download")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(egui::RichText::new(format!("Download {label}")).font(crate::theme::semibold(17.0)).color(TEXT));
            ui.add_space(8.0);
            let mb = |n: u64| format!("{} MB", (n as f64 / 1e6).round().max(1.0));
            ui.label(widgets::dim(format!("{label} uses AI that runs on this computer, on the graphics card when it can. Flightroom downloads it once{}; after that it works offline.", if size > 0 { format!(" ({})", mb(size)) } else { String::new() })));
            ui.add_space(4.0);
            ui.label(widgets::faint("Your photos never leave this computer. Flightroom 3.x and 4.0 share the download."));
            ui.add_space(12.0);
            if let Some((done, total)) = run {
                let r = ui.allocate_space(egui::vec2(ui.available_width(), 8.0)).1;
                ui.painter().rect_filled(r, CornerRadius::same(4), WELL);
                let f = done as f32 / total.max(1) as f32;
                ui.painter().rect_filled(Rect::from_min_size(r.min, egui::vec2(r.width() * f, r.height())), CornerRadius::same(4), ACCENT);
                ai_ring(ui, r.expand(3.0), true);
                ui.add_space(6.0);
                ui.label(widgets::faint(format!("{} of {}", mb(done), mb(total))));
            } else {
                if let Some(e) = &err {
                    ui.label(egui::RichText::new(e).size(13.0).color(BAD));
                    ui.add_space(8.0);
                }
                ui.horizontal(|ui| {
                    if widgets::button(ui, "Not now").clicked() {
                        close = true;
                    }
                    let txt = if err.is_some() { "Try again".to_string() } else if size > 0 { format!("Download ({})", mb(size)) } else { "Download".into() };
                    if widgets::primary(ui, &txt).clicked() {
                        start = true;
                    }
                });
            }
        });
        if close {
            self.mk.download = None;
            self.mk.want = None;
        }
        if start {
            if let Some(d) = &mut self.mk.download {
                d.run = Some((0, d.size));
                d.err = None;
            }
            let (ai, tx) = (self.mk.ai.clone(), self.mk.tx.clone());
            std::thread::spawn(move || {
                let t2 = tx.clone();
                let r = ai.install(&feature, |done, total| {
                    let _ = t2.send(AiMsg::Progress { done, total });
                });
                let _ = tx.send(AiMsg::Installed {
                    feature,
                    err: r.err(),
                });
            });
        }
    }

    /// What the renderer should show over the photo for the selected mask.
    pub(super) fn mask_view(&self) -> Option<MaskView> {
        let m = self.sel_mask()?;
        // Visualize Range: what Point Color picks, shown even with the overlay off.
        let point = self.mk.opts.visualize && m["point"].is_object();
        if !self.mk.on || !(self.mk.overlay || point) {
            return None;
        }
        let ai = m["parts"]
            .as_array()
            .is_some_and(|ps| ps.iter().any(|p| p["type"] == "ai"));
        Some(MaskView {
            id: m["id"].as_str()?.to_string(),
            color: self.mk.ov_color.map(|c| c as f64 / 255.0),
            opacity: self.mk.ov_opacity / 100.0,
            style: self.mk.ov_style as f64,
            line: self.mk.ov_line,
            ai,
            point,
            no_overlay: !self.mk.overlay,
        })
    }

    /// Develop's left panel (3.x .dev-left MaskPanel): the mask preview, Presets,
    /// the masks and their Create button, then the overlay settings.
    pub(super) fn left_panel(&mut self, ui: &mut Ui, sh: &mut crate::app::Shared) {
        let enabled = self.open.as_ref().is_some_and(|o| o.problem.is_none());
        let n = self.masks().len();
        egui::ScrollArea::vertical().id_salt("dev-left").auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 20 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.0;
                self.mask_preview(ui);
                let mut open = sh.cfg.presets_open;
                self.presets_block(ui, &mut open, enabled);
                if open != sh.cfg.presets_open {
                    sh.cfg.presets_open = open;
                    sh.cfg.save();
                }
                // Masks: head, Create new mask, the list.
                let (h, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
                ui.painter().text(h.left_center(), egui::Align2::LEFT_CENTER, "Masks", egui::FontId::proportional(13.0), TEXT);
                ui.painter().text(h.right_center(), egui::Align2::RIGHT_CENTER, format!("{n} of {MAX_MASKS}"), egui::FontId::proportional(12.0), MUTED);
                let r = ui.add_enabled_ui(enabled && n < MAX_MASKS, |ui| widgets::btn_full(ui, Some("plus"), "Create new mask", widgets::Kind::Normal, true)).inner;
                if r.clicked() && self.mk.status.is_none() {
                    self.mk.refresh_status();
                }
                egui::Popup::menu(&r).frame(widgets::menu_frame()).gap(4.0).width(r.rect.width()).show(|ui| {
                    widgets::menu_style(ui);
                    ui.set_min_width(r.rect.width() - 8.0);
                    self.part_menu(ui, None);
                });
                if let Some((what, at)) = &self.mk.busy {
                    let r = ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(widgets::dim(format!("Finding {}… {:.0} s", what.to_lowercase(), at.elapsed().as_secs_f32())));
                    });
                    ai_ring(ui, r.response.rect.expand(4.0), true);
                }
                self.picker(ui);
                let masks: Vec<Value> = self.masks().to_vec();
                if masks.is_empty() && self.open.is_some() {
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let t = |s: &str| egui::RichText::new(s).size(12.0).color(MUTED);
                            ui.label(t("Change one part of the photo: AI subject or sky, brush "));
                            widgets::kbd(ui, "K");
                            ui.label(t(", linear "));
                            widgets::kbd(ui, "M");
                            ui.label(t(", radial "));
                            widgets::kbd(ui, "Shift+M");
                            ui.label(t("."));
                        });
                    });
                } else {
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for m in &masks {
                            self.mask_row(ui, m, enabled);
                        }
                    });
                }
                self.overlay_settings(ui, sh);
            });
        });
    }

    /// The photo as it's drawn, small (3.x MaskPreview), with the selected mask's name.
    fn mask_preview(&self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 168.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect(rect, CornerRadius::same(R2), Color32::from_rgb(12, 12, 12), Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
        match &self.preview {
            Some((tex, [w, h])) if self.open.is_some() => {
                let inner = rect.shrink(1.0);
                let k = (inner.width() / *w as f32).min(inner.height() / *h as f32);
                let r = Rect::from_center_size(inner.center(), egui::vec2(*w as f32 * k, *h as f32 * k));
                p.image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
                let name = self.sel_mask().and_then(|m| m["name"].as_str().map(String::from)).unwrap_or_else(|| "No mask selected".into());
                let g = p.layout_no_wrap(name, egui::FontId::proportional(11.0), MUTED);
                let tag = Rect::from_min_size(egui::pos2(rect.left() + 6.0, rect.bottom() - 6.0 - g.size().y - 2.0), g.size() + egui::vec2(12.0, 2.0));
                p.rect_filled(tag, CornerRadius::same(4), Color32::from_rgba_unmultiplied(28, 28, 28, 204));
                p.galley(tag.min + egui::vec2(6.0, 1.0), g, MUTED);
            }
            _ => {
                p.text(rect.center(), egui::Align2::CENTER_CENTER, "Mask preview", egui::FontId::proportional(12.0), MUTED);
            }
        }
    }

    /// Overlay (3.x OverlaySettings): on the photo, pins, style, colour, opacity, outline.
    fn overlay_settings(&mut self, ui: &mut Ui, sh: &mut crate::app::Shared) {
        let top = ui.cursor().top();
        ui.painter().hline(ui.max_rect().x_range(), top, Stroke::new(1.0, LINE));
        ui.add_space(0.0);
        let mut open = sh.cfg.overlay_open;
        if section_toggle(ui, "Overlay", &mut open) {
            sh.cfg.overlay_open = open;
            sh.cfg.save();
        }
        if !open {
            return;
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                widgets::check(ui, &mut self.mk.overlay, "Show on photo");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| widgets::kbd(ui, "O"));
            });
            ui.horizontal(|ui| {
                widgets::check(ui, &mut self.mk.pins, "Outlines and pins");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| widgets::kbd(ui, "H"));
            });
            let mut style = self.mk.ov_style;
            super::rpanel::dev_line(ui, "Style", |ui| {
                super::rpanel::dd("mask-ov-style", OVERLAY_STYLES[style.min(4)]).width(140.0).show_ui(ui, |ui| {
                    for (i, l) in OVERLAY_STYLES.iter().enumerate() {
                        if widgets::Item::new(l).checked(style == i).show(ui) {
                            style = i;
                        }
                    }
                });
            });
            if style != self.mk.ov_style {
                self.mk.ov_style = style;
                self.dirty = true;
            }
            let colored = style < 3;
            let outline = style == 1 || style == 2;
            if colored {
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::hover());
                for (i, c) in OVERLAY_COLORS.iter().enumerate() {
                    let ctr = egui::pos2(r.left() + 11.0 + i as f32 * 26.0, r.center().y);
                    let resp = ui.interact(Rect::from_center_size(ctr, egui::vec2(20.0, 20.0)), ui.scope_id().with(("swatch", i)), Sense::click());
                    let on = self.mk.ov_color == *c;
                    ui.painter().circle_filled(ctr, 10.0, Color32::from_rgb(c[0], c[1], c[2]));
                    if on {
                        ui.painter().circle_stroke(ctr, 9.0, Stroke::new(2.0, BG2));
                        ui.painter().circle_stroke(ctr, 11.0, Stroke::new(2.0, TEXT));
                    } else {
                        ui.painter().circle_stroke(ctr, 10.5, Stroke::new(1.0, LINE2));
                    }
                    let hex = format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
                    if resp.on_hover_text(hex).clicked() {
                        self.mk.ov_color = *c;
                        self.dirty = true;
                    }
                }
                if let Some(c) = panels::slider(ui, "mask-ov-opacity", "Opacity", self.mk.ov_opacity, 0.0, 100.0, 50.0, 1.0, 0, false, true) {
                    self.mk.ov_opacity = c.value;
                    self.dirty = true;
                }
            }
            if outline {
                if let Some(c) = panels::slider(ui, "mask-ov-line", "Outline", self.mk.ov_line, 1.0, 6.0, 2.0, 0.5, 1, false, true) {
                    self.mk.ov_line = c.value;
                    self.dirty = true;
                }
            }
        });
    }

    /// The AI tools and the shape tools, for a new mask or a mask's Add / Subtract.
    /// 3.x PartMenu: the AI selections in their glowing group, then the drawn tools.
    fn part_menu(&mut self, ui: &mut Ui, target: Option<(String, String)>) {
        widgets::menu_head(ui, "AI");
        let top = ui.cursor().min;
        for (k, label, _, _) in AI_TYPES {
            if k == "background" && target.is_some() {
                continue;
            }
            let text = if k == "people" || k == "landscape" { format!("{label}…") } else { label.to_string() };
            if widgets::Item::new(&text).icon(k).show(ui) {
                self.run_ai(k, target.clone());
            }
        }
        let r = Rect::from_min_max(top, egui::pos2(top.x + ui.min_rect().width(), ui.cursor().min.y));
        ai_ring(ui, r, false);
        widgets::menu_head(ui, "Tools");
        for (t, label) in PART_TYPES {
            if t == "luminance" && target.as_ref().is_some_and(|x| x.1 == "subtract") {
                continue;
            }
            let text = if t == "luminance" && target.is_some() { "Intersect with luminance range" } else { label };
            let key = match t {
                "brush" => "K",
                "linear" => "M",
                "radial" => "Shift+M",
                _ => "",
            };
            let mut item = widgets::Item::new(text).icon(t);
            if target.is_none() && !key.is_empty() {
                item = item.hint(key);
            }
            if item.show(ui) {
                self.tool(t, target.clone());
            }
        }
    }

    fn picker(&mut self, ui: &mut Ui) {
        let Some(p) = &mut self.mk.pick else { return };
        let mut create = None;
        let mut close = false;
        ui.add_space(8.0);
        let r = egui::Frame::new()
            .fill(RAISED)
            .corner_radius(CornerRadius::same(R2))
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let people: Vec<String> = if p.kind == "people" {
                    p.results
                        .iter()
                        .filter(|r| !r.0.contains(':'))
                        .map(|r| r.0.clone())
                        .collect()
                } else {
                    vec![]
                };
                ui.horizontal(|ui| {
                    let title = if p.kind == "people" {
                        format!(
                            "{} {} found",
                            people.len(),
                            if people.len() == 1 {
                                "person"
                            } else {
                                "people"
                            }
                        )
                    } else {
                        "Found in this photo".into()
                    };
                    ui.label(egui::RichText::new(title).size(13.0).color(TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::icon_button(ui, "x", "Cancel").clicked() {
                            close = true;
                        }
                    });
                });
                let names: Vec<String> = p.results.iter().map(|r| r.0.clone()).collect();
                let mut row = |ui: &mut Ui, name: &str, label: &str| {
                    if !names.iter().any(|n| n == name) {
                        return;
                    }
                    let mut on = p.on.contains(name);
                    if crate::widgets::check(ui, &mut on, label).changed() {
                        if on {
                            p.on.insert(name.to_string());
                        } else {
                            p.on.remove(name);
                        }
                    }
                };
                if p.kind == "people" {
                    for who in &people {
                        ui.add_space(4.0);
                        ui.label(widgets::faint(ai_name(who)));
                        for (part, label) in PERSON_PARTS {
                            let n = if part.is_empty() {
                                who.clone()
                            } else {
                                format!("{who}:{part}")
                            };
                            row(ui, &n, label);
                        }
                    }
                } else {
                    for n in &names {
                        row(ui, n, &ai_name(n));
                    }
                }
                let chosen: Vec<_> = p
                    .results
                    .iter()
                    .filter(|r| p.on.contains(&r.0))
                    .cloned()
                    .collect();
                if p.target.is_none() && chosen.len() > 1 {
                    crate::widgets::check(ui, &mut p.separate, "Make a separate mask for each");
                }
                ui.add_space(4.0);
                let label = match &p.target {
                    Some((_, m)) if m == "subtract" => "Subtract".to_string(),
                    Some(_) => "Add".into(),
                    None if p.separate => format!("Create {} masks", chosen.len()),
                    None => "Create mask".into(),
                };
                if ui
                    .add_enabled(!chosen.is_empty(), egui::Button::new(label))
                    .clicked()
                {
                    create = Some((chosen, p.target.clone(), p.separate));
                }
            });
        ai_ring(ui, r.response.rect, false);
        if close {
            self.mk.pick = None;
        }
        if let Some((items, target, sep)) = create {
            self.mk.pick = None;
            self.make(items, target, sep);
        }
    }

    /// 3.x MaskRow: the mask's shape small, its name (double-click renames), its
    /// buttons; selected, its parts and Add / Subtract.
    fn mask_row(&mut self, ui: &mut Ui, m: &Value, enabled: bool) {
        let id = m["id"].as_str().unwrap_or("").to_string();
        let active = self.mk.sel.as_ref().is_some_and(|s| s.0 == id);
        let hidden = truthy(&m["hidden"]);
        let inverted = truthy(&m["invert"]);
        let full = self.masks().len() >= MAX_MASKS;
        let name = m["name"].as_str().unwrap_or("Mask").to_string();
        let parts: Vec<Value> = m["parts"].as_array().cloned().unwrap_or_default();
        let mut act: Option<RowAct> = None;
        egui::Frame::new()
            .fill(if active { widgets::PANEL2 } else { Color32::TRANSPARENT })
            .stroke(Stroke::new(1.0, if active { LINE2 } else { Color32::TRANSPARENT }))
            .corner_radius(CornerRadius::same(R))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                // .mask-row: its click sits under its buttons (registered first).
                let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("mask-row", &id)).sense(Sense::click()), |ui| {
                    egui::Frame::new().corner_radius(CornerRadius::same(R)).inner_margin(egui::Margin::symmetric(6, 4)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (tr, _) = ui.allocate_exact_size(egui::vec2(44.0, 30.0), Sense::hover());
                            self.mask_thumb(ui, tr, m, hidden);
                            let renaming = self.mk.renaming.as_ref().is_some_and(|r| r.0 == id);
                            if renaming {
                                let mut text = self.mk.renaming.as_ref().map(|r| r.1.clone()).unwrap_or_default();
                                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(ui.available_width() - 90.0).font(egui::FontId::proportional(13.0)));
                                if !r.has_focus() && !r.lost_focus() {
                                    r.request_focus();
                                }
                                if let Some(x) = self.mk.renaming.as_mut() {
                                    x.1 = text.clone();
                                }
                                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                    self.mk.renaming = None;
                                } else if r.lost_focus() {
                                    let t = text.trim().to_string();
                                    act = Some(RowAct::Rename(if t.is_empty() { name.clone() } else { t }));
                                    self.mk.renaming = None;
                                }
                            } else {
                                let (nr, nresp) = ui.allocate_exact_size(egui::vec2((ui.available_width() - 88.0).max(20.0), 20.0), Sense::click());
                                let nresp = nresp.on_hover_text(format!("{name} (double-click to rename)"));
                                ui.painter().with_clip_rect(nr).text(nr.left_center(), egui::Align2::LEFT_CENTER, &name, egui::FontId::proportional(13.0), if hidden { FAINT } else { TEXT });
                                if nresp.double_clicked() {
                                    self.mk.renaming = Some((id.clone(), name.clone()));
                                } else if nresp.clicked() {
                                    act = Some(RowAct::Toggle);
                                }
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 1.0;
                                let shown = active || ui.rect_contains_pointer(ui.max_rect().expand2(egui::vec2(200.0, 4.0)));
                                ui.add_enabled_ui(enabled, |ui| {
                                    let tiny = |ui: &mut Ui, icon: &str, tip: &str, on: bool| -> bool {
                                        if !(shown || on) {
                                            ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
                                            return false;
                                        }
                                        widgets::icon_btn(ui, icon, tip, on, 20.0, 13.0).clicked()
                                    };
                                    if tiny(ui, "trash", "Delete mask", false) {
                                        act = Some(RowAct::Delete);
                                    }
                                    if !full && tiny(ui, "copy", "Duplicate", false) {
                                        act = Some(RowAct::Duplicate(false));
                                    }
                                    if tiny(ui, "invert", "Invert", inverted) {
                                        act = Some(RowAct::Invert);
                                    }
                                    if tiny(ui, if hidden { "eyeOff" } else { "eye" }, if hidden { "Turn this mask back on" } else { "Turn this mask off" }, hidden) {
                                        act = Some(RowAct::Hide);
                                    }
                                });
                            });
                        });
                    });
                });
                let resp = row.response;
                if resp.hovered() && !active {
                    ui.painter().rect_filled(resp.rect, CornerRadius::same(R), Color32::from_white_alpha(6));
                }
                if resp.clicked() {
                    act = Some(RowAct::Toggle);
                }
                if enabled {
                    widgets::context_menu(&resp, |ui| {
                        widgets::menu_head(ui, &name);
                        if widgets::Item::new("Rename…").icon("edit").show(ui) {
                            self.mk.renaming = Some((id.clone(), name.clone()));
                        }
                        if !full && widgets::Item::new("Duplicate").icon("copy").show(ui) {
                            act = Some(RowAct::Duplicate(false));
                        }
                        if !full && widgets::Item::new("Duplicate and invert").icon("invert").show(ui) {
                            act = Some(RowAct::Duplicate(true));
                        }
                        widgets::menu_sep(ui);
                        if widgets::Item::new("Invert").checked(inverted).show(ui) {
                            act = Some(RowAct::Invert);
                        }
                        if widgets::Item::new(if hidden { "Show mask" } else { "Hide mask" }).icon(if hidden { "eye" } else { "eyeOff" }).show(ui) {
                            act = Some(RowAct::Hide);
                        }
                        if widgets::Item::new("Reset mask sliders").icon("reset").show(ui) {
                            act = Some(RowAct::ResetSliders);
                        }
                        widgets::menu_sep(ui);
                        if widgets::Item::new("Add to mask").icon("plus").show(ui) {
                            act = Some(RowAct::Menu("add"));
                        }
                        if widgets::Item::new("Subtract from mask").icon("minus").show(ui) {
                            act = Some(RowAct::Menu("subtract"));
                        }
                        widgets::menu_sep(ui);
                        let mut del = widgets::Item::new("Delete mask").icon("trash").danger();
                        if active {
                            del = del.hint("Del");
                        }
                        if del.show(ui) {
                            act = Some(RowAct::Delete);
                        }
                    });
                }
                if active {
                    egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 6, top: 0, bottom: 6 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for p in &parts {
                            self.part_row(ui, &id, p, parts.len(), enabled, &mut act);
                        }
                        if enabled {
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                for (mode, icon, label) in [("add", "plus", "Add"), ("subtract", "minus", "Subtract")] {
                                    let r = widgets::btn(ui, Some(icon), label, widgets::Kind::Ghost, true);
                                    // Asked for from the row's right-click menu: opened here.
                                    if self.mk.part_menu_for.as_ref().is_some_and(|x| x.0 == id && x.1 == mode) {
                                        self.mk.part_menu_for = None;
                                        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r));
                                    }
                                    egui::Popup::menu(&r).frame(widgets::menu_frame()).gap(4.0).show(|ui| {
                                        widgets::menu_style(ui);
                                        ui.set_min_width(220.0);
                                        ui.set_max_width(240.0);
                                        self.part_menu(ui, Some((id.clone(), mode.to_string())));
                                    });
                                }
                            });
                        }
                    });
                }
            });
        let Some(act) = act else { return };
        let first = parts.first().and_then(|p| p["id"].as_str()).unwrap_or("").to_string();
        match act {
            RowAct::Toggle => self.mk.sel = if active { None } else { Some((id, first)) },
            RowAct::Rename(t) => self.edit_mask(&id, move |m| m["name"] = json!(t), true),
            RowAct::Hide => self.edit_mask(&id, |m| m["hidden"] = json!(!truthy(&m["hidden"])), true),
            RowAct::Invert => self.edit_mask(&id, |m| m["invert"] = json!(!truthy(&m["invert"])), true),
            RowAct::ResetSliders => self.edit_mask(&id, |m| {
                m["adj"] = json!({});
                m["tint"] = Value::Null;
                m["point"] = Value::Null;
                m["curve"] = Value::Null;
                m["off"] = json!({});
            }, true),
            RowAct::Delete => {
                let at = id.clone();
                self.edit_masks(move |ms| ms.retain(|x| x["id"].as_str() != Some(&at)), true);
                if active {
                    self.mk.sel = None;
                }
            }
            RowAct::Duplicate(invert) => {
                if full {
                    return;
                }
                let mut copy = m.clone();
                let nid = self.mk.new_id();
                copy["id"] = json!(nid);
                copy["name"] = json!(if invert { format!("{name} inverted") } else { format!("{name} copy") });
                if invert {
                    copy["invert"] = json!(!inverted);
                }
                if let Some(ps) = copy["parts"].as_array_mut() {
                    for p in ps.iter_mut() {
                        let pid = self.mk.new_id();
                        p["id"] = json!(pid);
                    }
                }
                let at = id.clone();
                let first = copy["parts"][0]["id"].as_str().unwrap_or("").to_string();
                self.edit_masks(move |ms| {
                    let i = ms.iter().position(|x| x["id"].as_str() == Some(&at)).map_or(ms.len(), |i| i + 1);
                    ms.insert(i, copy);
                }, true);
                self.mk.sel = Some((nid, first));
            }
            RowAct::Menu(mode) => {
                self.mk.sel = Some((id.clone(), first));
                self.mk.part_menu_for = Some((id, mode));
            }
            RowAct::SelPart(pid) => self.mk.sel = Some((id, pid)),
            RowAct::PartMode(pid, mode) => self.set_part(&id, &pid, "mode", json!(mode)),
            RowAct::PartOutside(pid, on) => self.set_part(&id, &pid, "invert", json!(on)),
            RowAct::PartDup(pid) => {
                if let Some(mut p) = parts.iter().find(|p| p["id"].as_str() == Some(&pid)).cloned() {
                    p["id"] = json!(self.mk.new_id());
                    self.add_part(&id, p);
                }
            }
            RowAct::PartRemove(pid) => {
                if parts.len() <= 1 {
                    let at = id.clone();
                    self.edit_masks(move |ms| ms.retain(|x| x["id"].as_str() != Some(&at)), true);
                    self.mk.sel = None;
                } else {
                    let p2 = pid.clone();
                    self.edit_mask(&id, move |m| {
                        if let Some(a) = m["parts"].as_array_mut() {
                            a.retain(|x| x["id"].as_str() != Some(&p2));
                        }
                    }, true);
                    if self.mk.sel.as_ref().is_some_and(|s| s.1 == pid) {
                        let next = parts.iter().find(|x| x["id"].as_str() != Some(&pid)).and_then(|x| x["id"].as_str()).unwrap_or("").to_string();
                        self.mk.sel = Some((id, next));
                    }
                }
            }
        }
    }

    fn set_part(&mut self, id: &str, pid: &str, k: &'static str, v: Value) {
        let pid = pid.to_string();
        self.edit_mask(id, move |m| {
            if let Some(x) = m["parts"].as_array_mut().and_then(|a| a.iter_mut().find(|x| x["id"].as_str() == Some(&pid))) {
                x[k] = v;
            }
        }, true);
    }

    /// One part of the selected mask (.mask-part): icon, name, mode, remove; right-click for more.
    fn part_row(&mut self, ui: &mut Ui, id: &str, p: &Value, n: usize, enabled: bool, act: &mut Option<RowAct>) {
        let pid = p["id"].as_str().unwrap_or("").to_string();
        let on = self.mk.sel.as_ref().is_some_and(|s| s.0 == id && s.1 == pid);
        let ty = p["type"].as_str().unwrap_or("");
        let mode = p["mode"].as_str().unwrap_or("add");
        let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("mask-part", &pid)).sense(Sense::click()), |ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::hover());
            r
        });
        let r = row.inner;
        let resp = row.response;
        let painter = ui.painter();
        if on {
            painter.rect_filled(r, CornerRadius::same(4), SEL);
        } else if resp.hovered() {
            painter.rect_filled(r, CornerRadius::same(4), widgets::PANEL2);
        }
        let ink = if on { TEXT } else { TEXT2 };
        crate::theme::icon(if ty == "ai" { "ai" } else { ty }, 14.0, ink).paint_at(ui, Rect::from_center_size(egui::pos2(r.left() + 13.0, r.center().y), egui::vec2(14.0, 14.0)));
        let mut label = if ty == "ai" {
            let kind = p["kind"].as_str().unwrap_or("");
            format!("{}{}", ai_name(kind.split('+').next().unwrap_or("")), if kind.contains('+') { " +" } else { "" })
        } else {
            part_label(p)
        };
        let mut right = r.right() - 4.0;
        // The remove button.
        let xr = Rect::from_center_size(egui::pos2(right - 10.0, r.center().y), egui::vec2(20.0, 20.0));
        let xresp = ui.interact(xr, ui.scope_id().with(("part-x", &pid)), if enabled { Sense::click() } else { Sense::hover() }).on_hover_text("Remove");
        widgets::paint_icon_btn(ui, xr, &xresp, "x", false, 12.0, enabled);
        if xresp.clicked() {
            *act = Some(RowAct::PartRemove(pid.clone()));
        }
        right = xr.left() - 8.0;
        if n > 1 {
            let (text, color) = match mode {
                "subtract" => ("Subtract", Color32::from_rgb(0xf0, 0xa3, 0xab)),
                "intersect" => ("Intersect", INFO),
                _ => ("Add", MUTED),
            };
            let g = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(11.0), color);
            let pr = Rect::from_min_size(egui::pos2(right - g.size().x - 12.0, r.center().y - g.size().y / 2.0 - 1.0), g.size() + egui::vec2(12.0, 2.0));
            ui.painter().rect_filled(pr, CornerRadius::same(4), widgets::PANEL2);
            ui.painter().galley(pr.min + egui::vec2(6.0, 1.0), g, color);
            right = pr.left() - 8.0;
        }
        let tx = r.left() + 13.0 + 7.0 + 8.0;
        let clip = ui.painter().with_clip_rect(Rect::from_min_max(egui::pos2(tx, r.top()), egui::pos2(right, r.bottom())));
        if p["placed"] == json!(false) {
            let g = clip.layout_no_wrap(label.clone(), egui::FontId::proportional(12.0), ink);
            let w = g.size().x;
            clip.galley(egui::pos2(tx, r.center().y - g.size().y / 2.0), g, ink);
            clip.text(egui::pos2(tx + w, r.center().y), egui::Align2::LEFT_CENTER, " · drag on the photo", egui::FontId::proportional(12.0), MUTED);
            label.clear();
        } else {
            clip.text(egui::pos2(tx, r.center().y), egui::Align2::LEFT_CENTER, &label, egui::FontId::proportional(12.0), ink);
        }
        if resp.clicked() {
            *act = Some(RowAct::SelPart(pid.clone()));
        }
        if enabled {
            widgets::context_menu(&resp, |ui| {
                if n > 1 && mode != "intersect" && widgets::Item::new(if mode == "subtract" { "Change to Add" } else { "Change to Subtract" }).show(ui) {
                    *act = Some(RowAct::PartMode(pid.clone(), if mode == "subtract" { "add" } else { "subtract" }));
                }
                if ty == "radial" && widgets::Item::new("Outside the shape").checked(truthy(&p["invert"])).show(ui) {
                    *act = Some(RowAct::PartOutside(pid.clone(), !truthy(&p["invert"])));
                }
                if widgets::Item::new("Duplicate").icon("copy").show(ui) {
                    *act = Some(RowAct::PartDup(pid.clone()));
                }
                widgets::menu_sep(ui);
                if widgets::Item::new(if n > 1 { "Delete" } else { "Delete mask" }).icon("trash").danger().show(ui) {
                    *act = Some(RowAct::PartRemove(pid.clone()));
                }
            });
        }
    }

    /// 3.x MaskThumb: the mask's shape in miniature, white on black.
    fn mask_thumb(&mut self, ui: &Ui, r: Rect, m: &Value, hidden: bool) {
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(4), Color32::BLACK);
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            m["parts"].to_string().hash(&mut h);
            truthy(&m["invert"]).hash(&mut h);
            h.finish()
        };
        let id = m["id"].as_str().unwrap_or("").to_string();
        let (ow, oh) = self.geometry().map_or((3.0, 2.0), |g| (g.ow, g.oh));
        let k = (88.0 / ow).min(60.0 / oh);
        let (w, h) = ((ow * k).round().max(1.0) as usize, (oh * k).round().max(1.0) as usize);
        let stale = self.mk.thumbs.get(&id).is_none_or(|t| t.0 != key);
        // While a brush paints: made again a few times a second, not every move.
        let due = self.mk.paint.is_none() || self.mk.thumbs.get(&id).is_none_or(|t| t.2.elapsed().as_millis() > 250);
        if stale && due {
            let parts: Vec<Value> = m["parts"].as_array().cloned().unwrap_or_default();
            let mut px = flightroom_engine::masks::composite(&parts, w, h, &mut self.mk.thumb_ai);
            if truthy(&m["invert"]) {
                px.iter_mut().for_each(|v| *v = 255 - *v);
            }
            let img = egui::ColorImage::from_gray([w, h], &px);
            let tex = ui.ctx().load_texture(format!("mask-thumb-{id}"), img, egui::TextureOptions::LINEAR);
            self.mk.thumbs.insert(id.clone(), (key, tex, Instant::now()));
        } else if stale {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        if let Some((_, tex, _)) = self.mk.thumbs.get(&id) {
            let s = tex.size_vec2();
            let sc = ((r.width() - 2.0) / s.x).min((r.height() - 2.0) / s.y);
            let ir = Rect::from_center_size(r.center(), s * sc);
            let tint = if hidden { Color32::from_white_alpha(115) } else { Color32::WHITE };
            p.image(tex.id(), ir, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), tint);
        }
        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, LINE2), egui::StrokeKind::Inside);
    }

    /// The selected mask's settings (right panel while masking).
    /// Handles for the selected gradient on the photo; `to_screen` / `from_screen`
    /// map the upright, uncropped photo (0-1) to the stage and back. Answers true
    /// when the pointer is busy with a handle (the stage doesn't zoom or pan then).
    /// `aspect`: the upright photo's width over its height.
    pub(super) fn handles(
        &mut self,
        ui: &Ui,
        resp: &egui::Response,
        aspect: f64,
        to_screen: &dyn Fn(f64, f64) -> Pos2,
        from_screen: &dyn Fn(Pos2) -> (f64, f64),
    ) -> bool {
        if !self.mk.on || self.mk.sampling {
            return false;
        }
        let Some(m) = self.sel_mask().cloned() else {
            return false;
        };
        let Some((mid, pid)) = self.mk.sel.clone() else {
            return false;
        };
        let Some(p) = m["parts"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["id"].as_str() == Some(&pid)))
            .cloned()
        else {
            return false;
        };
        if p["type"] == "brush" {
            return self.brush_stage(ui, resp, aspect, to_screen, from_screen, &mid, &pid);
        }
        let n = |k: &str| p[k].as_f64().unwrap_or(0.0);
        let shown = self.mk.pins && p["placed"] != json!(false);
        let painter = &ui.painter().clone().with_layer_id(egui::LayerId::new(egui::Order::Middle, egui::Id::new("mask-handles")));
        let line = Stroke::new(1.5, Color32::WHITE);
        let shadow = Stroke::new(3.0, Color32::from_black_alpha(120));
        let dot = |at: Pos2, filled: bool| {
            painter.circle(
                at,
                6.0,
                if filled {
                    Color32::WHITE
                } else {
                    Color32::from_black_alpha(90)
                },
                Stroke::new(1.5, Color32::WHITE),
            );
        };
        let mut spots: Vec<(Handle, Pos2)> = Vec::new();
        match p["type"].as_str().unwrap_or("") {
            _ if !shown => {}
            "linear" => {
                let (a, b) = (to_screen(n("x0"), n("y0")), to_screen(n("x1"), n("y1")));
                let mid_pt = a + (b - a) * 0.5;
                // Lines across the photo at both ends, as Lightroom draws them.
                let d = b - a;
                let across = egui::vec2(-d.y, d.x).normalized() * 2000.0;
                for at in [a, b] {
                    painter.line_segment([at - across, at + across], shadow);
                    painter.line_segment([at - across, at + across], line);
                }
                painter.line_segment([a, b], Stroke::new(1.0, Color32::from_white_alpha(160)));
                dot(a, true);
                dot(b, false);
                dot(mid_pt, true);
                spots = vec![
                    (Handle::LinFull, a),
                    (Handle::LinZero, b),
                    (Handle::LinMove, mid_pt),
                ];
            }
            "radial" => {
                let (cx, cy, rx, ry, ang) =
                    (n("cx"), n("cy"), n("rx"), n("ry"), n("angle").to_radians());
                // As the canvas draws it: rotated, then scaled, in pixels.
                let pt = |u: f64, v: f64| {
                    to_screen(
                        cx + ang.cos() * u * rx - ang.sin() * v * ry / aspect,
                        cy + (ang.sin() * u * rx) * aspect + ang.cos() * v * ry,
                    )
                };
                let ring: Vec<Pos2> = (0..=64)
                    .map(|i| {
                        let t = i as f64 / 64.0 * std::f64::consts::TAU;
                        pt(t.cos(), t.sin())
                    })
                    .collect();
                painter.add(egui::Shape::line(ring.clone(), shadow));
                painter.add(egui::Shape::line(ring, line));
                let c = to_screen(cx, cy);
                dot(c, true);
                let (hx, hy) = (pt(1.0, 0.0), pt(0.0, 1.0));
                dot(hx, false);
                dot(hy, false);
                // Rotate: a dot on a short stem out past the top of the ring.
                let top = pt(0.0, -1.0);
                let out = (top - c).normalized();
                let turn = top + out * 26.0;
                painter.line_segment([top, turn], shadow);
                painter.line_segment([top, turn], line);
                painter.circle(turn, 5.0, Color32::from_black_alpha(90), Stroke::new(1.5, Color32::WHITE));
                painter.circle_filled(turn, 2.0, Color32::WHITE);
                spots = vec![(Handle::RadMove, c), (Handle::RadX, hx), (Handle::RadY, hy), (Handle::RadTurn, turn)];
            }
            _ => {}
        }
        let drawn = matches!(p["type"].as_str(), Some("linear" | "radial"));
        if !drawn {
            return false;
        }
        let hover = resp.hover_pos().and_then(|h| {
            spots
                .iter()
                .find(|(_, at)| at.distance(h) < 10.0)
                .map(|x| x.0)
        });
        if resp.drag_started() {
            // Where the press was, not where the drag got past its threshold.
            let at = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            self.mk.drag = at.and_then(|h| {
                spots
                    .iter()
                    .find(|(_, at)| at.distance(h) < 10.0)
                    .map(|x| x.0)
            });
            // Anywhere else: draws it only while it hasn't been placed yet;
            // once placed, a click or drag off its handles leaves it alone.
            if self.mk.drag.is_none() && p["placed"] == json!(false) {
                self.mk.draw = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()).map(from_screen);
            }
        }
        if hover == Some(Handle::RadTurn) || self.mk.drag == Some(Handle::RadTurn) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Alias);
        } else if hover.is_some() || self.mk.drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if let Some((sx, sy)) = self.mk.draw {
            let done = resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down());
            if let Some(pos) = resp.interact_pointer_pos() {
                let (fx, fy) = from_screen(pos);
                if pos.distance(to_screen(sx, sy)) >= 4.0 {
                    let pid2 = pid.clone();
                    let linear = p["type"] == "linear";
                    self.edit_mask(&mid, move |m| {
                        if let Some(x) = m["parts"].as_array_mut().and_then(|a| a.iter_mut().find(|x| x["id"].as_str() == Some(&pid2))) {
                            if linear {
                                for (k, v) in [("x0", sx), ("y0", sy), ("x1", fx), ("y1", fy)] {
                                    x[k] = json!(v);
                                }
                            } else {
                                for (k, v) in [("cx", sx), ("cy", sy), ("rx", (fx - sx).abs().max(0.002)), ("ry", (fy - sy).abs().max(0.002)), ("angle", 0.0)] {
                                    x[k] = json!(v);
                                }
                            }
                            x["placed"] = json!(true);
                        }
                    }, done);
                }
            }
            if done {
                self.mk.draw = None;
            }
            return true;
        }
        let Some(hd) = self.mk.drag else {
            return hover.is_some() || resp.hovered();
        };
        let done = resp.drag_stopped();
        let ui_shift = ui.input(|i| i.modifiers.shift);
        if let Some(pos) = resp.interact_pointer_pos() {
            let (u, v) = from_screen(pos);
            let (du, dv) = {
                let (pu, pv) = from_screen(pos - resp.drag_delta());
                (u - pu, v - pv)
            };
            let pid2 = pid.clone();
            self.edit_mask(
                &mid,
                move |m| {
                    let Some(x) = m["parts"]
                        .as_array_mut()
                        .and_then(|a| a.iter_mut().find(|x| x["id"].as_str() == Some(&pid2)))
                    else {
                        return;
                    };
                    let g = |x: &Value, k: &str| x[k].as_f64().unwrap_or(0.0);
                    match hd {
                        Handle::LinFull => {
                            x["x0"] = json!(u);
                            x["y0"] = json!(v);
                        }
                        Handle::LinZero => {
                            x["x1"] = json!(u);
                            x["y1"] = json!(v);
                        }
                        Handle::LinMove => {
                            for (k, d) in [("x0", du), ("x1", du), ("y0", dv), ("y1", dv)] {
                                x[k] = json!(g(x, k) + d);
                            }
                        }
                        Handle::RadMove => {
                            x["cx"] = json!(u);
                            x["cy"] = json!(v);
                        }
                        Handle::RadTurn => {
                            // The pointer's direction from the centre (in units of the
                            // photo's height) becomes the ring's top.
                            let (dx, dy) = ((u - g(x, "cx")) * aspect, v - g(x, "cy"));
                            if dx.hypot(dy) > 1e-6 {
                                let mut deg = dx.atan2(-dy).to_degrees();
                                if ui_shift {
                                    deg = (deg / 15.0).round() * 15.0;
                                }
                                x["angle"] = json!(deg);
                            }
                        }
                        Handle::RadX | Handle::RadY => {
                            let (cx, cy, a) = (g(x, "cx"), g(x, "cy"), g(x, "angle").to_radians());
                            // In units of the photo's height, so the rotation is a true one.
                            let (dx, dy) = ((u - cx) * aspect, v - cy);
                            let (lu, lv) =
                                (dx * a.cos() + dy * a.sin(), -dx * a.sin() + dy * a.cos());
                            if hd == Handle::RadX {
                                x["rx"] = json!((lu.abs() / aspect).max(0.002));
                            } else {
                                x["ry"] = json!(lv.abs().max(0.002));
                            }
                        }
                    }
                    x["placed"] = json!(true);
                },
                done,
            );
        }
        if done {
            self.mk.drag = None;
        }
        true
    }
}

impl Develop {
    /// The brush on the photo (3.x MaskOverlay): a stroke per drag, its cursor
    /// rings, Alt to erase (or paint while erasing).
    #[allow(clippy::too_many_arguments)]
    fn brush_stage(&mut self, ui: &Ui, resp: &egui::Response, aspect: f64, to_screen: &dyn Fn(f64, f64) -> Pos2, from_screen: &dyn Fn(Pos2) -> (f64, f64), mid: &str, pid: &str) -> bool {
        let alt = ui.input(|i| i.modifiers.alt);
        let erase = self.mk.brush.erase != alt;
        // Screen points per upright photo pixel, times the long edge in those pixels.
        let across = to_screen(1.0, 0.0).distance(to_screen(0.0, 0.0)) as f64;
        let r = (brush_radius(&self.mk.brush) * across * (1.0f64).max(1.0 / aspect)) as f32;
        if let Some(h) = resp.hover_pos() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
            let painter = &ui.painter().clone().with_layer_id(egui::LayerId::new(egui::Order::Middle, egui::Id::new("mask-handles")));
            let ink = if erase { Color32::from_rgb(0xf0, 0xa3, 0xab) } else { Color32::WHITE };
            painter.circle_stroke(h, r, Stroke::new(2.5, Color32::from_black_alpha(140)));
            painter.circle_stroke(h, r, Stroke::new(1.3, ink));
            if self.mk.brush.feather > 0.0 {
                let ri = r * (1.0 - self.mk.brush.feather as f32 / 100.0).max(0.05);
                let pts: Vec<Pos2> = (0..=72).map(|i| h + egui::vec2((i as f32 / 72.0 * std::f32::consts::TAU).cos(), (i as f32 / 72.0 * std::f32::consts::TAU).sin()) * ri).collect();
                painter.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.3, ink.gamma_multiply(0.8)), 3.0, 3.0));
            }
            let w = Stroke::new(1.5, Color32::WHITE);
            painter.line_segment([h - egui::vec2(5.0, 0.0), h + egui::vec2(5.0, 0.0)], w);
            if !erase {
                painter.line_segment([h - egui::vec2(0.0, 5.0), h + egui::vec2(0.0, 5.0)], w);
            }
        }
        let pressed = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed());
        let set_strokes = |this: &mut Develop, f: Box<dyn FnOnce(&mut Vec<Value>)>, done: bool| {
            let pid = pid.to_string();
            this.edit_mask(mid, move |m| {
                if let Some(x) = m["parts"].as_array_mut().and_then(|a| a.iter_mut().find(|x| x["id"].as_str() == Some(&pid))) {
                    if !x["strokes"].is_array() {
                        x["strokes"] = json!([]);
                    }
                    if let Some(st) = x["strokes"].as_array_mut() {
                        f(st);
                    }
                }
            }, done);
        };
        if pressed {
            if let Some(q) = resp.interact_pointer_pos() {
                let (fx, fy) = from_screen(q);
                let b = self.mk.brush.clone();
                let st = json!({ "erase": erase, "size": brush_radius(&b), "feather": b.feather, "flow": b.flow, "pts": [[fx, fy]] });
                self.mk.paint = Some(q);
                set_strokes(self, Box::new(move |s| s.push(st)), false);
            }
        } else if let Some(last) = self.mk.paint {
            let down = ui.input(|i| i.pointer.primary_down());
            let q = ui.input(|i| i.pointer.latest_pos());
            if let Some(q) = q.filter(|q| down && q.distance(last) >= 2.0) {
                let (fx, fy) = from_screen(q);
                self.mk.paint = Some(q);
                set_strokes(self, Box::new(move |s| {
                    if let Some(st) = s.last_mut() {
                        if let Some(p) = st["pts"].as_array_mut() {
                            p.push(json!([fx, fy]));
                        }
                    }
                }), false);
            } else if !down {
                self.mk.paint = None;
                set_strokes(self, Box::new(|_| {}), true);
            }
        }
        resp.hovered() || self.mk.paint.is_some()
    }
}

/// What a click in a mask row asks for (done after the row is drawn).
enum RowAct {
    Toggle,
    Rename(String),
    Hide,
    Invert,
    ResetSliders,
    Delete,
    Duplicate(bool),
    Menu(&'static str),
    SelPart(String),
    PartMode(String, &'static str),
    PartOutside(String, bool),
    PartDup(String),
    PartRemove(String),
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::Null => false,
        _ => true,
    }
}

pub(super) fn def_of(k: &str) -> f64 {
    match k {
        "grainSize" => 25.0,
        "grainRough" => 50.0,
        _ => 0.0,
    }
}

pub fn feature_label(f: &str) -> &'static str {
    FEATURE_LABEL
        .iter()
        .find(|x| x.0 == f)
        .map_or("AI", |x| x.1)
}
