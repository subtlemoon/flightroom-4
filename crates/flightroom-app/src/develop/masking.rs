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
use flightroom_engine::masks::{adj_of, MAX_MASKS};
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
const AI_TYPES: [(&str, &str, &str, &str); 6] = [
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
const PART_TYPES: [(&str, &str); 3] = [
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
const PRESETS: [(&str, &[(&str, f64)]); 9] = [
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
/// The mask sliders by section (masks.js LOCAL_SECTIONS): key, label, min, max, step, decimals.
type Ls = (&'static str, &'static str, f64, f64, f64, usize);
const LOCAL_SECTIONS: [(&str, &str, &[Ls]); 4] = [
    (
        "tone",
        "Tone",
        &[
            ("exposure", "Exposure", -4.0, 4.0, 0.01, 2),
            ("contrast", "Contrast", -100.0, 100.0, 1.0, 0),
            ("highlights", "Highlights", -100.0, 100.0, 1.0, 0),
            ("shadows", "Shadows", -100.0, 100.0, 1.0, 0),
            ("whites", "Whites", -100.0, 100.0, 1.0, 0),
            ("blacks", "Blacks", -100.0, 100.0, 1.0, 0),
        ],
    ),
    (
        "color",
        "Color",
        &[
            ("temp", "Temp", -100.0, 100.0, 1.0, 0),
            ("tint", "Tint", -100.0, 100.0, 1.0, 0),
            ("hue", "Hue", -100.0, 100.0, 1.0, 0),
            ("saturation", "Saturation", -100.0, 100.0, 1.0, 0),
        ],
    ),
    (
        "effects",
        "Effects",
        &[
            ("texture", "Texture", -100.0, 100.0, 1.0, 0),
            ("clarity", "Clarity", -100.0, 100.0, 1.0, 0),
            ("dehaze", "Dehaze", -100.0, 100.0, 1.0, 0),
            ("glow", "Glow", -100.0, 100.0, 1.0, 0),
            ("grain", "Grain", 0.0, 100.0, 1.0, 0),
            ("grainSize", "Grain size", 0.0, 100.0, 1.0, 0),
            ("grainRough", "Roughness", 0.0, 100.0, 1.0, 0),
        ],
    ),
    (
        "detail",
        "Detail",
        &[
            ("sharpness", "Sharpness", -100.0, 100.0, 1.0, 0),
            ("noise", "Noise Reduction", -100.0, 100.0, 1.0, 0),
            ("moire", "Moire Reduction", -100.0, 100.0, 1.0, 0),
            ("defringe", "Defringe", -100.0, 100.0, 1.0, 0),
        ],
    ),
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

fn new_part(id: String, t: &str, mode: &str) -> Value {
    match t {
        "linear" => {
            json!({ "id": id, "type": "linear", "mode": mode, "x0": 0.5, "y0": 0.3, "x1": 0.5, "y1": 0.7 })
        }
        "radial" => {
            json!({ "id": id, "type": "radial", "mode": mode, "cx": 0.5, "cy": 0.5, "rx": 0.2, "ry": 0.2, "angle": 0, "feather": 50, "invert": false })
        }
        _ => {
            json!({ "id": id, "type": "luminance", "mode": "intersect", "lo": 0, "hi": 50, "smooth": 20 })
        }
    }
}

fn hue_color(h: f32, a: u8) -> Color32 {
    let c = egui::ecolor::Hsva::new(h.rem_euclid(1.0), 0.65, 1.0, 1.0).to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], a)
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
    fn masks(&self) -> &[Value] {
        self.open.as_ref().map_or(&[], |o| o.s.masks.as_slice())
    }

    fn sel_mask(&self) -> Option<&Value> {
        let (id, _) = self.mk.sel.as_ref()?;
        self.masks().iter().find(|m| m["id"].as_str() == Some(id))
    }

    /// Changes the masks (one undo step), marking them as Flightroom's.
    fn edit_masks(&mut self, f: impl FnOnce(&mut Vec<Value>), done: bool) {
        self.change(
            |s| {
                f(&mut s.masks);
                s.masks_owned = true;
            },
            done,
        );
    }

    fn edit_mask(&mut self, id: &str, f: impl FnOnce(&mut Value), done: bool) {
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
        let m = json!({ "id": id, "name": name.unwrap_or(format!("Mask {n}")), "amount": 100, "invert": false, "hidden": false, "adj": {}, "parts": [part] });
        self.edit_masks(move |ms| ms.push(m), true);
        self.mk.sel = Some((id, pid));
    }

    fn add_part(&mut self, mask: &str, part: Value) {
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
        if !self.mk.on || !self.mk.overlay {
            return None;
        }
        let m = self.sel_mask()?;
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
            point: false,
            no_overlay: false,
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
                            ui.label(t("Change one part of the photo: AI subject or sky, linear "));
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
    fn part_menu(&mut self, ui: &mut Ui, target: Option<(String, String)>) {
        ui.set_min_width(220.0);
        ui.label(widgets::faint("AI"));
        let top = ui.cursor().min;
        for (k, label, _, _) in AI_TYPES {
            if k == "background" && target.is_some() {
                continue;
            }
            let text = if k == "people" || k == "landscape" {
                format!("{label}…")
            } else {
                label.to_string()
            };
            if ui
                .add(
                    egui::Button::image_and_text(crate::theme::icon(k, 15.0, TEXT2), text)
                        .frame(false),
                )
                .clicked()
            {
                ui.close();
                self.run_ai(k, target.clone());
            }
        }
        let r = Rect::from_min_max(
            top - egui::vec2(4.0, 2.0),
            egui::pos2(top.x + ui.min_rect().width() + 4.0, ui.cursor().min.y),
        );
        ai_ring(ui, r, false);
        ui.add_space(6.0);
        ui.label(widgets::faint("Tools"));
        for (t, label) in PART_TYPES {
            if t == "luminance" && target.as_ref().is_some_and(|x| x.1 == "subtract") {
                continue;
            }
            let text = if t == "luminance" && target.is_some() {
                "Intersect with luminance range"
            } else {
                label
            };
            if ui
                .add(
                    egui::Button::image_and_text(crate::theme::icon(t, 15.0, TEXT2), text)
                        .frame(false),
                )
                .clicked()
            {
                ui.close();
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

    fn mask_row(&mut self, ui: &mut Ui, m: &Value, enabled: bool) {
        let id = m["id"].as_str().unwrap_or("").to_string();
        let active = self.mk.sel.as_ref().is_some_and(|s| s.0 == id);
        let hidden = m["hidden"].as_bool().unwrap_or(false);
        let fill = if active { SEL } else { Color32::TRANSPARENT };
        // The row's own click sits under its buttons (registered first), so ⋯, Add,
        // Subtract and the parts get their clicks; a click elsewhere selects the mask.
        let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("mask-row", &id)).sense(Sense::click()), |ui| {
        egui::Frame::new()
            .fill(fill)
            .corner_radius(CornerRadius::same(R))
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let name = m["name"].as_str().unwrap_or("Mask");
                    ui.label(egui::RichText::new(name).size(13.0).color(if hidden {
                        FAINT
                    } else {
                        TEXT
                    }));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(enabled, |ui| {
                            ui.menu_button("⋯", |ui| {
                                if ui
                                    .button(if m["invert"].as_bool().unwrap_or(false) {
                                        "Don't invert"
                                    } else {
                                        "Invert"
                                    })
                                    .clicked()
                                {
                                    self.edit_mask(
                                        &id,
                                        |m| {
                                            m["invert"] =
                                                json!(!m["invert"].as_bool().unwrap_or(false))
                                        },
                                        true,
                                    );
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(
                                        self.masks().len() < MAX_MASKS,
                                        egui::Button::new("Duplicate"),
                                    )
                                    .clicked()
                                {
                                    let mut copy = m.clone();
                                    let nid = self.mk.new_id();
                                    copy["id"] = json!(nid);
                                    copy["name"] = json!(format!(
                                        "{} copy",
                                        m["name"].as_str().unwrap_or("Mask")
                                    ));
                                    if let Some(ps) = copy["parts"].as_array_mut() {
                                        for p in ps.iter_mut() {
                                            let pid = self.mk.new_id();
                                            p["id"] = json!(pid);
                                        }
                                    }
                                    let at = id.clone();
                                    let first =
                                        copy["parts"][0]["id"].as_str().unwrap_or("").to_string();
                                    self.edit_masks(
                                        move |ms| {
                                            let i = ms
                                                .iter()
                                                .position(|x| x["id"].as_str() == Some(&at))
                                                .map_or(ms.len(), |i| i + 1);
                                            ms.insert(i, copy);
                                        },
                                        true,
                                    );
                                    self.mk.sel = Some((nid, first));
                                    ui.close();
                                }
                                if ui.button("Delete mask").clicked() {
                                    let at = id.clone();
                                    self.edit_masks(
                                        move |ms| ms.retain(|x| x["id"].as_str() != Some(&at)),
                                        true,
                                    );
                                    if active {
                                        self.mk.sel = None;
                                    }
                                    ui.close();
                                }
                            });
                            if widgets::icon_toggle(
                                ui,
                                if hidden { "eyeOff" } else { "eye" },
                                if hidden {
                                    "Show this mask"
                                } else {
                                    "Hide this mask"
                                },
                                !hidden,
                            )
                            .clicked()
                            {
                                self.edit_mask(
                                    &id,
                                    |m| {
                                        m["hidden"] = json!(!m["hidden"].as_bool().unwrap_or(false))
                                    },
                                    true,
                                );
                            }
                        });
                    });
                });
                if active {
                    for p in m["parts"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                        let pid = p["id"].as_str().unwrap_or("").to_string();
                        let on = self.mk.sel.as_ref().is_some_and(|s| s.1 == pid);
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            let mode = match p["mode"].as_str().unwrap_or("add") {
                                "subtract" => "Subtract · ",
                                "intersect" => "Intersect · ",
                                _ => "",
                            };
                            let t = egui::RichText::new(format!("{mode}{}", part_label(p)))
                                .size(12.0)
                                .color(if on { TEXT } else { MUTED });
                            if ui.add(egui::Label::new(t).sense(Sense::click())).clicked() {
                                self.mk.sel = Some((id.clone(), pid.clone()));
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if enabled
                                        && widgets::icon_button(ui, "x", "Remove this part")
                                            .clicked()
                                    {
                                        let (mid, ppid) = (id.clone(), pid.clone());
                                        let last =
                                            m["parts"].as_array().map_or(0, |a| a.len()) <= 1;
                                        if last {
                                            self.edit_masks(
                                                move |ms| {
                                                    ms.retain(|x| x["id"].as_str() != Some(&mid))
                                                },
                                                true,
                                            );
                                            self.mk.sel = None;
                                        } else {
                                            self.edit_mask(
                                                &mid,
                                                move |m| {
                                                    if let Some(a) = m["parts"].as_array_mut() {
                                                        a.retain(|x| {
                                                            x["id"].as_str() != Some(&ppid)
                                                        });
                                                    }
                                                },
                                                true,
                                            );
                                            let next = m["parts"]
                                                .as_array()
                                                .and_then(|a| {
                                                    a.iter()
                                                        .find(|x| x["id"].as_str() != Some(&pid))
                                                })
                                                .and_then(|x| x["id"].as_str())
                                                .unwrap_or("")
                                                .to_string();
                                            self.mk.sel = Some((id.clone(), next));
                                        }
                                    }
                                },
                            );
                        });
                    }
                    if enabled {
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.menu_button("Add", |ui| {
                                self.part_menu(ui, Some((id.clone(), "add".into())))
                            });
                            ui.menu_button("Subtract", |ui| {
                                self.part_menu(ui, Some((id.clone(), "subtract".into())))
                            });
                        });
                    }
                }
            });
        });
        let resp = row.response;
        if resp.clicked() && !active {
            let first = m["parts"][0]["id"].as_str().unwrap_or("").to_string();
            self.mk.sel = Some((id, first));
        }
    }

    /// The selected mask's settings (right panel while masking).
    pub(super) fn mask_adjust(&mut self, ui: &mut Ui) {
        let Some(m) = self.sel_mask().cloned() else {
            egui::Frame::new().inner_margin(16).show(ui, |ui| {
                ui.label(widgets::dim(
                    "Select a mask on the left to change it, or create one.",
                ));
            });
            return;
        };
        let id = m["id"].as_str().unwrap_or("").to_string();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 8, bottom: 12 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut name = m["name"].as_str().unwrap_or("").to_string();
                    let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(180.0).font(crate::theme::semibold(15.0)));
                    if r.changed() {
                        self.edit_mask(&id, move |m| m["name"] = json!(name), r.lost_focus());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::icon_button(ui, "refresh", "Reset mask sliders").clicked() {
                            self.edit_mask(&id, |m| {
                                m["adj"] = json!({});
                                m["tint"] = Value::Null;
                                m["point"] = Value::Null;
                                m["curve"] = Value::Null;
                                m["off"] = json!({});
                            }, true);
                        }
                    });
                });
                ui.add_space(6.0);
                let preset = PRESETS.iter().find(|(_, a)| {
                    let mut keys: HashSet<&str> = a.iter().map(|x| x.0).collect();
                    for (k, _, _, _, _, _) in LOCAL_SECTIONS.iter().flat_map(|s| s.2.iter()) {
                        if adj_of(&m, k) != def_of(k) {
                            keys.insert(k);
                        }
                    }
                    keys.iter().all(|k| a.iter().find(|x| x.0 == *k).map_or(def_of(k), |x| x.1) == adj_of(&m, k))
                });
                ui.horizontal(|ui| {
                    ui.label(widgets::dim("Effect"));
                    crate::widgets::Dd::from_id_salt("mask-preset").width(190.0).selected_text(preset.map_or("Custom", |p| p.0)).show_ui(ui, |ui| {
                        for (name, a) in PRESETS {
                            if ui.selectable_label(preset.is_some_and(|p| p.0 == name), name).clicked() {
                                let adj: serde_json::Map<String, Value> = a.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
                                self.edit_mask(&id, move |m| m["adj"] = Value::Object(adj), true);
                            }
                        }
                    });
                });
                let amount = m["amount"].as_f64().unwrap_or(100.0);
                if let Some(c) = panels::slider(ui, "mask-amount", "Amount", amount, 0.0, 100.0, 100.0, 1.0, 0, false, true) {
                    self.edit_mask(&id, move |m| m["amount"] = json!(c.value), c.done);
                }
                let mut inv = m["invert"].as_bool().unwrap_or(false);
                if crate::widgets::check(ui, &mut inv, "Invert").changed() {
                    self.edit_mask(&id, move |m| m["invert"] = json!(inv), true);
                }
                // The selected part's own settings.
                let part = self.mk.sel.as_ref().and_then(|s| m["parts"].as_array()?.iter().find(|p| p["id"].as_str() == Some(&s.1))).cloned();
                if let Some(p) = part {
                    let pid = p["id"].as_str().unwrap_or("").to_string();
                    let set_part = |this: &mut Develop, k: &'static str, v: Value, done: bool| {
                        let pid = pid.clone();
                        this.edit_mask(&id, move |m| {
                            if let Some(x) = m["parts"].as_array_mut().and_then(|a| a.iter_mut().find(|x| x["id"].as_str() == Some(&pid))) {
                                x[k] = v;
                            }
                        }, done);
                    };
                    match p["type"].as_str().unwrap_or("") {
                        "luminance" => {
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("Luminance range").size(12.0).color(MUTED));
                            for (k, label, d) in [("lo", "From", 0.0), ("hi", "To", 50.0), ("smooth", "Smoothness", 20.0)] {
                                if let Some(c) = panels::slider(ui, &format!("lum-{k}"), label, p[k].as_f64().unwrap_or(d), 0.0, 100.0, d, 1.0, 0, false, true) {
                                    set_part(self, k, json!(c.value), c.done);
                                }
                            }
                        }
                        "radial" => {
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("Radial gradient").size(12.0).color(MUTED));
                            if let Some(c) = panels::slider(ui, "rad-feather", "Feather", p["feather"].as_f64().unwrap_or(50.0), 0.0, 100.0, 50.0, 1.0, 0, false, true) {
                                set_part(self, "feather", json!(c.value), c.done);
                            }
                            if let Some(c) = panels::slider(ui, "rad-angle", "Angle", p["angle"].as_f64().unwrap_or(0.0), -180.0, 180.0, 0.0, 1.0, 0, false, true) {
                                set_part(self, "angle", json!(c.value), c.done);
                            }
                            let mut pin = p["invert"].as_bool().unwrap_or(false);
                            if crate::widgets::check(ui, &mut pin, "Outside instead of inside").changed() {
                                set_part(self, "invert", json!(pin), true);
                            }
                            ui.label(widgets::faint("Drag the centre dot to move it and the edge dots to size it."));
                        }
                        "linear" => {
                            ui.add_space(6.0);
                            ui.label(widgets::faint("Drag the end dots on the photo: full change at the solid one, fading out to the hollow one. The middle dot moves it."));
                        }
                        _ => {}
                    }
                }
                for (sec, title, sliders) in LOCAL_SECTIONS {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(title).size(12.0).color(MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let off = m["off"][sec].as_bool().unwrap_or(false);
                            if widgets::icon_toggle(ui, if off { "eyeOff" } else { "eye" }, if off { "Turn this section on" } else { "Turn this section off" }, !off).clicked() {
                                self.edit_mask(&id, move |m| {
                                    if !m["off"].is_object() {
                                        m["off"] = json!({});
                                    }
                                    m["off"][sec] = json!(!off);
                                }, true);
                            }
                        });
                    });
                    for &(k, label, min, max, step, dec) in sliders {
                        let v = m["adj"][k].as_f64().unwrap_or(def_of(k));
                        if let Some(c) = panels::slider(ui, &format!("mask-{k}"), label, v, min, max, def_of(k), step, dec, false, true) {
                            self.edit_mask(&id, move |m| {
                                if !m["adj"].is_object() {
                                    m["adj"] = json!({});
                                }
                                m["adj"][k] = json!(c.value);
                            }, c.done);
                        }
                    }
                }
            });
        });
    }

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
        if !self.mk.on || !self.mk.pins {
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
        let n = |k: &str| p[k].as_f64().unwrap_or(0.0);
        let painter = ui.painter();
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
                spots = vec![(Handle::RadMove, c), (Handle::RadX, hx), (Handle::RadY, hy)];
            }
            _ => {}
        }
        if spots.is_empty() {
            return false;
        }
        let hover = resp.hover_pos().and_then(|h| {
            spots
                .iter()
                .find(|(_, at)| at.distance(h) < 10.0)
                .map(|x| x.0)
        });
        if resp.drag_started() {
            self.mk.drag = resp.interact_pointer_pos().and_then(|h| {
                spots
                    .iter()
                    .find(|(_, at)| at.distance(h) < 10.0)
                    .map(|x| x.0)
            });
        }
        if hover.is_some() || self.mk.drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let Some(hd) = self.mk.drag else {
            return hover.is_some();
        };
        let done = resp.drag_stopped();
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

fn def_of(k: &str) -> f64 {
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
