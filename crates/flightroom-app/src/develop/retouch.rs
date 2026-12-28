//! Retouch (3.x retouch.jsx, rtstage.jsx, rtpanels.jsx): Photoshop's tools and
//! layers over the live Develop photo. It is the Develop tab in another mode
//! (Ctrl+E), so it keeps the same photo, settings and undo history; the layers
//! are kept in the settings as 3.x keeps them (the engine draws them).
//!
//! Positions are photo fractions of the upright, uncropped photo, as in 3.x.

use super::panels;
use super::Develop;
use crate::theme::{self, *};
use crate::widgets;
use egui::{Align2, Color32, CornerRadius, FontId, Key, Pos2, Sense, Stroke, Ui};
use flightroom_engine::params::Settings;
use flightroom_engine::retouch as rx;
use serde_json::{json, Value};
use std::collections::HashMap;

/// [id, label, icon, key]; a group shares one place on the tool bar (Shift+key goes round it).
type ToolDef = (&'static str, &'static str, &'static str, &'static str);
pub const TOOL_GROUPS: &[&[ToolDef]] = &[
    &[("move", "Move Tool", "move", "V")],
    &[("marquee", "Rectangular Marquee Tool", "marquee", "M"), ("ellipse", "Elliptical Marquee Tool", "ellipseSel", "M")],
    &[("lasso", "Lasso Tool", "lasso", "L"), ("polygon", "Polygonal Lasso Tool", "polyLasso", "L")],
    &[("quick", "Quick Selection Tool", "quickSel", "W"), ("wand", "Magic Wand Tool", "wand", "W")],
    &[("dropper", "Eyedropper Tool", "dropper", "I")],
    &[
        ("spot", "Spot Healing Brush Tool", "spot", "J"),
        ("heal", "Healing Brush Tool", "heal", "J"),
        ("patch", "Patch Tool", "patch", "J"),
        ("redeye", "Red Eye Tool", "redeye", "J"),
    ],
    &[("brush", "Brush Tool", "brush", "B"), ("pencil", "Pencil Tool", "pencil", "B")],
    &[("clone", "Clone Stamp Tool", "stamp", "S")],
    &[("eraser", "Eraser Tool", "eraser", "E")],
    &[("gradient", "Gradient Tool", "gradient", "G"), ("bucket", "Paint Bucket Tool", "bucket", "G")],
    &[("blur", "Blur Tool", "blurTool", "R"), ("sharpen", "Sharpen Tool", "sharpenTool", "R"), ("smudge", "Smudge Tool", "smudge", "R")],
    &[("dodge", "Dodge Tool", "dodge", "O"), ("burn", "Burn Tool", "burn", "O"), ("sponge", "Sponge Tool", "sponge", "O")],
    &[("type", "Horizontal Type Tool", "type", "T")],
    &[
        ("rect", "Rectangle Tool", "shapeRect", "U"),
        ("ellipseShape", "Ellipse Tool", "shapeEllipse", "U"),
        ("triangle", "Triangle Tool", "triangle", "U"),
        ("polygonShape", "Polygon Tool", "polygon", "U"),
        ("line", "Line Tool", "line", "U"),
    ],
    &[("hand", "Hand Tool", "hand", "H")],
    &[("zoom", "Zoom Tool", "zoom", "Z")],
];

fn tool_def(id: &str) -> Option<(usize, ToolDef)> {
    TOOL_GROUPS.iter().enumerate().find_map(|(g, ts)| ts.iter().find(|t| t.0 == id).map(|t| (g, *t)))
}

const BRUSHES: &[&str] = &["brush", "pencil", "eraser", "clone", "spot", "heal", "blur", "sharpen", "smudge", "dodge", "burn", "sponge"];
fn shape_kind(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "rect" => "rect",
        "ellipseShape" => "ellipse",
        "triangle" => "triangle",
        "polygonShape" => "polygon",
        "line" => "line",
        _ => return None,
    })
}
const SELECTORS: &[&str] = &["marquee", "ellipse", "lasso", "polygon", "quick", "wand"];
/// Tools that work on the photo's pixels, so they go on a layer of their own over an adjustment or fill layer.
const PIXEL_TOOLS: &[&str] = &["clone", "heal", "spot", "patch", "redeye", "blur", "sharpen", "smudge", "dodge", "burn", "sponge"];

fn op_of(tool: &str) -> &'static str {
    match tool {
        "brush" | "pencil" => "paint",
        "eraser" => "erase",
        "clone" => "clone",
        "heal" => "heal",
        "spot" => "spot",
        "blur" => "blur",
        "sharpen" => "sharpen",
        "smudge" => "smudge",
        "dodge" => "dodge",
        "burn" => "burn",
        _ => "sponge",
    }
}

/// A tool's settings (retouch.jsx RETOUCH_DEFAULT). Size: the brush radius as a fraction of the long edge.
#[derive(Clone, Copy, Debug)]
pub struct Opts {
    pub size: f64,
    pub hard: f64,
    pub opacity: Option<f64>,
    pub flow: Option<f64>,
    pub strength: Option<f64>,
    pub range: Option<f64>,
    pub protect: Option<bool>,
}

fn default_opts() -> HashMap<&'static str, Opts> {
    let o = |size, hard, opacity: Option<f64>, flow: Option<f64>, strength: Option<f64>, range: Option<f64>, protect: Option<bool>| Opts { size, hard, opacity, flow, strength, range, protect };
    HashMap::from([
        ("brush", o(0.006, 80.0, Some(100.0), Some(100.0), None, None, None)),
        ("pencil", o(0.0015, 100.0, Some(100.0), Some(100.0), None, None, None)),
        ("eraser", o(0.01, 60.0, Some(100.0), Some(100.0), None, None, None)),
        ("clone", o(0.01, 50.0, Some(100.0), Some(100.0), None, None, None)),
        ("spot", o(0.008, 50.0, None, None, None, None, None)),
        ("heal", o(0.008, 50.0, None, None, None, None, None)),
        ("blur", o(0.01, 40.0, None, None, Some(50.0), None, None)),
        ("sharpen", o(0.01, 40.0, None, None, Some(50.0), None, None)),
        ("smudge", o(0.01, 40.0, None, None, Some(50.0), None, None)),
        ("dodge", o(0.015, 30.0, None, None, Some(50.0), Some(1.0), Some(true))),
        ("burn", o(0.015, 30.0, None, None, Some(50.0), Some(1.0), Some(true))),
        ("sponge", o(0.015, 30.0, None, None, Some(50.0), Some(1.0), None)),
        ("quick", o(0.01, 100.0, None, None, None, None, None)),
        ("bucket", o(0.01, 100.0, Some(100.0), None, None, None, None)),
        ("redeye", o(0.012, 50.0, None, None, Some(50.0), None, None)),
    ])
}

/// What a picture of the photo is wanted for (it's drawn on the engine's thread).
pub enum Want {
    /// A spot heal looking for where to copy from.
    Spot { layer: String, mask: bool, op: Value },
    /// The Eyedropper: the colour at (x, y), for the background colour with Alt.
    Dropper { x: f64, y: f64, bg: bool },
    /// Magic Wand: the area like the spot clicked.
    Wand { f: [f64; 2], mode: String },
    /// Quick Selection: the areas like what the stroke went over (brush radius: fraction of the long edge).
    Quick { pts: Vec<[f64; 2]>, size: f64, mode: String },
    /// Paint Bucket: fills the area like the spot clicked.
    Bucket { f: [f64; 2] },
    /// Select > Grow (joined on) and Similar (anywhere).
    Grow { contiguous: bool },
    /// Select > Color Range.
    Range { range: &'static str },
    /// Ctrl+C with no layer picked: the photo itself.
    Copy,
}

pub struct TypeOpts {
    pub font: String,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    pub align: &'static str,
}

pub struct ShapeOpts {
    pub no_fill: bool,
    pub stroke_on: bool,
    pub stroke_w: f64,
    pub radius: f64,
    pub sides: f64,
    pub star: bool,
    pub weight: f64,
}

#[derive(Clone)]
pub struct Xform {
    pub layer: bool,
    pub id: String,
    pub bx: [f64; 4],
    pub tf0: rx::Tf,
    pub tf: rx::Tf,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Handle {
    Move,
    Rotate,
    /// A side or corner: x and y of the handle in the box (-1, 0, 1).
    Side(i8, i8),
}

pub(super) enum Drag {
    Xf { h: Handle, m0: rx::Tf, p0: [f64; 2], c: [f64; 2] },
    Stroke { layer: String, mask: bool, op: String, last: Pos2, spot: bool },
    Box { start: [f64; 2], at: Pos2, end: [f64; 2], mode: String, alt: bool },
    Lasso { pts: Vec<[f64; 2]>, mode: String, at: Pos2 },
    MoveSel { at: [f64; 2] },
    Quick { pts: Vec<[f64; 2]>, mode: String },
    Patch { from: [f64; 2], to: [f64; 2] },
    Move { id: String, p0: [f64; 2], m0: rx::Tf, moved: bool },
    Gradient { start: [f64; 2], end: [f64; 2], target: Option<(String, bool, String)> },
}

pub struct Rt {
    pub on: bool,
    pub tool: &'static str,
    pub(super) group_tool: HashMap<usize, &'static str>,
    pub(super) opts: HashMap<&'static str, Opts>,
    pub fg: [f64; 3],
    pub bg: [f64; 3],
    pub(super) feather: f64,
    pub(super) sel_mode: &'static str,
    pub(super) aligned: bool,
    pub(super) grad_style: &'static str,
    pub(super) grad_colors: &'static str,
    pub(super) grad_reverse: bool,
    pub(super) grad_opacity: f64,
    pub active: Option<String>,
    pub selection: Option<Value>,
    pub(super) last_sel: Option<Value>,
    pub edit_mask: bool,
    pub(super) clone_src: Option<([f64; 2], Option<[f64; 2]>)>,
    pub(super) drag: Option<Drag>,
    pub(super) last_end: Option<[f64; 2]>,
    pub(super) poly: Option<(Vec<[f64; 2]>, String)>,
    pub(super) outline: Option<(String, Vec<Vec<[f64; 2]>>)>,
    pub(super) renaming: Option<(String, String)>,
    pub toast: Option<String>,
    /// A spot heal waiting for its picture.
    pub(super) waiting: bool,
    pub(super) space: Option<bool>,
    pub(super) ow: f64,
    pub(super) oh: f64,
    pub(super) curve_ch: usize,
    pub(super) curve_drag: Option<usize>,
    /// The type layer being typed on.
    pub(super) typing: Option<String>,
    pub(super) type_opts: TypeOpts,
    pub(super) shape_opts: ShapeOpts,
    /// Free Transform: what's being transformed, its box (oriented px, before the transform), and the transform then and now.
    pub(super) xform: Option<Xform>,
    pub(super) dialog: Option<super::rtmenu::Dialog>,
    /// Screen points per photo px, as last drawn.
    pub(super) k: f64,
    /// Pictures being got ready to place.
    pub(super) placing: Vec<super::place::Placing>,
    /// Placed pictures' Layers-panel thumbnails, by their source.
    pub(super) thumbs: HashMap<String, Option<egui::TextureHandle>>,
    /// Magic Wand and Paint Bucket: how alike (0-255), and only joined pixels.
    pub(super) tol: f64,
    pub(super) contiguous: bool,
    /// Select > Modify's amount (px).
    pub(super) modify_px: f64,
    /// The layer copied last (kept from one document to the next) and the size of its document.
    pub(super) clip: Option<(Value, f64, f64)>,
}

impl Default for Rt {
    fn default() -> Self {
        Rt {
            on: false,
            tool: "brush",
            group_tool: HashMap::new(),
            opts: default_opts(),
            fg: [0.0, 0.0, 0.0],
            bg: [1.0, 1.0, 1.0],
            feather: 0.0,
            sel_mode: "new",
            aligned: true,
            grad_style: "linear",
            grad_colors: "fgbg",
            grad_reverse: false,
            grad_opacity: 100.0,
            active: None,
            selection: None,
            last_sel: None,
            edit_mask: false,
            clone_src: None,
            drag: None,
            last_end: None,
            poly: None,
            outline: None,
            renaming: None,
            toast: None,
            waiting: false,
            space: None,
            ow: 1.0,
            oh: 1.0,
            curve_ch: 0,
            curve_drag: None,
            k: 1.0,
            typing: None,
            type_opts: TypeOpts { font: "Arial".into(), size: 0.05, bold: false, italic: false, align: "left" },
            shape_opts: ShapeOpts { no_fill: false, stroke_on: false, stroke_w: 0.002, radius: 0.0, sides: 5.0, star: false, weight: 0.003 },
            xform: None,
            dialog: None,
            placing: Vec::new(),
            thumbs: HashMap::new(),
            tol: 32.0,
            contiguous: true,
            modify_px: 10.0,
            clip: None,
        }
    }
}

impl Rt {
    /// A placed picture's thumbnail for the Layers panel (made once).
    fn thumb(&mut self, ctx: &egui::Context, src: &str) -> Option<&egui::TextureHandle> {
        if !self.thumbs.contains_key(src) {
            if self.thumbs.len() > 64 {
                self.thumbs.clear();
            }
            let t = flightroom_engine::raster::thumbnail(src, 48).map(|(w, h, rgba)| {
                ctx.load_texture(format!("rt-thumb-{src}"), egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba), egui::TextureOptions::LINEAR)
            });
            self.thumbs.insert(src.to_string(), t);
        }
        self.thumbs.get(src)?.as_ref()
    }

    /// A new photo: nothing selected, nothing being drawn.
    pub fn reset(&mut self, layers: &[Value]) {
        // "psd:<layer>" names a layer of whichever document is open.
        self.thumbs.retain(|k, _| !k.starts_with("psd:"));
        self.active = layers.last().and_then(|l| l["id"].as_str()).map(String::from);
        self.selection = None;
        self.last_sel = None;
        self.clone_src = None;
        self.drag = None;
        self.poly = None;
        self.edit_mask = false;
        self.waiting = false;
        self.outline = None;
        self.typing = None;
        self.xform = None;
        self.dialog = None;
    }

    fn set_selection(&mut self, sel: Option<Value>) {
        if let Some(old) = self.selection.take() {
            self.last_sel = Some(old);
        }
        self.selection = sel;
    }

    fn say(&mut self, t: impl Into<String>) {
        self.toast = Some(t.into());
    }

    fn opt(&self) -> Opts {
        self.opts.get(self.tool).copied().unwrap_or(Opts { size: 0.01, hard: 50.0, opacity: None, flow: None, strength: None, range: None, protect: None })
    }

    fn set_tool(&mut self, t: &'static str) {
        if let Some((g, _)) = tool_def(t) {
            self.group_tool.insert(g, t);
        }
        self.tool = t;
        self.poly = None;
        self.last_end = None;
    }

    fn long(&self) -> f64 {
        self.ow.max(self.oh)
    }
}

fn grey(c: [f64; 3]) -> [f64; 3] {
    let v = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    [v, v, v]
}

fn color32(c: [f64; 3]) -> Color32 {
    let b = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(b(c[0]), b(c[1]), b(c[2]))
}

/// A layer mask showing just the selection (or hiding it).
fn mask_from(sel: Option<&Value>, hide: bool, id: String) -> Value {
    match sel {
        Some(sel) => json!({ "base": if hide { 1 } else { 0 }, "ops": [{ "id": id, "t": "fill", "color": if hide { [0, 0, 0] } else { [1, 1, 1] }, "opacity": 100, "clip": sel }] }),
        None => json!({ "base": if hide { 0 } else { 1 }, "ops": [] }),
    }
}

/// The part of an RGBA picture (`w` wide) that `alpha` shows: its box and its pixels, see-through around it.
fn cut_out(px: &[u8], alpha: &[u8], w: usize) -> Option<([u32; 4], Vec<u8>)> {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (i, _) in alpha.iter().enumerate().filter(|(_, a)| **a > 0) {
        let (x, y) = (i % w, i / w);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
    }
    if x1 == 0 {
        return None;
    }
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for i in (y0..y1).flat_map(|y| (x0..x1).map(move |x| y * w + x)) {
        out.extend_from_slice(&[px[i * 4], px[i * 4 + 1], px[i * 4 + 2], alpha[i]]);
    }
    Some(([x0 as u32, y0 as u32, x1 as u32, y1 as u32], out))
}

/// A placed picture's place in a document of another shape: as wide a part of
/// it as before (or as fits), centred where it was, its proportions kept.
fn refit(im: &Value, cw: f64, ch: f64, ow: f64, oh: f64) -> Value {
    let [x0, y0, x1, y1] = ["x0", "y0", "x1", "y1"].map(|k| rx::n0(im, k));
    let (w, h) = (((x1 - x0) * cw).max(1.0), ((y1 - y0) * ch).max(1.0));
    let k = (ow / cw).min(oh / ch);
    let (pw, ph) = (w * k / ow, h * k / oh);
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let mut o = im.clone();
    o["x0"] = json!(cx - pw / 2.0);
    o["x1"] = json!(cx + pw / 2.0);
    o["y0"] = json!(cy - ph / 2.0);
    o["y1"] = json!(cy + ph / 2.0);
    o
}

/// A copy of a layer with new ids for it and its ops.
fn copy_layer(l: &Value, id: String, mut next: impl FnMut() -> String) -> Value {
    let mut c = l.clone();
    c["id"] = json!(id);
    let mut fresh = |ops: &mut Value| {
        if let Some(a) = ops.as_array_mut() {
            for op in a {
                op["id"] = json!(next());
            }
        }
    };
    fresh(&mut c["ops"]);
    if c["mask"].is_object() {
        fresh(&mut c["mask"]["ops"]);
    }
    c
}

// --- the layer tree ------------------------------------------------------------------

pub(super) struct Node {
    pub(super) l: Value,
    pub(super) kids: Vec<Node>,
}

/// The layers as a tree, top first.
pub(super) fn tree_of(layers: &[Value]) -> Vec<Node> {
    layer_tree(layers, None)
}

/// A tree back to the list, bottom first.
pub(super) fn flatten_tree(nodes: Vec<Node>) -> Vec<Value> {
    flatten(nodes)
}

/// Layers as a tree, top first (a group's layers sit just below it in the list).
fn layer_tree(layers: &[Value], parent: Option<&str>) -> Vec<Node> {
    layers
        .iter()
        .rev()
        .filter(|l| l["parent"].as_str() == parent)
        .map(|l| Node {
            kids: if rx::kind_of(l) == "group" { layer_tree(layers, l["id"].as_str()) } else { vec![] },
            l: l.clone(),
        })
        .collect()
}

/// Back to the list, bottom first.
fn flatten(nodes: Vec<Node>) -> Vec<Value> {
    let mut out = Vec::new();
    for n in nodes.into_iter().rev() {
        out.extend(flatten(n.kids));
        out.push(n.l);
    }
    out
}

fn arrange(layers: &[Value], id: &str, how: &str) -> Vec<Value> {
    fn walk(nodes: &mut Vec<Node>, id: &str, how: &str) -> bool {
        if let Some(i) = nodes.iter().position(|n| n.l["id"].as_str() == Some(id)) {
            let n = nodes.remove(i);
            let j = match how {
                "top" => 0,
                "bottom" => nodes.len(),
                "up" => i.saturating_sub(1),
                _ => (i + 1).min(nodes.len()),
            };
            nodes.insert(j, n);
            return true;
        }
        nodes.iter_mut().any(|n| walk(&mut n.kids, id, how))
    }
    let mut tree = layer_tree(layers, None);
    walk(&mut tree, id, how);
    flatten(tree)
}

// --- adjustments (adjust.js) ------------------------------------------------------------

type AdjSlider = (&'static str, &'static str, f64, f64, f64, f64);
pub const ADJUSTMENTS: &[(&str, &str, &str, &[AdjSlider])] = &[
    ("brightness", "Brightness/Contrast", "luminance", &[("brightness", "Brightness", -150.0, 150.0, 0.0, 1.0), ("contrast", "Contrast", -50.0, 100.0, 0.0, 1.0)]),
    ("levels", "Levels", "adjust", &[]),
    ("curves", "Curves", "adjust", &[]),
    ("exposure", "Exposure", "luminance", &[("exposure", "Exposure", -20.0, 20.0, 0.0, 0.01), ("offset", "Offset", -0.5, 0.5, 0.0, 0.0001), ("gamma", "Gamma Correction", 0.01, 9.99, 1.0, 0.01)]),
    ("vibrance", "Vibrance", "adjust", &[("vibrance", "Vibrance", -100.0, 100.0, 0.0, 1.0), ("saturation", "Saturation", -100.0, 100.0, 0.0, 1.0)]),
    ("hsl", "Hue/Saturation", "adjust", &[("hue", "Hue", -180.0, 180.0, 0.0, 1.0), ("sat", "Saturation", -100.0, 100.0, 0.0, 1.0), ("light", "Lightness", -100.0, 100.0, 0.0, 1.0)]),
    ("balance", "Color Balance", "adjust", &[("cr", "Cyan / Red", -100.0, 100.0, 0.0, 1.0), ("mg", "Magenta / Green", -100.0, 100.0, 0.0, 1.0), ("yb", "Yellow / Blue", -100.0, 100.0, 0.0, 1.0)]),
    (
        "bw",
        "Black & White",
        "invert",
        &[
            ("reds", "Reds", -200.0, 300.0, 40.0, 1.0),
            ("yellows", "Yellows", -200.0, 300.0, 60.0, 1.0),
            ("greens", "Greens", -200.0, 300.0, 40.0, 1.0),
            ("cyans", "Cyans", -200.0, 300.0, 60.0, 1.0),
            ("blues", "Blues", -200.0, 300.0, 20.0, 1.0),
            ("magentas", "Magentas", -200.0, 300.0, 80.0, 1.0),
        ],
    ),
    ("photo", "Photo Filter", "adjust", &[("density", "Density", 1.0, 100.0, 25.0, 1.0)]),
    ("mixer", "Channel Mixer", "adjust", &[("r", "Red", -200.0, 200.0, 0.0, 1.0), ("g", "Green", -200.0, 200.0, 0.0, 1.0), ("b", "Blue", -200.0, 200.0, 0.0, 1.0), ("k", "Constant", -200.0, 200.0, 0.0, 1.0)]),
    ("selective", "Selective Color", "adjust", &[("c", "Cyan", -100.0, 100.0, 0.0, 1.0), ("m", "Magenta", -100.0, 100.0, 0.0, 1.0), ("y", "Yellow", -100.0, 100.0, 0.0, 1.0), ("k", "Black", -100.0, 100.0, 0.0, 1.0)]),
    ("invert", "Invert", "invert", &[]),
    ("posterize", "Posterize", "adjust", &[("levels", "Levels", 2.0, 255.0, 4.0, 1.0)]),
    ("threshold", "Threshold", "adjust", &[("level", "Threshold Level", 1.0, 255.0, 128.0, 1.0)]),
    ("gradmap", "Gradient Map", "gradient", &[]),
];

const PHOTO_FILTERS: &[(&str, [f64; 3])] = &[
    ("Warming Filter (85)", [0.925, 0.541, 0.0]),
    ("Warming Filter (LBA)", [0.98, 0.6, 0.02]),
    ("Warming Filter (81)", [0.92, 0.69, 0.11]),
    ("Cooling Filter (80)", [0.0, 0.427, 1.0]),
    ("Cooling Filter (LBB)", [0.0, 0.36, 1.0]),
    ("Cooling Filter (82)", [0.0, 0.71, 1.0]),
    ("Red", [0.918, 0.102, 0.102]),
    ("Orange", [0.953, 0.518, 0.09]),
    ("Yellow", [0.976, 0.89, 0.11]),
    ("Green", [0.098, 0.788, 0.098]),
    ("Cyan", [0.114, 0.796, 0.918]),
    ("Blue", [0.114, 0.208, 0.918]),
    ("Violet", [0.608, 0.114, 0.918]),
    ("Magenta", [0.89, 0.094, 0.89]),
    ("Sepia", [0.675, 0.478, 0.2]),
    ("Deep Red", [1.0, 0.082, 0.082]),
    ("Deep Blue", [0.004, 0.196, 0.643]),
    ("Deep Emerald", [0.0, 0.369, 0.0]),
    ("Deep Yellow", [1.0, 0.835, 0.0]),
    ("Underwater", [0.0, 0.761, 0.694]),
];
const SELECTIVE_COLORS: &[(&str, &str)] = &[("reds", "Reds"), ("yellows", "Yellows"), ("greens", "Greens"), ("cyans", "Cyans"), ("blues", "Blues"), ("magentas", "Magentas"), ("whites", "Whites"), ("neutrals", "Neutrals"), ("blacks", "Blacks")];
const CHANNELS: &[(&str, &str)] = &[("rgb", "RGB"), ("r", "Red"), ("g", "Green"), ("b", "Blue")];

fn adj_label(t: &str) -> &'static str {
    ADJUSTMENTS.iter().find(|a| a.0 == t).map_or("Adjustment", |a| a.1)
}

/// A new adjustment's settings (Photoshop's defaults), as adjust.js newAdjustment.
pub fn new_adjustment(t: &str) -> Value {
    let mut a = json!({ "type": t });
    for s in ADJUSTMENTS.iter().find(|x| x.0 == t).map_or(&[][..], |x| x.3) {
        a[s.0] = json!(s.4);
    }
    let level = json!({ "in0": 0, "in1": 255, "gamma": 1, "out0": 0, "out1": 255 });
    let line = json!([[0, 0], [255, 255]]);
    match t {
        "levels" => {
            a["ch"] = json!("rgb");
            for c in ["rgb", "r", "g", "b"] {
                a[c] = level.clone();
            }
        }
        "curves" => {
            a["ch"] = json!("rgb");
            for c in ["rgb", "r", "g", "b"] {
                a[c] = line.clone();
            }
        }
        "hsl" => a["colorize"] = json!(false),
        "balance" => return json!({ "tone": "mid", "shadows": [0, 0, 0], "mid": [0, 0, 0], "highlights": [0, 0, 0], "preserve": true, "type": t }),
        "bw" => {
            a["tint"] = json!(false);
            a["tintColor"] = json!([0.88, 0.78, 0.6]);
        }
        "photo" => {
            a["color"] = json!(PHOTO_FILTERS[0].1);
            a["preserve"] = json!(true);
        }
        "mixer" => return json!({ "type": t, "out": "r", "mono": false, "rows": { "r": [100, 0, 0, 0], "g": [0, 100, 0, 0], "b": [0, 0, 100, 0] } }),
        "selective" => {
            let cmyk: serde_json::Map<String, Value> = SELECTIVE_COLORS.iter().map(|(k, _)| (k.to_string(), json!([0, 0, 0, 0]))).collect();
            return json!({ "type": t, "color": "reds", "absolute": false, "cmyk": cmyk });
        }
        "gradmap" => return json!({ "type": t, "c0": [0, 0, 0], "c1": [1, 1, 1], "reverse": false }),
        _ => {}
    }
    a
}

fn kind_icon(l: &Value) -> &'static str {
    match rx::kind_of(l) {
        "photo" => "photo",
        "adjust" => ADJUSTMENTS.iter().find(|a| Some(a.0) == l["adj"]["type"].as_str()).map_or("adjust", |a| a.2),
        "fill" => "bucket",
        "group" => "folder",
        "text" => "type",
        "shape" => "shapeRect",
        "image" => "landscape",
        "stamp" => "copy",
        "stretch" => "rowSel",
        _ => "brush",
    }
}

fn nums3(v: &Value) -> [f64; 3] {
    [v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0), v[2].as_f64().unwrap_or(0.0)]
}

// --- Develop in Retouch mode --------------------------------------------------------------

/// Where a stroke goes: a layer (made when there's none to use), or its mask.
struct Target {
    id: String,
    mask: bool,
    keep_alpha: bool,
    new: Option<Value>,
}

impl Develop {
    fn layers(&self) -> &[Value] {
        self.open.as_ref().map_or(&[], |o| o.s.layers.as_slice())
    }

    fn cur_layer(&self) -> Option<&Value> {
        let id = self.rt.active.as_deref()?;
        self.layers().iter().find(|l| l["id"].as_str() == Some(id))
    }

    fn layer_by<'a>(s: &'a mut Settings, id: &str) -> Option<&'a mut Value> {
        s.layers.iter_mut().find(|l| l["id"].as_str() == Some(id))
    }

    /// A new layer just above the active one (in its group), made active.
    pub(super) fn new_layer_value(&mut self, name: Option<String>, kind: &str, extra: Value) -> Value {
        let id = self.mk.new_id();
        let mut l = rx::new_layer(self.layers(), id, name, kind, extra);
        if let Some(p) = self.cur_layer().and_then(|c| c["parent"].as_str()) {
            l["parent"] = json!(p);
        }
        l
    }

    fn put_layer(s: &mut Settings, active: Option<&str>, l: Value) {
        let i = active.and_then(|a| s.layers.iter().position(|x| x["id"].as_str() == Some(a))).map_or(s.layers.len(), |i| i + 1);
        s.layers.insert(i, l);
    }

    pub(super) fn insert_layer(&mut self, l: Value) -> String {
        let id = l["id"].as_str().unwrap_or("").to_string();
        let active = self.rt.active.clone();
        self.change(move |s| Self::put_layer(s, active.as_deref(), l), true);
        self.rt.active = Some(id.clone());
        self.rt.edit_mask = false;
        id
    }

    fn change_layer(&mut self, id: &str, f: impl FnOnce(&mut Value), done: bool) {
        let id = id.to_string();
        self.change(
            move |s| {
                if let Some(l) = Self::layer_by(s, &id) {
                    f(l);
                }
            },
            done,
        );
    }

    /// Where a stroke of `tool` goes (retouch.jsx paintTarget); None when the layer is locked.
    fn paint_target(&mut self, tool: &str) -> Option<Target> {
        let cur = self.cur_layer().cloned();
        let kind = cur.as_ref().map(rx::kind_of).unwrap_or("");
        let edit_mask = self.rt.edit_mask;
        if let Some(l) = &cur {
            let lock = &l["lock"];
            if rx::truthy(lock, "all") || (rx::truthy(lock, "pixels") && !edit_mask) {
                let n = l["name"].as_str().unwrap_or("This layer").to_string();
                self.rt.say(format!("{n} is locked"));
                return None;
            }
        }
        let fresh = |me: &mut Self| {
            let l = me.new_layer_value(None, "pixel", json!({}));
            Some(Target { id: l["id"].as_str().unwrap_or("").into(), mask: false, keep_alpha: false, new: Some(l) })
        };
        let keep = cur.as_ref().is_some_and(|l| rx::truthy(&l["lock"], "alpha"));
        let id = cur.as_ref().and_then(|l| l["id"].as_str()).unwrap_or("").to_string();
        if PIXEL_TOOLS.contains(&tool) {
            if cur.is_some() && rx::paintable(kind) && !edit_mask {
                return Some(Target { id, mask: false, keep_alpha: keep, new: None });
            }
            return fresh(self);
        }
        if cur.is_some() && (edit_mask || kind == "adjust" || kind == "fill") {
            return Some(Target { id, mask: true, keep_alpha: false, new: None });
        }
        if cur.is_some() && rx::paintable(kind) {
            return Some(Target { id, mask: false, keep_alpha: keep, new: None });
        }
        fresh(self)
    }

    /// Puts an op on the target (making its layer first when it's new), as one step or the start of a drag.
    fn add_op(&mut self, t: &Target, op: Value, done: bool) {
        let (id, mask, new) = (t.id.clone(), t.mask, t.new.clone());
        let active = self.rt.active.clone();
        if new.is_some() {
            self.rt.active = Some(id.clone());
        }
        self.change(
            move |s| {
                if let Some(l) = new {
                    Self::put_layer(s, active.as_deref(), l);
                }
                if let Some(l) = Self::layer_by(s, &id) {
                    l["hidden"] = json!(false);
                    if mask {
                        if !l["mask"].is_object() {
                            l["mask"] = json!({ "base": 1, "ops": [] });
                        }
                        if !l["mask"]["ops"].is_array() {
                            l["mask"]["ops"] = json!([]);
                        }
                        l["mask"]["ops"].as_array_mut().unwrap().push(op);
                    } else {
                        if !l["ops"].is_array() {
                            l["ops"] = json!([]);
                        }
                        l["ops"].as_array_mut().unwrap().push(op);
                    }
                }
            },
            done,
        );
    }

    fn edit_op(&mut self, layer: &str, mask: bool, op: &str, f: impl FnOnce(&mut Value), done: bool) {
        let (layer, op) = (layer.to_string(), op.to_string());
        self.change(
            move |s| {
                let Some(l) = Self::layer_by(s, &layer) else { return };
                let ops = if mask { &mut l["mask"]["ops"] } else { &mut l["ops"] };
                if let Some(o) = ops.as_array_mut().and_then(|a| a.iter_mut().find(|o| o["id"].as_str() == Some(&op))) {
                    f(o);
                }
            },
            done,
        );
    }

    fn remove_op(&mut self, layer: &str, mask: bool, op: &str, done: bool) {
        let (layer, op) = (layer.to_string(), op.to_string());
        self.change(
            move |s| {
                let Some(l) = Self::layer_by(s, &layer) else { return };
                let ops = if mask { &mut l["mask"]["ops"] } else { &mut l["ops"] };
                if let Some(a) = ops.as_array_mut() {
                    a.retain(|o| o["id"].as_str() != Some(&op));
                }
            },
            done,
        );
    }

    fn sel_clip(&self) -> Option<Value> {
        self.rt.selection.clone()
    }

    // --- commands ---

    fn fill_with(&mut self, color: [f64; 3]) {
        let Some(t) = self.paint_target("brush") else { return };
        let id = self.mk.new_id();
        let mut op = json!({ "id": id, "t": "fill", "color": if t.mask { grey(color) } else { color }, "opacity": 100 });
        if t.keep_alpha {
            op["keepAlpha"] = json!(true);
        }
        if let Some(c) = self.sel_clip() {
            op["clip"] = c;
        }
        self.add_op(&t, op, true);
    }

    fn clear_selected(&mut self) {
        let Some(sel) = self.sel_clip() else { return };
        let Some(t) = self.paint_target("eraser") else { return };
        let id = self.mk.new_id();
        let op = if t.mask {
            json!({ "id": id, "t": "fill", "color": grey(self.rt.bg), "opacity": 100, "clip": sel })
        } else {
            json!({ "id": id, "t": "clear", "clip": sel })
        };
        self.add_op(&t, op, true);
    }

    pub(super) fn add_pixel_layer(&mut self) {
        let l = self.new_layer_value(None, "pixel", json!({}));
        self.insert_layer(l);
    }

    fn add_adjustment(&mut self, t: &str) {
        let name = rx::next_name(self.layers(), adj_label(t));
        let mid = self.mk.new_id();
        let mask = mask_from(self.rt.selection.as_ref(), false, mid);
        let l = self.new_layer_value(Some(name), "adjust", json!({ "adj": new_adjustment(t), "mask": mask }));
        self.insert_layer(l);
    }

    #[cfg(test)]
    pub(super) fn test_add_adjustment(&mut self, t: &str) {
        self.add_adjustment(t);
        let id = self.rt.active.clone().unwrap_or_default();
        self.change_layer(&id, |l| l["adj"]["hue"] = json!(120), true);
    }

    // For the menus (rtmenu.rs).
    pub(super) fn change_layer_pub(&mut self, id: &str, f: impl FnOnce(&mut Value), done: bool) {
        self.change_layer(id, f, done);
    }
    pub(super) fn cur_layer_pub(&self) -> Option<&Value> {
        self.cur_layer()
    }
    pub(super) fn layers_pub(&self) -> &[Value] {
        self.layers()
    }
    pub(super) fn photo_copy_pub(&mut self) -> String {
        self.photo_copy();
        self.rt.active.clone().unwrap_or_default()
    }
    pub(super) fn fill_pub(&mut self, fg: bool) {
        self.fill_with(if fg { self.rt.fg } else { self.rt.bg });
    }
    pub(super) fn add_adjustment_pub(&mut self, t: &str) {
        self.add_adjustment(t);
    }

    fn photo_copy(&mut self) {
        let l = self.new_layer_value(Some("Photo copy".into()), "photo", json!({}));
        self.insert_layer(l);
    }

    fn add_group(&mut self) {
        let name = rx::next_name(self.layers(), "Group");
        let l = self.new_layer_value(Some(name), "group", json!({}));
        self.insert_layer(l);
    }

    fn duplicate(&mut self, id: &str) {
        let Some(l) = self.layers().iter().find(|l| l["id"].as_str() == Some(id)).cloned() else { return };
        let kids: Vec<Value> = rx::in_group(self.layers(), id).into_iter().cloned().collect();
        let nid = self.mk.new_id();
        let mut copy = copy_layer(&l, nid.clone(), || self.mk.new_id());
        copy["name"] = json!(format!("{} copy", l["name"].as_str().unwrap_or("Layer")));
        let mut ids: HashMap<String, String> = HashMap::from([(id.to_string(), nid.clone())]);
        let mut copies = Vec::new();
        for k in &kids {
            let kid = self.mk.new_id();
            ids.insert(k["id"].as_str().unwrap_or("").into(), kid.clone());
            copies.push(copy_layer(k, kid, || self.mk.new_id()));
        }
        for c in copies.iter_mut() {
            if let Some(p) = c["parent"].as_str().and_then(|p| ids.get(p)) {
                c["parent"] = json!(p);
            }
        }
        let at = id.to_string();
        self.change(
            move |s| {
                let i = s.layers.iter().position(|x| x["id"].as_str() == Some(&at)).map_or(s.layers.len(), |i| i + 1);
                for (j, c) in copies.into_iter().chain(std::iter::once(copy)).enumerate() {
                    s.layers.insert(i + j, c);
                }
            },
            true,
        );
        self.rt.active = Some(nid);
    }

    fn remove_layer(&mut self, id: &str) {
        let layers = self.layers().to_vec();
        let mut gone: Vec<String> = vec![id.to_string()];
        gone.extend(rx::in_group(&layers, id).iter().filter_map(|l| l["id"].as_str().map(String::from)));
        let i = layers.iter().position(|l| l["id"].as_str() == Some(id)).unwrap_or(0);
        let g = gone.clone();
        self.change(move |s| s.layers.retain(|l| !g.iter().any(|x| l["id"].as_str() == Some(x))), true);
        if self.rt.active.as_ref().is_some_and(|a| gone.contains(a)) {
            let below = layers[..i].iter().rev().find(|l| !gone.iter().any(|x| l["id"].as_str() == Some(x)));
            self.rt.active = below.or_else(|| self.layers().last()).and_then(|l| l["id"].as_str()).map(String::from);
            self.rt.edit_mask = false;
        }
    }

    fn arrange_layer(&mut self, id: &str, how: &str) {
        let next = arrange(self.layers(), id, how);
        self.change(move |s| s.layers = next, true);
    }

    fn group_layer(&mut self, id: &str) {
        let name = rx::next_name(self.layers(), "Group");
        let gid = self.mk.new_id();
        let parent = self.layers().iter().find(|l| l["id"].as_str() == Some(id)).and_then(|l| l["parent"].as_str()).map(String::from);
        let mut g = rx::new_layer(self.layers(), gid.clone(), Some(name), "group", json!({}));
        if let Some(p) = &parent {
            g["parent"] = json!(p);
        }
        let (id, gid2) = (id.to_string(), gid.clone());
        self.change(
            move |s| {
                if let Some(i) = s.layers.iter().position(|l| l["id"].as_str() == Some(&id)) {
                    s.layers[i]["parent"] = json!(gid2);
                    s.layers.insert(i + 1, g);
                }
            },
            true,
        );
        self.rt.active = Some(gid);
    }

    fn ungroup(&mut self, id: &str) {
        let parent = self.layers().iter().find(|l| l["id"].as_str() == Some(id)).map(|l| l["parent"].clone()).unwrap_or(Value::Null);
        let first = self.layers().iter().find(|l| l["parent"].as_str() == Some(id)).and_then(|l| l["id"].as_str()).map(String::from);
        let id = id.to_string();
        self.change(
            move |s| {
                s.layers.retain(|l| l["id"].as_str() != Some(&id));
                for l in s.layers.iter_mut() {
                    if l["parent"].as_str() == Some(&id) {
                        if parent.is_null() {
                            l.as_object_mut().map(|o| o.remove("parent"));
                        } else {
                            l["parent"] = parent.clone();
                        }
                    }
                }
            },
            true,
        );
        self.rt.active = first;
    }

    /// Layer Via Copy (Ctrl+J): the active layer again, showing just the selection when there is one.
    fn layer_via_copy(&mut self) {
        let Some(cur) = self.cur_layer().cloned() else {
            self.photo_copy();
            return;
        };
        let id = cur["id"].as_str().unwrap_or("").to_string();
        match self.rt.selection.clone() {
            None => self.duplicate(&id),
            Some(sel) if rx::kind_of(&cur) != "group" => {
                let nid = self.mk.new_id();
                let mut c = copy_layer(&cur, nid, || self.mk.new_id());
                c["name"] = json!(format!("{} copy", cur["name"].as_str().unwrap_or("Layer")));
                let mid = self.mk.new_id();
                c["mask"] = mask_from(Some(&sel), false, mid);
                self.insert_layer(c);
            }
            _ => {}
        }
    }

    fn add_mask(&mut self, id: &str, hide: bool) {
        let mid = self.mk.new_id();
        let m = mask_from(self.rt.selection.as_ref(), hide, mid);
        self.change_layer(id, move |l| l["mask"] = m, true);
        self.rt.edit_mask = true;
    }

    fn invert_mask(&mut self, id: &str) {
        let nid = self.mk.new_id();
        self.change_layer(
            id,
            move |l| {
                if !l["mask"].is_object() {
                    return;
                }
                let base = rx::num(&l["mask"], "base", 1.0);
                l["mask"]["base"] = json!(1.0 - base);
                if let Some(ops) = l["mask"]["ops"].as_array_mut() {
                    for op in ops.iter_mut() {
                        match op["t"].as_str() {
                            Some("clear") => {
                                op["id"] = json!(nid.clone());
                                op["t"] = json!("fill");
                                op["color"] = json!([1, 1, 1]);
                            }
                            Some("gradient") => {
                                for k in ["c0", "c1"] {
                                    let c = &op[k];
                                    op[k] = json!([1.0 - c[0].as_f64().unwrap_or(0.0), 1.0 - c[1].as_f64().unwrap_or(0.0), 1.0 - c[2].as_f64().unwrap_or(0.0), c[3].as_f64().unwrap_or(1.0)]);
                                }
                            }
                            _ if op["color"].is_array() => {
                                let c = nums3(&op["color"]);
                                op["color"] = json!([1.0 - c[0], 1.0 - c[1], 1.0 - c[2]]);
                            }
                            _ => {}
                        }
                    }
                }
            },
            true,
        );
    }

    fn select_all(&mut self) {
        self.rt.set_selection(Some(json!({ "shapes": [{ "kind": "rect", "mode": "add", "x0": 0, "y0": 0, "x1": 1, "y1": 1 }], "invert": false, "feather": 0 })));
    }

    fn combine(&mut self, next: Value, mode: &str) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let out = rx::combine_selection(self.rt.selection.as_ref(), next, mode, ow, oh);
        self.rt.set_selection(out);
    }

    /// The selection as a w x h picture.
    fn sel_px(&self, w: u32, h: u32) -> Option<Vec<u8>> {
        self.rt.selection.as_ref().map(|s| rx::selection_alpha(s, w, h, self.rt.ow, self.rt.oh))
    }

    /// The tools that go by the picture's colours (rtselect.rs), once the picture has come.
    fn select_by_colour(&mut self, want: Want, w: u32, h: u32, px: &[u8]) {
        use super::rtselect as sel;
        let (wu, hu) = (w as usize, h as usize);
        let (wf, hf) = (w as f64, h as f64);
        let at = |f: &[f64; 2]| ((f[0] * wf).floor() as i64, (f[1] * hf).floor() as i64);
        let (tol, contiguous) = (self.rt.tol, self.rt.contiguous);
        match want {
            Want::Wand { f, mode } => {
                let v = sel::color_select(px, wu, hu, &[at(&f)], tol, contiguous);
                self.combine_px(&v, w, h, &mode);
            }
            Want::Quick { pts, size, mode } => {
                let r = (size * wf.max(hf)).max(1.0);
                let step = (r / 3.0).max(1.0);
                let n = (r / step).floor() as i32;
                let mut seeds = Vec::new();
                for p in &pts {
                    for (dy, dx) in (-n..=n).flat_map(|y| (-n..=n).map(move |x| (y as f64 * step, x as f64 * step))) {
                        if dx * dx + dy * dy <= r * r {
                            seeds.push(((p[0] * wf + dx).floor() as i64, (p[1] * hf + dy).floor() as i64));
                        }
                    }
                }
                let v = sel::color_select(px, wu, hu, &seeds, 22.0, true);
                self.combine_px(&v, w, h, &mode);
            }
            Want::Grow { contiguous } => {
                let Some(v) = self.sel_px(w, h) else { return };
                let on: Vec<usize> = (0..v.len()).filter(|&i| v[i] >= 128).collect();
                let step = (on.len() / 400).max(1);
                let seeds: Vec<(i64, i64)> = on.iter().step_by(step).map(|&i| ((i % wu) as i64, (i / wu) as i64)).collect();
                let mut out = sel::color_select(px, wu, hu, &seeds, tol, contiguous);
                out.iter_mut().zip(&v).for_each(|(o, x)| *o = (*o).max(*x));
                self.combine_px(&out, w, h, "new");
            }
            Want::Range { range } => {
                let v = sel::color_range(px, range, self.rt.fg.map(|c| c * 255.0), 40.0);
                self.combine_px(&v, w, h, "new");
            }
            Want::Bucket { f } => {
                let mut v = sel::color_select(px, wu, hu, &[at(&f)], tol, contiguous);
                if let Some(s) = self.sel_px(w, h) {
                    v.iter_mut().zip(&s).for_each(|(o, x)| *o = (*o).min(*x));
                }
                let Some(clip) = rx::bitmap_selection(&v, w, h) else { return };
                let Some(t) = self.paint_target("bucket") else { return };
                let id = self.mk.new_id();
                let opacity = self.rt.opts.get("bucket").and_then(|o| o.opacity).unwrap_or(100.0);
                let mut op = json!({ "id": id, "t": "fill", "color": if t.mask { grey(self.rt.fg) } else { self.rt.fg }, "opacity": opacity, "clip": clip });
                if t.keep_alpha {
                    op["keepAlpha"] = json!(true);
                }
                self.add_op(&t, op, true);
            }
            _ => {}
        }
    }

    fn combine_px(&mut self, v: &[u8], w: u32, h: u32, mode: &str) {
        match rx::bitmap_selection(v, w, h) {
            Some(s) => self.combine(s, mode),
            None if matches!(mode, "new" | "and") => {
                self.rt.set_selection(None);
                self.rt.say("Nothing in the picture matches");
            }
            None => {}
        }
    }

    pub(super) fn select_range(&mut self, range: &'static str) {
        self.ask_picture(true, 2048, Want::Range { range });
    }

    pub(super) fn grow_selection(&mut self, contiguous: bool) {
        self.ask_picture(true, 2048, Want::Grow { contiguous });
    }

    /// Select > Modify: "expand", "contract", "border", "smooth" or "feather", by the menu's px.
    pub(super) fn modify_selection(&mut self, how: &str) {
        let (px, l) = (self.rt.modify_px, self.rt.long());
        let Some(mut s) = self.rt.selection.clone() else { return };
        if how == "feather" {
            s["feather"] = json!(rx::num(&s, "feather", 0.0) + px / l);
            self.rt.set_selection(Some(s));
            return;
        }
        let k = 2048.0 / l;
        let (w, h) = (((self.rt.ow * k).round() as u32).max(8), ((self.rt.oh * k).round() as u32).max(8));
        let Some(v) = self.sel_px(w, h) else { return };
        let out = super::rtselect::modify(&v, w as usize, h as usize, how, px * k);
        self.combine_px(&out, w, h, "new");
    }

    // --- copy and paste -------------------------------------------------------------------

    /// Ctrl+C / Ctrl+X: the active layer (just the selected part of it when
    /// there's a selection), or the photo itself when no layer is picked. It can
    /// be pasted into another document.
    pub(super) fn rt_copy(&mut self, ctx: &egui::Context, cut: bool) {
        // So Ctrl+V pastes this layer, not a picture copied somewhere else before.
        ctx.copy_text("Flightroom layer".into());
        let Some(l) = self.cur_layer().cloned().filter(|l| rx::kind_of(l) != "photo" || cut) else {
            self.ask_picture(false, 4096, Want::Copy);
            return;
        };
        let id = l["id"].as_str().unwrap_or("").to_string();
        let name = l["name"].as_str().unwrap_or("Layer").to_string();
        if rx::kind_of(&l) == "group" {
            self.rt.say("Pick a layer in the group to copy it");
            return;
        }
        if cut && (rx::truthy(&l["lock"], "all") || rx::truthy(&l["lock"], "pixels")) {
            self.rt.say(format!("{name} is locked"));
            return;
        }
        let mut c = l.clone();
        // A Photoshop document's own picture: kept on its own, so it works in other documents.
        if let Some(src) = l["image"]["src"].as_str().filter(|s| s.starts_with("psd:")) {
            if let Some(k) = flightroom_engine::raster::picture_rgba(src).and_then(|(w, h, px)| super::place::keep_rgba(w, h, &px).ok()) {
                c["image"]["src"] = json!(k);
            }
        }
        if let Some(sel) = self.sel_clip() {
            let nid = self.mk.new_id();
            c["mask"] = mask_from(Some(&sel), false, nid);
        }
        self.rt.clip = Some((c, self.rt.ow, self.rt.oh));
        if !cut {
            self.rt.say(format!("{name} copied"));
        } else if self.rt.selection.is_some() && rx::paintable(rx::kind_of(&l)) {
            self.rt.edit_mask = false;
            self.clear_selected();
        } else {
            self.remove_layer(&id);
        }
    }

    fn copied_photo(&mut self, w: u32, h: u32, px: &[u8]) {
        // Just the selected part, cut out with its soft edges, as Photoshop copies pixels.
        let made = match self.sel_px(w, h) {
            None => {
                let rgb: Vec<u8> = px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
                super::place::keep_rgb(w, h, &rgb).map(|src| (src, [0, 0, w, h]))
            }
            Some(a) => match cut_out(px, &a, w as usize) {
                None => {
                    self.rt.say("Nothing is selected");
                    return;
                }
                Some((b, out)) => super::place::keep_rgba(b[2] - b[0], b[3] - b[1], &out).map(|src| (src, b)),
            },
        };
        let (src, b) = match made {
            Ok(m) => m,
            Err(e) => {
                self.rt.say(format!("Couldn't copy the photo: {e}"));
                return;
            }
        };
        let (fw, fh) = (w as f64, h as f64);
        let id = self.mk.new_id();
        let image = json!({ "src": src, "w": b[2] - b[0], "h": b[3] - b[1], "x0": b[0] as f64 / fw, "y0": b[1] as f64 / fh, "x1": b[2] as f64 / fw, "y1": b[3] as f64 / fh });
        let l = rx::new_layer(&[], id, Some("Copied photo".into()), "image", json!({ "image": image }));
        self.rt.clip = Some((l, self.rt.ow, self.rt.oh));
        self.rt.say(crate::native::t("The photo is copied: Ctrl+V pastes it as a layer, here or in another document"));
    }

    /// Ctrl+V: the layer copied last, above the active one.
    pub(super) fn rt_paste(&mut self) {
        let Some((l, cw, ch)) = self.rt.clip.clone() else {
            self.rt.say("Nothing to paste");
            return;
        };
        if self.open.is_none() {
            return;
        }
        if self.rt.xform.is_some() {
            self.commit_transform();
        }
        let nid = self.mk.new_id();
        let mut c = copy_layer(&l, nid, || self.mk.new_id());
        if let Some(o) = c.as_object_mut() {
            o.remove("parent");
        }
        if let Some(p) = self.cur_layer().and_then(|c| c["parent"].as_str()) {
            c["parent"] = json!(p);
        }
        // Another document of another shape: a picture keeps its proportions
        // (its mask was cut for the old shape, so then only the picture comes).
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        if c["image"].is_object() && ((ow / oh) / (cw / ch) - 1.0).abs() > 0.01 {
            c["image"] = refit(&c["image"], cw, ch, ow, oh);
            if let Some(o) = c.as_object_mut() {
                if o.remove("mask").is_some() {
                    self.rt.toast = Some("Pasted the whole picture: this document has another shape, so the selection didn't carry over".into());
                }
            }
        }
        self.insert_layer(c);
    }

    fn ask_picture(&mut self, layers: bool, edge: u32, want: Want) {
        let Some(o) = &self.open else { return };
        let (id, s) = (o.id.clone(), Box::new(o.s.clone()));
        if let Some(e) = &self.engine {
            e.send(super::engine::Job::Picture { id, s, edge, layers, want });
        }
    }

    /// A picture the Retouch tools asked for has come.
    pub(super) fn rt_picture(&mut self, id: String, pic: Option<(u32, u32, Vec<u8>)>, want: Want) {
        if self.open.as_ref().map(|o| &o.id) != Some(&id) {
            return;
        }
        match want {
            Want::Spot { layer, mask, mut op } => {
                self.rt.waiting = false;
                let (dx, dy) = match &pic {
                    Some((w, h, px)) => rx::find_spot_source(&op, px, *w, *h),
                    None => (rx::n0(&op, "size") * 3.0, 0.0),
                };
                op["t"] = json!("heal");
                op["dx"] = json!(dx);
                op["dy"] = json!(dy);
                let t = Target { id: layer, mask, keep_alpha: false, new: None };
                self.add_op(&t, op, true);
            }
            Want::Dropper { x, y, bg } => {
                let Some((w, h, px)) = pic else { return };
                let (xi, yi) = (((x * w as f64) as u32).min(w - 1), ((y * h as f64) as u32).min(h - 1));
                let i = ((yi * w + xi) * 4) as usize;
                let c = [px[i] as f64 / 255.0, px[i + 1] as f64 / 255.0, px[i + 2] as f64 / 255.0];
                if bg {
                    self.rt.bg = c;
                } else {
                    self.rt.fg = c;
                }
            }
            Want::Wand { .. } | Want::Quick { .. } | Want::Bucket { .. } | Want::Grow { .. } | Want::Range { .. } => {
                if let Some((w, h, px)) = pic {
                    self.select_by_colour(want, w, h, &px);
                }
            }
            Want::Copy => {
                if let Some((w, h, px)) = pic {
                    self.copied_photo(w, h, &px);
                }
            }
        }
    }

    // --- keys -----------------------------------------------------------------------------

    /// Photoshop's keys in Retouch. Returns true when the key was Retouch's.
    pub(super) fn rt_key(&mut self, key: Key, m: egui::Modifiers) -> bool {
        let ctrl = m.command;
        if self.rt.xform.is_some() {
            match key {
                Key::Enter => {
                    self.commit_transform();
                    return true;
                }
                Key::Escape => {
                    self.cancel_transform();
                    return true;
                }
                _ => {}
            }
        }
        if key == Key::T && ctrl {
            if self.rt.xform.is_none() {
                self.start_transform();
            }
            return true;
        }
        if self.rt.poly.is_some() {
            match key {
                Key::Escape => {
                    self.rt.poly = None;
                    return true;
                }
                Key::Enter => {
                    self.close_poly();
                    return true;
                }
                Key::Backspace | Key::Delete => {
                    if let Some((p, _)) = &mut self.rt.poly {
                        p.pop();
                        if p.is_empty() {
                            self.rt.poly = None;
                        }
                    }
                    return true;
                }
                _ => {}
            }
        }
        let cur = self.rt.active.clone();
        match key {
            Key::A if ctrl => self.select_all(),
            Key::D if ctrl && m.shift => {
                if let Some(s) = self.rt.last_sel.clone() {
                    self.rt.selection = Some(s);
                }
            }
            Key::D if ctrl => self.rt.set_selection(None),
            Key::I if ctrl && m.shift => {
                if let Some(s) = &mut self.rt.selection {
                    s["invert"] = json!(!rx::truthy(s, "invert"));
                }
            }
            Key::I if ctrl => {
                if let Some(c) = cur.filter(|_| self.cur_layer().is_some_and(|l| l["mask"].is_object())) {
                    self.invert_mask(&c);
                }
            }
            Key::J if ctrl => self.layer_via_copy(),
            Key::N if ctrl && m.shift => self.add_pixel_layer(),
            Key::G if ctrl && m.shift => {
                if let Some(c) = cur.filter(|_| self.cur_layer().is_some_and(|l| rx::kind_of(l) == "group")) {
                    self.ungroup(&c);
                }
            }
            Key::G if ctrl => {
                if let Some(c) = cur {
                    self.group_layer(&c);
                }
            }
            Key::CloseBracket if ctrl => {
                if let Some(c) = cur {
                    self.arrange_layer(&c, if m.shift { "top" } else { "up" });
                }
            }
            Key::OpenBracket if ctrl => {
                if let Some(c) = cur {
                    self.arrange_layer(&c, if m.shift { "bottom" } else { "down" });
                }
            }
            Key::Backspace if m.alt => self.fill_with(self.rt.fg),
            Key::Backspace if ctrl => self.fill_with(self.rt.bg),
            _ if ctrl || m.alt => return false,
            Key::Delete | Key::Backspace if self.rt.selection.is_some() => self.clear_selected(),
            Key::Escape if self.rt.selection.is_some() => self.rt.set_selection(None),
            Key::OpenBracket | Key::CloseBracket => {
                let up = key == Key::CloseBracket;
                if let Some(o) = self.rt.opts.get_mut(self.rt.tool) {
                    if m.shift {
                        o.hard = (o.hard + if up { 25.0 } else { -25.0 }).clamp(0.0, 100.0);
                    } else {
                        o.size = (o.size * if up { 1.2 } else { 1.0 / 1.2 }).clamp(0.0002, 0.3);
                    }
                }
            }
            Key::X => std::mem::swap(&mut self.rt.fg, &mut self.rt.bg),
            Key::D => {
                self.rt.fg = [0.0; 3];
                self.rt.bg = [1.0; 3];
            }
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown if self.rt.tool == "move" || SELECTORS.contains(&self.rt.tool) => {
                let s = if m.shift { 10.0 } else { 1.0 };
                let (dx, dy) = match key {
                    Key::ArrowLeft => (-s, 0.0),
                    Key::ArrowRight => (s, 0.0),
                    Key::ArrowUp => (0.0, -s),
                    _ => (0.0, s),
                };
                let (ow, oh, l) = (self.rt.ow, self.rt.oh, self.rt.long());
                if self.rt.tool == "move" {
                    if let Some(c) = cur {
                        self.change_layer(
                            &c,
                            move |x| {
                                let tf = rx::tf_mul(&[1.0, 0.0, dx / l, 0.0, 1.0, dy / l], &rx::tf_of(&x["tf"]).unwrap_or(rx::IDENT));
                                x["tf"] = json!(tf);
                            },
                            true,
                        );
                    }
                } else if let Some(s) = &self.rt.selection {
                    self.rt.selection = Some(rx::move_selection(s, dx / ow, dy / oh, ow, oh));
                }
            }
            k => {
                let n = match k {
                    Key::Num0 => Some(100.0),
                    Key::Num1 => Some(10.0),
                    Key::Num2 => Some(20.0),
                    Key::Num3 => Some(30.0),
                    Key::Num4 => Some(40.0),
                    Key::Num5 => Some(50.0),
                    Key::Num6 => Some(60.0),
                    Key::Num7 => Some(70.0),
                    Key::Num8 => Some(80.0),
                    Key::Num9 => Some(90.0),
                    _ => None,
                };
                if let Some(n) = n {
                    if let Some(o) = self.rt.opts.get_mut(self.rt.tool).filter(|o| o.opacity.is_some()) {
                        o.opacity = Some(n);
                    }
                    return true;
                }
                let name = k.name();
                let Some(gi) = TOOL_GROUPS.iter().position(|g| g[0].3 == name) else {
                    return false;
                };
                let g = TOOL_GROUPS[gi];
                let in_group = tool_def(self.rt.tool).is_some_and(|(x, _)| x == gi);
                let next = if m.shift && in_group {
                    let i = g.iter().position(|t| t.0 == self.rt.tool).unwrap_or(0);
                    g[(i + 1) % g.len()].0
                } else {
                    self.rt.group_tool.get(&gi).copied().unwrap_or(g[0].0)
                };
                self.rt.set_tool(next);
            }
        }
        true
    }

    fn close_poly(&mut self) {
        if let Some((pts, mode)) = self.rt.poly.take() {
            if pts.len() >= 3 {
                let f = self.rt.feather;
                self.combine(json!({ "shapes": [{ "kind": "poly", "mode": "add", "pts": pts }], "invert": false, "feather": f }), &mode);
            }
        }
    }

    // --- the photo ----------------------------------------------------------------------------

    /// What the tool does with the pointer on the photo, and what's drawn over it.
    /// Returns false when the stage's own zoom and pan should have the pointer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn rt_stage(&mut self, ui: &Ui, resp: &egui::Response, ow: f64, oh: f64, to_screen: &dyn Fn(f64, f64) -> Pos2, from_screen: &dyn Fn(Pos2) -> (f64, f64)) -> bool {
        self.rt.ow = ow;
        self.rt.oh = oh;
        let k = to_screen(0.0, 0.0).distance(to_screen(1.0 / ow, 0.0)) as f64; // screen points per photo px
        let (pressed, down, released, pos, mods, space) = ui.input(|i| {
            (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.interact_pos().or(i.pointer.hover_pos()), i.modifiers, i.key_down(Key::Space))
        });
        let hover = pos.filter(|p| resp.rect.contains(*p));
        let tool = self.rt.tool;
        let panning = space || tool == "hand" || tool == "zoom";
        // A photo dragged from the filmstrip: placed where it's let go.
        if resp.dnd_hover_payload::<super::place::StripDrag>().is_some() {
            let a = to_screen(0.0, 0.0);
            let b = to_screen(1.0, 1.0);
            ui.painter().rect_stroke(egui::Rect::from_two_pos(a, b), CornerRadius::ZERO, Stroke::new(2.0, ACCENT), egui::StrokeKind::Outside);
        }
        if let Some(d) = super::place::StripDrag::dropped(&resp) {
            if let Some(p) = pos {
                let (u, v) = from_screen(p);
                self.place_from_strip(d.0, super::place::Drop::At([u, v]), ui.ctx());
            }
            return true;
        }
        let left = self.placing_left();
        if left > 0 {
            let t = if left == 1 { "Placing the picture…".to_string() } else { format!("Placing {left} pictures…") };
            let at = egui::pos2(resp.rect.center().x, resp.rect.top() + 18.0);
            let g = ui.painter().layout_no_wrap(t, FontId::proportional(12.0), TEXT);
            let r = egui::Rect::from_center_size(at, g.size() + egui::vec2(20.0, 10.0));
            ui.painter().rect_filled(r, CornerRadius::same(R), BG2);
            ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }

        self.rt.k = k;
        if panning && self.rt.drag.is_none() {
            if space && resp.dragged() {
                self.rt.space = Some(true);
            }
            return false;
        }
        if BRUSHES.contains(&tool) || matches!(tool, "redeye" | "quick") {
            if hover.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        } else if hover.is_some() {
            ui.ctx().set_cursor_icon(match tool {
                "move" => egui::CursorIcon::Move,
                _ => egui::CursorIcon::Crosshair,
            });
        }
        if self.rt.waiting {
            return true;
        }
        let Some(p) = pos else { return true };
        let (fx, fy) = from_screen(p);
        if pressed && hover.is_some() && self.rt.drag.is_none() {
            self.rt_down(p, [fx, fy], mods, resp.double_clicked());
        } else if down && self.rt.drag.is_some() {
            self.rt_move(p, [fx, fy], mods, k);
        }
        if released && self.rt.drag.is_some() {
            self.rt_up(p, [fx, fy], k);
        }
        if resp.double_clicked() && tool == "polygon" {
            self.close_poly();
        }
        if self.rt.drag.is_some() || self.rt.poly.is_some() {
            ui.ctx().request_repaint();
        }
        true
    }

    fn sel_mode(&self, m: egui::Modifiers) -> String {
        if m.shift && m.alt {
            "and"
        } else if m.shift {
            "add"
        } else if m.alt {
            "sub"
        } else {
            self.rt.sel_mode
        }
        .to_string()
    }

    fn rt_down(&mut self, at: Pos2, f: [f64; 2], m: egui::Modifiers, _dbl: bool) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let tool = self.rt.tool;
        if self.rt.typing.is_some() {
            self.finish_typing();
            return;
        }
        if self.rt.xform.is_some() {
            self.xform_down(at, f);
            return;
        }
        let inside = self.rt.selection.as_ref().is_some_and(|s| rx::in_selection(s, f[0], f[1], ow, oh));
        match tool {
            "type" => self.type_down(f),
            t if shape_kind(t).is_some() => self.rt.drag = Some(Drag::Box { start: f, at, end: f, mode: String::new(), alt: m.alt }),
            "wand" => {
                let mode = self.sel_mode(m);
                self.ask_picture(true, 2048, Want::Wand { f, mode });
            }
            "bucket" => self.ask_picture(true, 2048, Want::Bucket { f }),
            "quick" => {
                // Photoshop's Quick Selection adds on once there's a selection.
                let mode = self.sel_mode(m);
                let mode = if mode == "new" && self.rt.selection.is_some() { "add".into() } else { mode };
                self.rt.drag = Some(Drag::Quick { pts: vec![f], mode });
            }
            "dropper" => self.ask_picture(true, 2048, Want::Dropper { x: f[0], y: f[1], bg: m.alt }),
            "polygon" => {
                let mode = self.sel_mode(m);
                let vk = self.view_k().max(1e-6);
                match &mut self.rt.poly {
                    None => self.rt.poly = Some((vec![f], mode)),
                    Some((pts, _)) => {
                        let first = pts[0];
                        let near = {
                            let (a, b) = ((first[0] - f[0]) * ow, (first[1] - f[1]) * oh);
                            (a * a + b * b).sqrt() < 8.0 / vk
                        };
                        if pts.len() >= 3 && near {
                            self.close_poly();
                        } else {
                            pts.push(f);
                        }
                    }
                }
            }
            "move" => {
                let Some(l) = self.cur_layer().cloned() else {
                    self.rt.say("Pick a layer to move");
                    return;
                };
                let name = l["name"].as_str().unwrap_or("This layer").to_string();
                if rx::kind_of(&l) == "group" {
                    self.rt.say("Pick a layer in the group to move it");
                    return;
                }
                if rx::truthy(&l["lock"], "position") || rx::truthy(&l["lock"], "all") {
                    self.rt.say(format!("{name} is locked"));
                    return;
                }
                let m0 = rx::tf_px(&rx::tf_of(&l["tf"]).unwrap_or(rx::IDENT), ow, oh);
                self.rt.drag = Some(Drag::Move { id: l["id"].as_str().unwrap_or("").into(), p0: [f[0] * ow, f[1] * oh], m0, moved: false });
            }
            "marquee" | "ellipse" | "redeye" => {
                let mode = self.sel_mode(m);
                if tool != "redeye" && inside && mode == "new" {
                    self.rt.drag = Some(Drag::MoveSel { at: f });
                } else {
                    self.rt.drag = Some(Drag::Box { start: f, at, end: f, mode, alt: m.alt });
                }
            }
            "gradient" => self.rt.drag = Some(Drag::Gradient { start: f, end: f, target: None }),
            "lasso" | "patch" => {
                let mode = if tool == "patch" { "new".to_string() } else { self.sel_mode(m) };
                if inside && (tool == "patch" || mode == "new") {
                    self.rt.drag = Some(if tool == "patch" { Drag::Patch { from: f, to: f } } else { Drag::MoveSel { at: f } });
                } else {
                    self.rt.drag = Some(Drag::Lasso { pts: vec![f], mode, at });
                }
            }
            t if BRUSHES.contains(&t) => self.brush_down(at, f, m),
            _ => {}
        }
    }

    /// Screen points per photo px, from the last drawn view.
    fn view_k(&self) -> f64 {
        self.rt.k
    }

    fn brush_down(&mut self, at: Pos2, f: [f64; 2], m: egui::Modifiers) {
        let tool = self.rt.tool;
        let sourced = tool == "clone" || tool == "heal";
        if sourced && m.alt {
            self.rt.clone_src = Some((f, None));
            self.rt.say("Source set: now paint where it should go");
            return;
        }
        if sourced && self.rt.clone_src.is_none() {
            self.rt.say(crate::native::t("Alt+click the spot to copy from first"));
            return;
        }
        let Some(t) = self.paint_target(tool) else { return };
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let layer = t.new.clone().or_else(|| self.layers().iter().find(|l| l["id"].as_str() == Some(&t.id)).cloned()).unwrap_or(Value::Null);
        let pt = rx::to_layer(&layer, f[0], f[1], ow, oh);
        let o = self.rt.opt();
        let kind = op_of(tool);
        let id = self.mk.new_id();
        let mut op = json!({ "id": id, "t": kind, "size": o.size, "hard": o.hard, "opacity": o.opacity.unwrap_or(100.0), "flow": o.flow.unwrap_or(100.0), "pts": [pt] });
        if m.shift {
            if let Some(e) = self.rt.last_end {
                op["pts"] = json!([e, pt]);
            }
        }
        if tool == "pencil" {
            op["alias"] = json!(true);
        }
        if kind == "paint" {
            op["color"] = json!(if t.mask { grey(self.rt.fg) } else { self.rt.fg });
        }
        if kind == "erase" && t.mask {
            op["t"] = json!("paint");
            op["color"] = json!(grey(self.rt.bg));
        }
        if t.keep_alpha {
            op["keepAlpha"] = json!(true);
        }
        if let Some(s) = o.strength {
            op["strength"] = json!(s);
        }
        if let Some(r) = o.range {
            op["range"] = json!(r);
        }
        if o.protect == Some(true) {
            op["protect"] = json!(true);
        }
        if let Some(c) = self.sel_clip() {
            op["clip"] = c;
        }
        if sourced {
            let (src, off) = self.rt.clone_src.unwrap();
            let d = match off.filter(|_| self.rt.aligned) {
                Some(d) => d,
                None => [src[0] - f[0], src[1] - f[1]],
            };
            if self.rt.aligned && off.is_none() {
                self.rt.clone_src = Some((src, Some(d)));
            }
            op["dx"] = json!(d[0]);
            op["dy"] = json!(d[1]);
        }
        let spot = kind == "spot";
        if spot {
            // Shown as a see-through stroke until its source is found.
            op["t"] = json!("paint");
            op["color"] = json!([0.85, 0.25, 0.35]);
            op["opacity"] = json!(45);
            op["flow"] = json!(100);
        }
        let (lid, mask) = (t.id.clone(), t.mask);
        self.add_op(&t, op, false);
        self.rt.drag = Some(Drag::Stroke { layer: lid, mask, op: id, last: at, spot });
    }

    fn rt_move(&mut self, at: Pos2, f: [f64; 2], m: egui::Modifiers, _k: f64) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let Some(mut d) = self.rt.drag.take() else { return };
        match &mut d {
            Drag::Xf { h, m0, p0, c } => {
                let (h, m0, p0, c) = (*h, *m0, *p0, *c);
                self.xform_move(h, m0, p0, c, [f[0] * ow, f[1] * oh], m);
            }
            Drag::Stroke { layer, mask, op, last, .. } => {
                if at.distance(*last) >= 1.5 {
                    *last = at;
                    let lv = self.layers().iter().find(|l| l["id"].as_str() == Some(layer)).cloned().unwrap_or(Value::Null);
                    let pt = rx::to_layer(&lv, f[0], f[1], ow, oh);
                    let (layer, mask, op) = (layer.clone(), *mask, op.clone());
                    self.edit_op(&layer, mask, &op, move |o| o["pts"].as_array_mut().map_or((), |a| a.push(json!(pt))), false);
                }
            }
            Drag::Box { start, end, .. } => {
                *end = f;
                // Shift: square (or a circle).
                if m.shift && self.rt.tool != "line" && self.rt.tool != "redeye" {
                    let (w, h) = ((f[0] - start[0]) * ow, (f[1] - start[1]) * oh);
                    let s = w.abs().max(h.abs());
                    *end = [start[0] + w.signum() * s / ow, start[1] + h.signum() * s / oh];
                }
            }
            Drag::Lasso { pts, .. } | Drag::Quick { pts, .. } => pts.push(f),
            Drag::MoveSel { at: a } => {
                if let Some(s) = &self.rt.selection {
                    self.rt.selection = Some(rx::move_selection(s, f[0] - a[0], f[1] - a[1], ow, oh));
                }
                *a = f;
            }
            Drag::Patch { to, .. } => *to = f,
            Drag::Move { id, p0, m0, moved } => {
                let (mut dx, mut dy) = (f[0] * ow - p0[0], f[1] * oh - p0[1]);
                if m.shift {
                    if dx.abs() > dy.abs() {
                        dy = 0.0;
                    } else {
                        dx = 0.0;
                    }
                }
                let tf = rx::tf_units(&rx::tf_mul(&[1.0, 0.0, dx, 0.0, 1.0, dy], m0), ow, oh);
                *moved = true;
                let id = id.clone();
                self.change_layer(&id, move |l| l["tf"] = json!(tf), false);
            }
            Drag::Gradient { start, end, target } => {
                let mut e = f;
                if m.shift {
                    let (dx, dy) = ((e[0] - start[0]) * ow, (e[1] - start[1]) * oh);
                    let a = (dy.atan2(dx) / std::f64::consts::FRAC_PI_4).round() * std::f64::consts::FRAC_PI_4;
                    let r = dx.hypot(dy);
                    e = [start[0] + a.cos() * r / ow, start[1] + a.sin() * r / oh];
                }
                *end = e;
                let (s0, e0) = (*start, e);
                match target.clone() {
                    None => {
                        if let Some(t) = self.paint_target("gradient") {
                            let op = self.gradient_op(&t, s0, e0);
                            let oid = op["id"].as_str().unwrap_or("").to_string();
                            *target = Some((t.id.clone(), t.mask, oid));
                            self.add_op(&t, op, false);
                        }
                    }
                    Some((lid, mask, oid)) => {
                        let t = Target { id: lid.clone(), mask, keep_alpha: false, new: None };
                        let mut op = self.gradient_op(&t, s0, e0);
                        op["id"] = json!(oid);
                        self.edit_op(&lid, mask, &oid, move |o| *o = op, false);
                    }
                }
            }
        }
        self.rt.drag = Some(d);
    }

    fn gradient_op(&mut self, t: &Target, a: [f64; 2], b: [f64; 2]) -> Value {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let layer = t.new.clone().or_else(|| self.layers().iter().find(|l| l["id"].as_str() == Some(&t.id)).cloned()).unwrap_or(Value::Null);
        let (p0, p1) = (rx::to_layer(&layer, a[0], a[1], ow, oh), rx::to_layer(&layer, b[0], b[1], ow, oh));
        let (fg, bg) = (self.rt.fg, self.rt.bg);
        let (mut c0, mut c1) = match self.rt.grad_colors {
            "fgtrans" => ([fg[0], fg[1], fg[2], 1.0], [fg[0], fg[1], fg[2], 0.0]),
            "bw" => ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]),
            _ => ([fg[0], fg[1], fg[2], 1.0], [bg[0], bg[1], bg[2], 1.0]),
        };
        if t.mask {
            let g = |c: [f64; 4]| {
                let v = grey([c[0], c[1], c[2]]);
                [v[0], v[1], v[2], c[3]]
            };
            c0 = g(c0);
            c1 = g(c1);
        }
        if self.rt.grad_reverse {
            std::mem::swap(&mut c0, &mut c1);
        }
        let id = self.mk.new_id();
        let mut op = json!({ "id": id, "t": "gradient", "style": self.rt.grad_style, "x0": p0[0], "y0": p0[1], "x1": p1[0], "y1": p1[1], "c0": c0, "c1": c1, "opacity": self.rt.grad_opacity });
        if let Some(c) = self.sel_clip() {
            op["clip"] = c;
        }
        if t.keep_alpha {
            op["keepAlpha"] = json!(true);
        }
        op
    }

    fn rt_up(&mut self, at: Pos2, f: [f64; 2], k: f64) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let l = ow.max(oh);
        let Some(d) = self.rt.drag.take() else { return };
        let tiny = |p: Pos2| p.distance(at) < 3.0;
        let _ = k;
        match d {
            Drag::Xf { .. } => {}
            Drag::Stroke { layer, mask, op, spot, .. } => {
                let ops = self.layers().iter().find(|x| x["id"].as_str() == Some(&layer)).map(|x| if mask { x["mask"]["ops"].clone() } else { x["ops"].clone() });
                let made = ops.as_ref().and_then(|a| a.as_array()).and_then(|a| a.iter().find(|o| o["id"].as_str() == Some(&op))).cloned();
                if let Some(o) = &made {
                    self.rt.last_end = rx::pts(o).last().copied();
                }
                if spot {
                    if let Some(mut o) = made {
                        self.remove_op(&layer, mask, &op, false);
                        o["t"] = json!("spot");
                        let size = self.rt.opts.get("spot").map_or(0.008, |x| x.size);
                        o["opacity"] = json!(100);
                        o["size"] = json!(size);
                        if let Some(m) = o.as_object_mut() {
                            m.remove("color");
                        }
                        self.rt.waiting = true;
                        self.ask_picture(false, 1024, Want::Spot { layer, mask, op: o });
                        return;
                    }
                }
                self.change(|_| {}, true);
            }
            Drag::Box { start, at: a0, end, mode, alt } => {
                let tool = self.rt.tool;
                let small = tiny(a0);
                // Alt: drawn from the middle.
                let (x0, y0) = if alt { (2.0 * start[0] - end[0], 2.0 * start[1] - end[1]) } else { (start[0], start[1]) };
                let shape = json!({ "mode": "add", "x0": x0, "y0": y0, "x1": end[0], "y1": end[1] });
                if tool == "redeye" {
                    let r = self.rt.opts.get("redeye").map_or(0.012, |o| o.size) * l;
                    let sel = if small {
                        json!({ "shapes": [{ "kind": "ellipse", "mode": "add", "x0": start[0] - r / ow, "y0": start[1] - r / oh, "x1": start[0] + r / ow, "y1": start[1] + r / oh }], "invert": false, "feather": 0 })
                    } else {
                        let mut s = shape.clone();
                        s["kind"] = json!("ellipse");
                        json!({ "shapes": [s], "invert": false, "feather": 0 })
                    };
                    if let Some(t) = self.paint_target("redeye") {
                        let id = self.mk.new_id();
                        let st = self.rt.opts.get("redeye").and_then(|o| o.strength).unwrap_or(50.0);
                        self.add_op(&t, json!({ "id": id, "t": "redeye", "clip": sel, "strength": st }), true);
                    }
                    return;
                }
                if let Some(kind) = shape_kind(tool) {
                    if !small {
                        let (x0, y0) = if alt && kind != "line" { (2.0 * start[0] - end[0], 2.0 * start[1] - end[1]) } else { (start[0], start[1]) };
                        self.add_shape(kind, [x0, y0, end[0], end[1]]);
                    }
                    return;
                }
                if small {
                    if mode == "new" {
                        self.rt.set_selection(None);
                    }
                    return;
                }
                let mut s = shape;
                s["kind"] = json!(if tool == "ellipse" { "ellipse" } else { "rect" });
                let fth = self.rt.feather;
                self.combine(json!({ "shapes": [s], "invert": false, "feather": fth }), &mode);
            }
            Drag::Lasso { pts, mode, at: a0 } => {
                if tiny(a0) || pts.len() < 3 {
                    if mode == "new" {
                        self.rt.set_selection(None);
                    }
                    return;
                }
                let fth = self.rt.feather;
                self.combine(json!({ "shapes": [{ "kind": "poly", "mode": "add", "pts": pts }], "invert": false, "feather": fth }), &mode);
            }
            Drag::MoveSel { .. } => {}
            Drag::Quick { pts, mode } => {
                let size = self.rt.opt().size;
                self.ask_picture(true, 2048, Want::Quick { pts, size, mode });
            }
            Drag::Patch { from, to } => {
                if from == to {
                    return;
                }
                let Some(sel) = self.sel_clip() else { return };
                if let Some(t) = self.paint_target("patch") {
                    let id = self.mk.new_id();
                    self.add_op(&t, json!({ "id": id, "t": "patch", "clip": sel, "dx": to[0] - from[0], "dy": to[1] - from[1] }), true);
                }
            }
            Drag::Move { moved, .. } => {
                if moved {
                    self.change(|_| {}, true);
                }
            }
            Drag::Gradient { target, .. } => {
                if target.is_some() {
                    self.change(|_| {}, true);
                }
            }
        }
        let _ = f;
    }

    /// Over the photo: the selection, what's being drawn, the brush.
    pub(super) fn rt_overlay(&mut self, ui: &Ui, rect: egui::Rect, to_screen: &dyn Fn(f64, f64) -> Pos2, from_screen: &dyn Fn(Pos2) -> (f64, f64)) {
        let p = &ui.painter_at(rect);
        let hover = ui.input(|i| i.pointer.hover_pos()).filter(|h| rect.contains(*h));
        let k = self.rt.k;
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let tool = self.rt.tool;
        let space = ui.input(|i| i.key_down(Key::Space));
        if (BRUSHES.contains(&tool) || matches!(tool, "redeye" | "quick")) && !space {
            if let Some(h) = hover {
                let r = (self.rt.opt().size * ow.max(oh) * k).max(1.0) as f32;
                p.circle_stroke(h, r, Stroke::new(2.5, Color32::from_black_alpha(110)));
                p.circle_stroke(h, r, Stroke::new(1.0, Color32::WHITE));
                let hard = self.rt.opt().hard;
                if hard < 95.0 && BRUSHES.contains(&tool) {
                    p.circle_stroke(h, (r * hard as f32 / 100.0).max(1.0), Stroke::new(1.0, Color32::from_white_alpha(90)));
                }
            }
        }
        let ants = |p: &egui::Painter, line: &[Pos2]| {
            p.add(egui::Shape::line(line.to_vec(), Stroke::new(1.0, Color32::BLACK)));
            p.add(egui::Shape::dashed_line(line, Stroke::new(1.0, Color32::WHITE), 4.0, 4.0));
        };
        if let Some(sel) = &self.rt.selection {
            let key = sel.to_string();
            if self.rt.outline.as_ref().map(|o| &o.0) != Some(&key) {
                self.rt.outline = Some((key, rx::selection_outline(sel, ow, oh)));
            }
            if let Some((_, lines)) = &self.rt.outline {
                let off = match &self.rt.drag {
                    Some(Drag::Patch { from, to }) => [to[0] - from[0], to[1] - from[1]],
                    _ => [0.0, 0.0],
                };
                for line in lines {
                    let pts: Vec<Pos2> = line.iter().map(|q| to_screen(q[0] + off[0], q[1] + off[1])).collect();
                    ants(p, &pts);
                }
            }
        }
        match &self.rt.drag {
            Some(Drag::Box { start, end, alt, .. }) => {
                let (x0, y0) = if *alt { (2.0 * start[0] - end[0], 2.0 * start[1] - end[1]) } else { (start[0], start[1]) };
                let (x1, y1) = (end[0], end[1]);
                let line: Vec<Pos2> = if self.rt.tool == "line" {
                    vec![to_screen(start[0], start[1]), to_screen(x1, y1)]
                } else if matches!(self.rt.tool, "marquee" | "rect" | "triangle" | "polygonShape") {
                    vec![to_screen(x0, y0), to_screen(x1, y0), to_screen(x1, y1), to_screen(x0, y1), to_screen(x0, y0)]
                } else {
                    (0..=64)
                        .map(|i| {
                            let a = i as f64 / 64.0 * std::f64::consts::TAU;
                            to_screen((x0 + x1) / 2.0 + a.cos() * (x1 - x0) / 2.0, (y0 + y1) / 2.0 + a.sin() * (y1 - y0) / 2.0)
                        })
                        .collect()
                };
                ants(p, &line);
            }
            Some(Drag::Lasso { pts, .. }) => {
                let line: Vec<Pos2> = pts.iter().map(|q| to_screen(q[0], q[1])).collect();
                ants(p, &line);
            }
            Some(Drag::Quick { pts, .. }) => {
                let line: Vec<Pos2> = pts.iter().map(|q| to_screen(q[0], q[1])).collect();
                let w = (self.rt.opt().size * self.rt.long() * self.rt.k * 2.0) as f32;
                p.add(egui::Shape::line(line, Stroke::new(w.max(2.0), Color32::from_rgba_unmultiplied(255, 255, 255, 70))));
            }
            Some(Drag::Gradient { start, end, .. }) => {
                let (a, b) = (to_screen(start[0], start[1]), to_screen(end[0], end[1]));
                p.line_segment([a, b], Stroke::new(2.5, Color32::from_black_alpha(110)));
                p.line_segment([a, b], Stroke::new(1.0, Color32::WHITE));
                p.circle(a, 3.5, Color32::WHITE, Stroke::NONE);
                p.circle(b, 3.5, Color32::WHITE, Stroke::NONE);
            }
            _ => {}
        }
        if let Some(x) = self.rt.xform.clone() {
            let m = rx::tf_px(&x.tf, ow, oh);
            let sc = |px: f64, py: f64| {
                let q = rx::tf_apply(&m, px, py);
                to_screen(q[0] / ow, q[1] / oh)
            };
            let [x0, y0, x1, y1] = x.bx;
            let corners = vec![sc(x0, y0), sc(x1, y0), sc(x1, y1), sc(x0, y1), sc(x0, y0)];
            p.add(egui::Shape::line(corners.clone(), Stroke::new(2.5, Color32::from_black_alpha(110))));
            p.add(egui::Shape::line(corners, Stroke::new(1.0, Color32::WHITE)));
            for (hx, hy) in HANDLES {
                let c = sc(lerp3(x0, x1, hx), lerp3(y0, y1, hy));
                p.rect(egui::Rect::from_center_size(c, egui::vec2(8.0, 8.0)), CornerRadius::ZERO, Color32::WHITE, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Middle);
            }
            p.circle_stroke(sc((x0 + x1) / 2.0, (y0 + y1) / 2.0), 4.0, Stroke::new(1.0, Color32::WHITE));
        }
        if let Some(id) = self.rt.typing.clone() {
            self.type_box(ui, &id, to_screen);
        }
        if let Some((pts, _)) = &self.rt.poly {
            let mut line: Vec<Pos2> = pts.iter().map(|q| to_screen(q[0], q[1])).collect();
            if let Some(h) = hover {
                line.push(h);
            }
            ants(p, &line);
            p.circle_stroke(to_screen(pts[0][0], pts[0][1]), 4.0, Stroke::new(1.5, Color32::WHITE));
        }
        // The clone source.
        if matches!(self.rt.tool, "clone" | "heal") {
            let r = (self.rt.opt().size * ow.max(oh) * k).max(4.0) as f32;
            let cross = |c: Pos2| {
                p.circle_stroke(c, r, Stroke::new(1.0, Color32::from_white_alpha(200)));
                p.line_segment([c - egui::vec2(6.0, 0.0), c + egui::vec2(6.0, 0.0)], Stroke::new(1.0, Color32::WHITE));
                p.line_segment([c - egui::vec2(0.0, 6.0), c + egui::vec2(0.0, 6.0)], Stroke::new(1.0, Color32::WHITE));
            };
            match (self.rt.clone_src, hover) {
                (Some((_, Some(d))), Some(h)) => {
                    let (fx, fy) = from_screen(h);
                    cross(to_screen(fx + d[0], fy + d[1]));
                }
                (Some((s, None)), _) => cross(to_screen(s[0], s[1])),
                _ => {}
            }
        }
    }

    // --- panels ----------------------------------------------------------------------------------

    /// The tool bar down the left (3.x ToolRail).
    pub(super) fn rt_tools(&mut self, ui: &mut Ui) {
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            for (gi, g) in TOOL_GROUPS.iter().enumerate() {
                let cur = self.rt.group_tool.get(&gi).copied().unwrap_or(g[0].0);
                let shown = if g.iter().any(|t| t.0 == self.rt.tool) { self.rt.tool } else { cur };
                let (_, d) = tool_def(shown).unwrap();
                let on = d.0 == self.rt.tool;
                let tip = if g.len() > 1 { format!("{} ({})  ·  right-click for more", d.1, d.3) } else { format!("{} ({})", d.1, d.3) };
                let r = widgets::icon_toggle(ui, d.2, &tip, on);
                if g.len() > 1 {
                    // The little corner mark of a group.
                    let c = r.rect.right_bottom() - egui::vec2(4.0, 4.0);
                    ui.painter().add(egui::Shape::convex_polygon(vec![c, c - egui::vec2(4.0, 0.0), c - egui::vec2(0.0, 4.0)], MUTED, Stroke::NONE));
                }
                if r.clicked() {
                    self.rt.set_tool(d.0);
                }
                r.context_menu(|ui| {
                    for t in g.iter() {
                        if ui.selectable_label(t.0 == self.rt.tool, format!("{}    {}", t.1, t.3)).clicked() {
                            self.rt.set_tool(t.0);
                            ui.close();
                        }
                    }
                });
                if [0, 2, 3, 10].contains(&gi) {
                    ui.add_space(6.0);
                }
            }
            ui.add_space(12.0);
            // Foreground and background colours.
            for (bg, tip) in [(false, "Foreground colour (X swaps, D resets)"), (true, "Background colour")] {
                let c = if bg { &mut self.rt.bg } else { &mut self.rt.fg };
                let mut v = c.map(|x| x as f32);
                if egui::color_picker::color_edit_button_rgb(ui, &mut v).on_hover_text(tip).changed() {
                    *c = v.map(|x| x as f64);
                }
                ui.add_space(2.0);
            }
            if widgets::icon_button(ui, "swap", "Swap colours (X)").clicked() {
                std::mem::swap(&mut self.rt.fg, &mut self.rt.bg);
            }
        });
    }
}

fn num_field(ui: &mut Ui, label: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>, suffix: &str, tip: &str) -> bool {
    ui.label(widgets::dim(label));
    let r = ui.add(egui::DragValue::new(v).range(range).suffix(suffix).speed(0.5).max_decimals(0)).on_hover_text(crate::native::t(tip));
    ui.add_space(10.0);
    r.changed()
}

impl Develop {
    /// The tool's options along the top (3.x OptionsBar).
    pub(super) fn rt_options(&mut self, ui: &mut Ui) {
        let tool = self.rt.tool;
        let l = self.rt.long();
        ui.horizontal_centered(|ui| {
            let (_, d) = tool_def(tool).unwrap();
            let ir = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover()).0;
            theme::icon(d.2, 16.0, TEXT2).paint_at(ui, ir);
            ui.label(egui::RichText::new(d.1).color(TEXT));
            ui.add_space(16.0);
            if SELECTORS.contains(&tool) {
                for (m, name) in [("new", "New"), ("add", "Add (Shift)"), ("sub", "Subtract (Alt)"), ("and", "Intersect (Shift+Alt)")] {
                    if ui.selectable_label(self.rt.sel_mode == m, name.split(' ').next().unwrap()).on_hover_text(name).clicked() {
                        self.rt.sel_mode = m;
                    }
                }
                ui.add_space(10.0);
                let mut f = (self.rt.feather * l).round();
                if num_field(ui, "Feather", &mut f, 0.0..=250.0, " px", "Soft edge for the next selection") {
                    self.rt.feather = f / l;
                }
            }
            let has = self.rt.opts.contains_key(tool);
            if has {
                let mut o = self.rt.opt();
                let mut size = (o.size * l * 2.0).round().max(1.0);
                if tool != "bucket" && num_field(ui, if tool == "redeye" { "Pupil size" } else { "Size" }, &mut size, 1.0..=(l * 0.6).round(), " px", "Brush diameter ([ and ])") {
                    o.size = size / 2.0 / l;
                }
                if BRUSHES.contains(&tool) {
                    num_field(ui, "Hardness", &mut o.hard, 0.0..=100.0, "%", "Shift+[ and Shift+]");
                }
                if let Some(v) = o.opacity.as_mut() {
                    num_field(ui, "Opacity", v, 1.0..=100.0, "%", "Number keys: 1 = 10% … 0 = 100%");
                }
                if let Some(v) = o.flow.as_mut() {
                    num_field(ui, "Flow", v, 1.0..=100.0, "%", "How much each dab adds");
                }
                if let Some(v) = o.strength.as_mut() {
                    let name = match tool {
                        "sponge" => "Flow",
                        "dodge" | "burn" => "Exposure",
                        "redeye" => "Darken",
                        _ => "Strength",
                    };
                    num_field(ui, name, v, 1.0..=100.0, "%", "");
                }
                if let Some(r) = o.range.as_mut() {
                    let opts: &[(f64, &str)] = if tool == "sponge" { &[(1.0, "Desaturate"), (0.0, "Saturate")] } else { &[(0.0, "Shadows"), (1.0, "Midtones"), (2.0, "Highlights")] };
                    crate::widgets::Dd::from_id_salt("rt-range")
                        .selected_text(opts.iter().find(|x| x.0 == *r).map_or("", |x| x.1))
                        .show_ui(ui, |ui| {
                            for (v, n) in opts {
                                ui.selectable_value(r, *v, *n);
                            }
                        });
                    ui.add_space(10.0);
                }
                if let Some(p) = o.protect.as_mut() {
                    crate::widgets::check(ui, p, "Protect Tones");
                }
                self.rt.opts.insert(tool, o);
            }
            match tool {
                "clone" | "heal" => {
                    crate::widgets::check(ui, &mut self.rt.aligned, "Aligned");
                    ui.label(widgets::faint(crate::native::t("Alt+click sets the source")));
                }
                "spot" => {
                    ui.label(widgets::faint("Paint over a spot: its source is found for you"));
                }
                "patch" => {
                    ui.label(widgets::faint("Draw round the spot, then drag the selection onto a clean patch"));
                }
                "redeye" => {
                    ui.label(widgets::faint("Click a red pupil, or drag around it"));
                }
                "gradient" => {
                    for (v, n) in [("linear", "Linear"), ("radial", "Radial"), ("angle", "Angle"), ("reflected", "Reflected"), ("diamond", "Diamond")] {
                        if ui.selectable_label(self.rt.grad_style == v, n).clicked() {
                            self.rt.grad_style = v;
                        }
                    }
                    ui.add_space(10.0);
                    crate::widgets::Dd::from_id_salt("rt-gcol")
                        .selected_text(match self.rt.grad_colors {
                            "fgtrans" => "Foreground to Transparent",
                            "bw" => "Black, White",
                            _ => "Foreground to Background",
                        })
                        .show_ui(ui, |ui| {
                            for (v, n) in [("fgbg", "Foreground to Background"), ("fgtrans", "Foreground to Transparent"), ("bw", "Black, White")] {
                                if ui.selectable_label(self.rt.grad_colors == v, n).clicked() {
                                    self.rt.grad_colors = v;
                                }
                            }
                        });
                    crate::widgets::check(ui, &mut self.rt.grad_reverse, "Reverse");
                    let mut o = self.rt.grad_opacity;
                    if num_field(ui, "Opacity", &mut o, 1.0..=100.0, "%", "") {
                        self.rt.grad_opacity = o;
                    }
                }
                "wand" | "bucket" => {
                    num_field(ui, "Tolerance", &mut self.rt.tol, 0.0..=255.0, "", "How different a colour can be and still count");
                    crate::widgets::check(ui, &mut self.rt.contiguous, "Contiguous");
                }
                "dropper" => {
                    ui.label(widgets::faint(crate::native::t("Click to pick the foreground colour, Alt+click the background")));
                }
                "move" => {
                    if self.rt.xform.is_some() {
                        if widgets::primary(ui, "Apply").on_hover_text("Enter").clicked() {
                            self.commit_transform();
                        }
                        if ui.button("Cancel").on_hover_text("Escape").clicked() {
                            self.cancel_transform();
                        }
                        ui.label(widgets::faint("Drag inside to move, a handle to size (Shift: freely), outside to turn"));
                    } else {
                        if ui.button("Free Transform").on_hover_text(crate::native::t("Ctrl+T")).clicked() {
                            self.start_transform();
                        }
                        for (label, deg, sx, sy) in [("Rotate 90° left", -90.0, 1.0, 1.0), ("Rotate 90° right", 90.0, 1.0, 1.0), ("Flip Horizontal", 0.0, -1.0, 1.0), ("Flip Vertical", 0.0, 1.0, -1.0)] {
                            if ui.button(label).clicked() {
                                self.quick_transform(deg, sx, sy);
                            }
                        }
                        ui.label(widgets::faint("Drag the active layer; arrow keys nudge it"));
                    }
                }
                "type" => {
                    let cur = self.cur_layer().filter(|l| rx::kind_of(l) == "text").cloned();
                    let cid = cur.as_ref().and_then(|l| l["id"].as_str()).map(String::from);
                    // The tool's settings, and the active type layer's too.
                    let mut t = match &cur {
                        Some(l) => TypeOpts {
                            font: l["text"]["font"].as_str().unwrap_or("Arial").into(),
                            size: rx::num(&l["text"], "size", 0.05),
                            bold: rx::truthy(&l["text"], "bold"),
                            italic: rx::truthy(&l["text"], "italic"),
                            align: match l["text"]["align"].as_str() {
                                Some("center") => "center",
                                Some("right") => "right",
                                _ => "left",
                            },
                        },
                        None => TypeOpts { font: self.rt.type_opts.font.clone(), ..self.rt.type_opts },
                    };
                    let before = (t.font.clone(), t.size, t.bold, t.italic, t.align);
                    crate::widgets::Dd::from_id_salt("rt-font").selected_text(t.font.clone()).show_ui(ui, |ui| {
                        for f in ["Arial", "Helvetica", "Segoe UI", "Verdana", "Tahoma", "Georgia", "Times New Roman", "Courier New", "Impact", "Comic Sans MS"] {
                            if ui.selectable_label(t.font == f, f).clicked() {
                                t.font = f.into();
                            }
                        }
                    });
                    ui.add_space(8.0);
                    let mut px = (t.size * l).round();
                    if num_field(ui, "Size", &mut px, 4.0..=(l * 0.5).round(), " px", "Ctrl+Shift+> and <") {
                        t.size = px / l;
                    }
                    ui.toggle_value(&mut t.bold, egui::RichText::new("B").strong());
                    ui.toggle_value(&mut t.italic, egui::RichText::new("I").italics());
                    for (a, n) in [("left", "Left"), ("center", "Center"), ("right", "Right")] {
                        if ui.selectable_label(t.align == a, n).clicked() {
                            t.align = a;
                        }
                    }
                    if (t.font.clone(), t.size, t.bold, t.italic, t.align) != before {
                        if let Some(id) = cid {
                            let (font, size, bold, italic, align) = (t.font.clone(), t.size, t.bold, t.italic, t.align);
                            self.change_layer(&id, move |l| {
                                l["text"]["font"] = json!(font);
                                l["text"]["size"] = json!(size);
                                l["text"]["bold"] = json!(bold);
                                l["text"]["italic"] = json!(italic);
                                l["text"]["align"] = json!(align);
                            }, true);
                        }
                        self.rt.type_opts = t;
                    }
                    ui.label(widgets::faint("Click to type; click words to edit them"));
                }
                t if shape_kind(t).is_some() => {
                    let o = &mut self.rt.shape_opts;
                    let mut fill = !o.no_fill;
                    crate::widgets::check(ui, &mut fill, "Fill");
                    o.no_fill = !fill;
                    crate::widgets::check(ui, &mut o.stroke_on, "Stroke");
                    if o.stroke_on || t == "line" {
                        let mut w = (o.stroke_w * l).round().max(1.0);
                        if num_field(ui, "Width", &mut w, 1.0..=500.0, " px", "") {
                            o.stroke_w = w / l;
                        }
                    }
                    if t == "rect" {
                        let mut r = (o.radius * l).round();
                        if num_field(ui, "Corners", &mut r, 0.0..=2000.0, " px", "Round corners") {
                            o.radius = r / l;
                        }
                    }
                    if t == "polygonShape" {
                        num_field(ui, "Sides", &mut o.sides, 3.0..=40.0, "", "");
                        crate::widgets::check(ui, &mut o.star, "Star");
                    }
                    ui.label(widgets::faint("Foreground fills it, background strokes it; Shift for a square, Alt from the middle"));
                }
                "hand" | "zoom" => {
                    ui.label(widgets::faint("Click to zoom; drag to move around (Space does this with any tool)"));
                }
                _ => {}
            }
            if self.rt.edit_mask {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new("Painting on the layer mask").color(TEXT2));
                });
            }
        });
    }

    /// The right panel in Retouch: colours, layers, and the active layer's properties.
    pub(super) fn rt_panel(&mut self, ui: &mut Ui) {
        let w = ui.available_width() - 24.0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(8.0);
            egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 0)).show(ui, |ui| {
                ui.set_width(w);
                ui.set_max_width(w);
                widgets::section_label(ui, "Layers");
                self.layers_panel(ui);
                ui.add_space(12.0);
                widgets::section_label(ui, "Properties");
                self.props_panel(ui);
                ui.add_space(16.0);
            });
        });
    }

    fn layers_panel(&mut self, ui: &mut Ui) {
        let cur = self.cur_layer().cloned();
        let has = cur.is_some();
        let cid = cur.as_ref().and_then(|l| l["id"].as_str()).unwrap_or("").to_string();
        // Blend mode and opacity of the active layer.
        ui.horizontal(|ui| {
            let blend = cur.as_ref().and_then(|l| l["blend"].as_str()).unwrap_or("normal").to_string();
            let group = cur.as_ref().is_some_and(|l| rx::kind_of(l) == "group");
            let name = if blend == "pass" { "Pass Through" } else { rx::BLEND_MODES.iter().find(|b| b.0 == blend).map_or("Normal", |b| b.1) };
            ui.add_enabled_ui(has, |ui| {
                crate::widgets::Dd::from_id_salt("rt-blend").width(ui.available_width()).selected_text(name).show_ui(ui, |ui| {
                    if group && ui.selectable_label(blend == "pass", "Pass Through").clicked() {
                        self.change_layer(&cid, |l| l["blend"] = json!("pass"), true);
                    }
                    for (k, n) in rx::BLEND_MODES.iter() {
                        if ui.selectable_label(blend == *k, *n).clicked() {
                            let k = k.to_string();
                            self.change_layer(&cid, move |l| l["blend"] = json!(k), true);
                        }
                    }
                });
            });
        });
        let op = cur.as_ref().map_or(100.0, |l| rx::num(l, "opacity", 100.0));
        if let Some(c) = panels::slider(ui, "rt-opacity", "Opacity", op, 0.0, 100.0, 100.0, 1.0, 0, false, has) {
            self.change_layer(&cid, move |l| l["opacity"] = json!(c.value.round()), c.done);
        }
        let fill = cur.as_ref().map_or(100.0, |l| rx::num(l, "fill", 100.0));
        if let Some(c) = panels::slider(ui, "rt-fill", "Fill", fill, 0.0, 100.0, 100.0, 1.0, 0, false, has) {
            self.change_layer(&cid, move |l| l["fill"] = json!(c.value.round()), c.done);
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(widgets::faint("Lock"));
            for (k, tip) in [("alpha", "Lock transparent pixels"), ("pixels", "Lock image pixels"), ("position", "Lock position"), ("all", "Lock all")] {
                let on = cur.as_ref().is_some_and(|l| rx::truthy(&l["lock"], k));
                if ui.add_enabled(has, egui::Button::selectable(on, match k {
                    "alpha" => "Transparency",
                    "pixels" => "Pixels",
                    "position" => "Position",
                    _ => "All",
                }).small()).on_hover_text(tip).clicked() {
                    let k = k.to_string();
                    self.change_layer(&cid, move |l| {
                        if !l["lock"].is_object() {
                            l["lock"] = json!({});
                        }
                        l["lock"][&k] = json!(!on);
                    }, true);
                }
            }
        });
        ui.add_space(6.0);
        // The layers, top first.
        let mut rows = Vec::new();
        fn walk(nodes: &[Node], depth: usize, rows: &mut Vec<(Value, usize)>) {
            for n in nodes {
                rows.push((n.l.clone(), depth));
                walk(&n.kids, depth + 1, rows);
            }
        }
        walk(&layer_tree(self.layers(), None), 0, &mut rows);
        for (l, depth) in rows {
            self.layer_row(ui, &l, depth);
        }
        // The layer being dragged follows the pointer.
        if let (Some(d), Some(at)) = (egui::DragAndDrop::payload::<super::place::LayerDrag>(ui.ctx()), ui.ctx().pointer_latest_pos()) {
            let name = self.layers().iter().find(|l| l["id"].as_str() == Some(d.0.as_str())).and_then(|l| l["name"].as_str()).unwrap_or("Layer").to_string();
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("layer-ghost")));
            let g = painter.layout_no_wrap(name, FontId::proportional(13.0), TEXT);
            let r = egui::Rect::from_min_size(at + egui::vec2(12.0, -14.0), g.size() + egui::vec2(16.0, 10.0));
            painter.rect(r, CornerRadius::same(R), SEL, Stroke::new(1.0, LINE2), egui::StrokeKind::Inside);
            painter.galley(r.min + egui::vec2(8.0, 5.0), g, TEXT);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        // The developed photo under everything.
        let (r, bg) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::hover());
        let p = ui.painter();
        if bg.dnd_hover_payload::<super::place::LayerDrag>().is_some() || bg.dnd_hover_payload::<super::place::StripDrag>().is_some() {
            p.hline(r.x_range(), r.top(), Stroke::new(2.0, ACCENT));
        }
        if let Some(d) = super::place::LayerDrag::dropped(&bg) {
            self.move_layer_to(&d.0, &super::place::Target::Bottom);
        }
        if let Some(d) = super::place::StripDrag::dropped(&bg) {
            self.place_from_strip(d.0, super::place::Drop::Layer(super::place::Target::Bottom), ui.ctx());
        }
        let p = ui.painter();
        theme::icon("develop", 14.0, MUTED).paint_at(ui, egui::Rect::from_center_size(egui::pos2(r.left() + 18.0, r.center().y), egui::vec2(14.0, 14.0)));
        p.text(egui::pos2(r.left() + 34.0, r.center().y), Align2::LEFT_CENTER, "Background (developed photo)", FontId::proportional(13.0), MUTED);
        ui.add_space(6.0);
        // New layer, adjustment, mask, group, duplicate, arrange, delete.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if widgets::icon_button(ui, "plus", "New layer (Shift+Ctrl+N)").clicked() {
                self.add_pixel_layer();
            }
            let a = widgets::icon_button(ui, "adjust", "New adjustment layer");
            egui::Popup::menu(&a).show(|ui| {
                ui.set_min_width(200.0);
                for (t, label, _, _) in ADJUSTMENTS.iter() {
                    if ui.button(format!("{label}…")).clicked() {
                        self.add_adjustment(t);
                    }
                }
                ui.separator();
                if ui.button("Copy of the Photo").clicked() {
                    self.photo_copy();
                }
            });
            let can_mask = cur.as_ref().is_some_and(|l| !l["mask"].is_object());
            if ui.add_enabled_ui(can_mask, |ui| widgets::icon_button(ui, "mask", if self.rt.selection.is_some() { "Add a layer mask from the selection" } else { "Add a layer mask" })).inner.clicked() && can_mask {
                self.add_mask(&cid, false);
            }
            if widgets::icon_button(ui, "folder", "Group (Ctrl+G groups the active layer)").clicked() {
                if has {
                    self.group_layer(&cid);
                } else {
                    self.add_group();
                }
            }
            if ui.add_enabled_ui(has, |ui| widgets::icon_button(ui, "copy", "Duplicate layer")).inner.clicked() && has {
                self.duplicate(&cid);
            }
            if ui.add_enabled_ui(has, |ui| widgets::icon_button(ui, "chevU", "Bring forward (Ctrl+])")).inner.clicked() && has {
                self.arrange_layer(&cid, "up");
            }
            if ui.add_enabled_ui(has, |ui| widgets::icon_button(ui, "chevD", "Send backward (Ctrl+[)")).inner.clicked() && has {
                self.arrange_layer(&cid, "down");
            }
            if ui.add_enabled_ui(has, |ui| widgets::icon_button(ui, "trash", "Delete layer")).inner.clicked() && has {
                self.remove_layer(&cid);
            }
        });
    }

    fn layer_row(&mut self, ui: &mut Ui, l: &Value, depth: usize) {
        let id = l["id"].as_str().unwrap_or("").to_string();
        let on = self.rt.active.as_deref() == Some(&id);
        let hidden = rx::truthy(l, "hidden");
        let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::click_and_drag());
        let p = ui.painter().clone();
        // Drag a layer up or down (onto a group's lower half: into it); drop a filmstrip photo here to place it.
        resp.dnd_set_drag_payload(super::place::LayerDrag(id.clone()));
        let is_group = rx::kind_of(l) == "group";
        let target = |at: Pos2| {
            if at.y < r.center().y {
                super::place::Target::Above(id.clone())
            } else if is_group {
                super::place::Target::Into(id.clone())
            } else {
                super::place::Target::Below(id.clone())
            }
        };
        let dragging_layer = resp.dnd_hover_payload::<super::place::LayerDrag>().filter(|d| d.0 != id);
        let dragging_photo = resp.dnd_hover_payload::<super::place::StripDrag>();
        if dragging_layer.is_some() || dragging_photo.is_some() {
            if let Some(at) = ui.ctx().pointer_latest_pos() {
                let x0 = r.left() + depth as f32 * 14.0;
                match target(at) {
                    super::place::Target::Above(_) => {
                        p.hline(x0..=r.right(), r.top(), Stroke::new(2.0, ACCENT));
                    }
                    super::place::Target::Below(_) => {
                        p.hline(x0..=r.right(), r.bottom(), Stroke::new(2.0, ACCENT));
                    }
                    _ => {
                        p.rect_stroke(r, CornerRadius::same(R), Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside);
                    }
                }
            }
        }
        if let Some(d) = super::place::LayerDrag::dropped(&resp) {
            if let Some(at) = ui.ctx().pointer_latest_pos().filter(|_| d.0 != id) {
                let to = target(at);
                self.move_layer_to(&d.0, &to);
                self.rt.active = Some(d.0.clone());
                return;
            }
        }
        if let Some(d) = super::place::StripDrag::dropped(&resp) {
            if let Some(at) = ui.ctx().pointer_latest_pos() {
                let to = target(at);
                self.place_from_strip(d.0, super::place::Drop::Layer(to), ui.ctx());
                return;
            }
        }
        if on {
            p.rect_filled(r, CornerRadius::same(R), SEL);
        } else if resp.hovered() {
            p.rect_filled(r, CornerRadius::same(R), HOVER);
        }
        let x0 = r.left() + 4.0 + depth as f32 * 14.0;
        // Eye.
        let eye = egui::Rect::from_center_size(egui::pos2(x0 + 12.0, r.center().y), egui::vec2(24.0, 24.0));
        let er = ui.interact(eye, ui.scope_id().with(("rt-eye", &id)), Sense::click());
        theme::icon(if hidden { "eyeOff" } else { "eye" }, 14.0, if er.hovered() { TEXT } else { MUTED }).paint_at(ui, egui::Rect::from_center_size(eye.center(), egui::vec2(14.0, 14.0)));
        if er.on_hover_text(if hidden { "Show layer" } else { "Hide layer" }).clicked() {
            self.change_layer(&id, move |l| l["hidden"] = json!(!hidden), true);
            return;
        }
        let mut x = x0 + 28.0;
        if rx::truthy(l, "clip") {
            p.text(egui::pos2(x, r.center().y), Align2::LEFT_CENTER, "↳", FontId::proportional(12.0), MUTED);
            x += 12.0;
        }
        // Thumbnail chip: the layer's kind (or its colour for a fill).
        let chip = egui::Rect::from_min_size(egui::pos2(x, r.center().y - 12.0), egui::vec2(24.0, 24.0));
        let sel_layer = on && !self.rt.edit_mask;
        p.rect(chip, CornerRadius::same(3), WELL, Stroke::new(if sel_layer { 1.5 } else { 1.0 }, if sel_layer { ACCENT } else { LINE2 }), egui::StrokeKind::Inside);
        let thumb = if rx::kind_of(l) == "image" { l["image"]["src"].as_str().and_then(|src| self.rt.thumb(ui.ctx(), src)) } else { None };
        if let Some(t) = thumb {
            // A placed picture: the picture itself, as Photoshop's Layers panel shows it.
            let sz = t.size_vec2();
            let k = (chip.width() - 4.0) / sz.x.max(sz.y);
            let tr = egui::Rect::from_center_size(chip.center(), sz * k);
            p.image(t.id(), tr, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        } else if rx::kind_of(l) == "fill" && l["fillDef"]["type"].as_str() != Some("gradient") {
            p.rect_filled(chip.shrink(3.0), CornerRadius::same(2), color32(nums3(&l["fillDef"]["color"])));
        } else {
            theme::icon(kind_icon(l), 14.0, TEXT2).paint_at(ui, egui::Rect::from_center_size(chip.center(), egui::vec2(14.0, 14.0)));
        }
        x += 28.0;
        if l["mask"].is_object() {
            let m = egui::Rect::from_min_size(egui::pos2(x, r.center().y - 12.0), egui::vec2(24.0, 24.0));
            let sel_mask = on && self.rt.edit_mask;
            let off = rx::truthy(&l["mask"], "off");
            let base = rx::num(&l["mask"], "base", 1.0);
            p.rect(m, CornerRadius::same(3), if base >= 0.5 { Color32::from_gray(230) } else { Color32::from_gray(20) }, Stroke::new(if sel_mask { 1.5 } else { 1.0 }, if sel_mask { ACCENT } else { LINE2 }), egui::StrokeKind::Inside);
            if off {
                p.line_segment([m.left_top(), m.right_bottom()], Stroke::new(1.5, Color32::from_rgb(0xe5, 0x4b, 0x4b)));
            }
            let mr = ui.interact(m, ui.scope_id().with(("rt-mask", &id)), Sense::click());
            if mr.on_hover_text("Layer mask: click to paint on it, Shift+click to turn it off").clicked() {
                if ui.input(|i| i.modifiers.shift) {
                    self.change_layer(&id, move |l| l["mask"]["off"] = json!(!off), true);
                } else {
                    self.rt.active = Some(id.clone());
                    self.rt.edit_mask = true;
                }
                return;
            }
            x += 28.0;
        }
        // Name, or the box to rename it.
        let name = l["name"].as_str().unwrap_or("Layer").to_string();
        let name_rect = egui::Rect::from_min_max(egui::pos2(x + 4.0, r.top()), egui::pos2(r.right() - 60.0, r.bottom()));
        if self.rt.renaming.as_ref().is_some_and(|(i, _)| i == &id) {
            let mut text = self.rt.renaming.as_ref().unwrap().1.clone();
            let te = ui.put(name_rect.shrink2(egui::vec2(0.0, 5.0)), egui::TextEdit::singleline(&mut text));
            te.request_focus();
            self.rt.renaming = Some((id.clone(), text.clone()));
            if te.lost_focus() || ui.input(|i| i.key_pressed(Key::Enter)) {
                let t = text.trim().to_string();
                self.rt.renaming = None;
                if !t.is_empty() && t != name {
                    self.change_layer(&id, move |l| l["name"] = json!(t), true);
                }
            }
        } else {
            let g = p.layout(name.clone(), FontId::proportional(13.0), if hidden { MUTED } else { TEXT }, name_rect.width());
            p.galley(egui::pos2(name_rect.left(), r.center().y - g.size().y / 2.0), g, TEXT);
        }
        let blend = l["blend"].as_str().unwrap_or("normal");
        let mut meta = String::new();
        if blend != "normal" && blend != "pass" {
            meta.push_str(rx::BLEND_MODES.iter().find(|b| b.0 == blend).map_or("", |b| b.1));
        }
        let o = rx::num(l, "opacity", 100.0);
        if o < 100.0 {
            meta.push_str(&format!(" {o:.0}%"));
        }
        if rx::truthy(&l["lock"], "all") || rx::truthy(&l["lock"], "pixels") || rx::truthy(&l["lock"], "position") || rx::truthy(&l["lock"], "alpha") {
            meta.push_str(" locked");
        }
        p.text(egui::pos2(r.right() - 6.0, r.center().y), Align2::RIGHT_CENTER, meta.trim(), FontId::proportional(11.0), FAINT);
        if resp.double_clicked() {
            self.rt.renaming = Some((id.clone(), name));
        } else if resp.clicked() {
            self.rt.active = Some(id.clone());
            self.rt.edit_mask = false;
        }
        resp.context_menu(|ui| {
            self.rt.active = Some(id.clone());
            if rx::kind_of(l) != "group" && ui.button("Blending Options…").clicked() {
                self.open_style("blend");
                ui.close();
            }
            if ui.button("Duplicate Layer").clicked() {
                self.duplicate(&id);
                ui.close();
            }
            if ui.button("Delete Layer").clicked() {
                self.remove_layer(&id);
                ui.close();
            }
            if ui.button("Rename Layer").clicked() {
                self.rt.renaming = Some((id.clone(), l["name"].as_str().unwrap_or("").into()));
                ui.close();
            }
            ui.separator();
            let clip = rx::truthy(l, "clip");
            if ui.button(if clip { "Release Clipping Mask" } else { "Create Clipping Mask" }).clicked() {
                self.change_layer(&id, move |l| l["clip"] = json!(!clip), true);
                ui.close();
            }
            if !l["mask"].is_object() {
                if ui.button("Add Layer Mask (Reveal)").clicked() {
                    self.add_mask(&id, false);
                    ui.close();
                }
                if ui.button("Add Layer Mask (Hide)").clicked() {
                    self.add_mask(&id, true);
                    ui.close();
                }
            } else {
                if ui.button("Invert Mask").clicked() {
                    self.invert_mask(&id);
                    ui.close();
                }
                if ui.button("Delete Mask").clicked() {
                    self.change_layer(&id, |l| {
                        l.as_object_mut().map(|o| o.remove("mask"));
                    }, true);
                    self.rt.edit_mask = false;
                    ui.close();
                }
            }
            ui.separator();
            if rx::kind_of(l) == "group" {
                if ui.button("Ungroup Layers").clicked() {
                    self.ungroup(&id);
                    ui.close();
                }
            } else if ui.button("Group Layer").clicked() {
                self.group_layer(&id);
                ui.close();
            }
            if ui.button("Bring to Front").clicked() {
                self.arrange_layer(&id, "top");
                ui.close();
            }
            if ui.button("Send to Back").clicked() {
                self.arrange_layer(&id, "bottom");
                ui.close();
            }
        });
    }

    fn props_panel(&mut self, ui: &mut Ui) {
        let Some(l) = self.cur_layer().cloned() else {
            ui.label(widgets::faint("Pick a layer to edit its properties."));
            return;
        };
        let id = l["id"].as_str().unwrap_or("").to_string();
        let kind = rx::kind_of(&l);
        if kind == "adjust" {
            self.adjust_props(ui, &id, &l["adj"]);
        }
        if kind != "group" {
            ui.horizontal(|ui| {
                let on = l["style"].as_object().is_some_and(|o| o.values().any(|v| v["on"].as_bool() == Some(true)));
                if ui.button(if on { "Layer Style (on)…" } else { "Layer Style…" }).clicked() {
                    self.open_style("blend");
                }
            });
        }
        self.filters_props(ui, &l);
        if (rx::paintable(kind) || kind == "stretch") && rx::tf_of(&l["tf"]).is_some() {
            ui.horizontal(|ui| {
                ui.label(widgets::faint("Moved / transformed"));
                if ui.small_button("Reset").clicked() {
                    self.change_layer(&id, |l| {
                        l.as_object_mut().map(|o| o.remove("tf"));
                    }, true);
                }
            });
        }
        if l["mask"].is_object() {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(if self.rt.edit_mask { "Mask · painting on it" } else { "Mask" }).size(12.0).color(MUTED));
            let m = l["mask"].clone();
            let dens = rx::num(&m, "density", 100.0);
            if let Some(c) = panels::slider(ui, "rt-mdens", "Density", dens, 0.0, 100.0, 100.0, 1.0, 0, false, true) {
                self.change_layer(&id, move |l| l["mask"]["density"] = json!(c.value.round()), c.done);
            }
            let lg = self.rt.long();
            let fth = (rx::n0(&m, "feather") * lg * 10.0).round() / 10.0;
            if let Some(c) = panels::slider(ui, "rt-mfeather", "Feather (px)", fth, 0.0, 1000.0, 0.0, 0.1, 1, false, true) {
                self.change_layer(&id, move |l| l["mask"]["feather"] = json!(c.value / lg), c.done);
            }
            ui.horizontal(|ui| {
                if ui.button("Invert").clicked() {
                    self.invert_mask(&id);
                }
                let off = rx::truthy(&m, "off");
                if ui.button(if off { "Enable" } else { "Disable" }).clicked() {
                    self.change_layer(&id, move |l| l["mask"]["off"] = json!(!off), true);
                }
                if ui.selectable_label(self.rt.edit_mask, if self.rt.edit_mask { "Paint the layer" } else { "Paint the mask" }).clicked() {
                    self.rt.edit_mask = !self.rt.edit_mask;
                }
            });
        } else if kind != "adjust" {
            ui.label(widgets::faint(match kind {
                "group" => "A group: its blend mode, opacity and mask apply to the layers in it.",
                "photo" => "A copy of the developed photo: Develop changes flow through it.",
                "text" => "Click the words with the Type tool (T) to change them; the bar at the top sets the font.",
                "shape" => if crate::native::MAC { "⌘T sizes and turns it." } else { "Ctrl+T sizes and turns it." },
                _ => "Paint on it with the brushes; a mask (the button under Layers) hides parts of it.",
            }));
        }
    }

    fn adjust_props(&mut self, ui: &mut Ui, id: &str, a: &Value) {
        let t = a["type"].as_str().unwrap_or("").to_string();
        let set = |me: &mut Self, f: Box<dyn FnOnce(&mut Value)>, done: bool| {
            me.change_layer(id, move |l| f(&mut l["adj"]), done);
        };
        let sliders = ADJUSTMENTS.iter().find(|x| x.0 == t).map_or(&[][..], |x| x.3);
        ui.label(egui::RichText::new(adj_label(&t)).color(TEXT));
        ui.add_space(4.0);
        let check = |me: &mut Self, ui: &mut Ui, key: &'static str, label: &str| {
            let mut v = rx::truthy(a, key);
            if crate::widgets::check(ui, &mut v, label).changed() {
                set(me, Box::new(move |a| a[key] = json!(v)), true);
            }
        };
        match t.as_str() {
            "balance" => {
                let tone = a["tone"].as_str().unwrap_or("mid").to_string();
                let mut tt = tone.clone();
                if widgets::segmented(ui, &mut tt, &[("shadows".to_string(), "Shadows"), ("mid".to_string(), "Midtones"), ("highlights".to_string(), "Highlights")]) {
                    set(self, Box::new(move |a| a["tone"] = json!(tt)), true);
                }
                for (i, s) in sliders.iter().enumerate() {
                    let v = a[&tone][i].as_f64().unwrap_or(0.0);
                    if let Some(c) = panels::slider(ui, s.0, s.1, v, -100.0, 100.0, 0.0, 1.0, 0, false, true) {
                        let tone = tone.clone();
                        set(self, Box::new(move |a| a[&tone][i] = json!(c.value.round())), c.done);
                    }
                }
                check(self, ui, "preserve", "Preserve Luminosity");
            }
            "mixer" => {
                let mono = rx::truthy(a, "mono");
                let out = if mono { "r".to_string() } else { a["out"].as_str().unwrap_or("r").to_string() };
                if !mono {
                    let mut o = out.clone();
                    if widgets::segmented(ui, &mut o, &[("r".to_string(), "Red"), ("g".to_string(), "Green"), ("b".to_string(), "Blue")]) {
                        set(self, Box::new(move |a| a["out"] = json!(o)), true);
                    }
                }
                check(self, ui, "mono", "Monochrome");
                for (i, s) in sliders.iter().enumerate() {
                    let v = a["rows"][&out][i].as_f64().unwrap_or(0.0);
                    let def = if mono { [40.0, 40.0, 20.0, 0.0][i] } else if ["r", "g", "b"].iter().position(|c| *c == out) == Some(i) { 100.0 } else { 0.0 };
                    if let Some(c) = panels::slider(ui, s.0, s.1, v, -200.0, 200.0, def, 1.0, 0, false, true) {
                        let out = out.clone();
                        set(self, Box::new(move |a| a["rows"][&out][i] = json!(c.value.round())), c.done);
                    }
                }
            }
            "selective" => {
                let col = a["color"].as_str().unwrap_or("reds").to_string();
                crate::widgets::Dd::from_id_salt("rt-selcol").selected_text(SELECTIVE_COLORS.iter().find(|c| c.0 == col).map_or("Reds", |c| c.1)).show_ui(ui, |ui| {
                    for (k, n) in SELECTIVE_COLORS {
                        if ui.selectable_label(col == *k, *n).clicked() {
                            let k = k.to_string();
                            set(self, Box::new(move |a| a["color"] = json!(k)), true);
                        }
                    }
                });
                for (i, s) in sliders.iter().enumerate() {
                    let v = a["cmyk"][&col][i].as_f64().unwrap_or(0.0);
                    if let Some(c) = panels::slider(ui, s.0, &format!("{} %", s.1), v, -100.0, 100.0, 0.0, 1.0, 0, false, true) {
                        let col = col.clone();
                        set(self, Box::new(move |a| a["cmyk"][&col][i] = json!(c.value.round())), c.done);
                    }
                }
                let mut abs = rx::truthy(a, "absolute");
                if widgets::segmented(ui, &mut abs, &[(false, "Relative"), (true, "Absolute")]) {
                    set(self, Box::new(move |a| a["absolute"] = json!(abs)), true);
                }
            }
            "levels" => {
                let ch = a["ch"].as_str().unwrap_or("rgb").to_string();
                let mut c2 = ch.clone();
                let opts: Vec<(String, &str)> = CHANNELS.iter().map(|(k, n)| (k.to_string(), *n)).collect();
                if widgets::segmented(ui, &mut c2, &opts) {
                    set(self, Box::new(move |a| a["ch"] = json!(c2)), true);
                }
                for (key, label, mn, mx, st, def, dec) in [("in0", "Input Black", 0.0, 253.0, 1.0, 0.0, 0), ("gamma", "Input Midtone", 0.1, 9.99, 0.01, 1.0, 2), ("in1", "Input White", 2.0, 255.0, 1.0, 255.0, 0), ("out0", "Output Black", 0.0, 255.0, 1.0, 0.0, 0), ("out1", "Output White", 0.0, 255.0, 1.0, 255.0, 0)] {
                    let v = rx::num(&a[&ch], key, def);
                    if let Some(c) = panels::slider(ui, key, label, v, mn, mx, def, st, dec, false, true) {
                        let ch = ch.clone();
                        let v = if dec == 0 { c.value.round() } else { (c.value * 100.0).round() / 100.0 };
                        set(self, Box::new(move |a| a[&ch][key] = json!(v)), c.done);
                    }
                }
            }
            "curves" => {
                let chans = ["rgb", "r", "g", "b"];
                let mut i = self.rt.curve_ch;
                widgets::segmented(ui, &mut i, &[(0, "RGB"), (1, "Red"), (2, "Green"), (3, "Blue")]);
                self.rt.curve_ch = i;
                let ch = chans[i];
                let pts: Vec<[f64; 2]> = a[ch].as_array().map_or(vec![[0.0, 0.0], [255.0, 255.0]], |v| v.iter().map(|p| [p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)]).collect());
                if let Some((v, done)) = self.curve_box(ui, &pts, i) {
                    set(self, Box::new(move |a| a[ch] = json!(v)), done);
                }
            }
            "gradmap" => {
                for (k, label) in [("c0", "From"), ("c1", "To")] {
                    ui.horizontal(|ui| {
                        ui.label(widgets::dim(label));
                        let mut v = nums3(&a[k]).map(|x| x as f32);
                        if egui::color_picker::color_edit_button_rgb(ui, &mut v).changed() {
                            set(self, Box::new(move |a| a[k] = json!(v.map(|x| x as f64))), true);
                        }
                    });
                }
                check(self, ui, "reverse", "Reverse");
            }
            _ => {
                for s in sliders {
                    let v = rx::num(a, s.0, s.4);
                    let dec = if s.5 < 0.001 { 4 } else if s.5 < 1.0 { 2 } else { 0 };
                    if let Some(c) = panels::slider(ui, s.0, s.1, v, s.2, s.3, s.4, s.5, dec, false, true) {
                        let key = s.0;
                        let st = s.5;
                        let v = (c.value / st).round() * st;
                        set(self, Box::new(move |a| a[key] = json!(v)), c.done);
                    }
                }
                if t == "hsl" {
                    check(self, ui, "colorize", "Colorize");
                }
                if t == "bw" {
                    check(self, ui, "tint", "Tint");
                    if rx::truthy(a, "tint") {
                        let mut v = nums3(&a["tintColor"]).map(|x| x as f32);
                        if egui::color_picker::color_edit_button_rgb(ui, &mut v).changed() {
                            set(self, Box::new(move |a| a["tintColor"] = json!(v.map(|x| x as f64))), true);
                        }
                    }
                }
                if t == "photo" {
                    let cur = nums3(&a["color"]);
                    let name = PHOTO_FILTERS.iter().find(|(_, c)| c.iter().zip(cur).all(|(x, y)| (x - y).abs() < 1e-3)).map_or("Custom", |f| f.0);
                    crate::widgets::Dd::from_id_salt("rt-photof").selected_text(name).show_ui(ui, |ui| {
                        for (n, c) in PHOTO_FILTERS {
                            if ui.selectable_label(name == *n, *n).clicked() {
                                let c = *c;
                                set(self, Box::new(move |a| a["color"] = json!(c)), true);
                            }
                        }
                    });
                    let mut v = cur.map(|x| x as f32);
                    if egui::color_picker::color_edit_button_rgb(ui, &mut v).changed() {
                        set(self, Box::new(move |a| a["color"] = json!(v.map(|x| x as f64))), true);
                    }
                    check(self, ui, "preserve", "Preserve Luminosity");
                }
            }
        }
    }

    /// A Curves box (Photoshop's spline): returns the new points and whether the change is done.
    fn curve_box(&mut self, ui: &mut Ui, pts: &[[f64; 2]], ch: usize) -> Option<(Vec<[f64; 2]>, bool)> {
        let side = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(side, side), Sense::click_and_drag());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(R), WELL);
        for i in 1..4 {
            let t = i as f32 / 4.0;
            p.vline(rect.left() + t * rect.width(), rect.y_range(), Stroke::new(1.0, LINE));
            p.hline(rect.x_range(), rect.top() + t * rect.height(), Stroke::new(1.0, LINE));
        }
        let to = |x: f64, y: f64| egui::pos2(rect.left() + (x / 255.0) as f32 * rect.width(), rect.bottom() - (y / 255.0) as f32 * rect.height());
        let from = |q: Pos2| (((q.x - rect.left()) / rect.width() * 255.0).clamp(0.0, 255.0) as f64, ((rect.bottom() - q.y) / rect.height() * 255.0).clamp(0.0, 255.0) as f64);
        let color = [TEXT, Color32::from_rgb(0xe5, 0x60, 0x6e), OK, INFO][ch];
        let table = rx::curve_table(pts);
        let line: Vec<Pos2> = (0..=64).map(|i| {
            let x = (i * 4).min(255);
            to(x as f64, table[x] as f64 * 255.0)
        }).collect();
        p.add(egui::Shape::line(line, Stroke::new(1.5, color)));
        for [x, y] in pts {
            p.circle(to(*x, *y), 4.5, BG2, Stroke::new(1.5, color));
        }
        let near = |q: Pos2| pts.iter().position(|[x, y]| to(*x, *y).distance(q) < 10.0);
        let mut out = None;
        if resp.double_clicked() {
            if let Some(i) = resp.interact_pointer_pos().and_then(near) {
                if i != 0 && i != pts.len() - 1 {
                    let mut v = pts.to_vec();
                    v.remove(i);
                    out = Some((v, true));
                }
            }
        } else if resp.drag_started() {
            if let Some(q) = resp.interact_pointer_pos() {
                self.rt.curve_drag = near(q).or_else(|| {
                    let (x, _) = from(q);
                    let y = table[x.round() as usize] as f64 * 255.0;
                    let mut v = pts.to_vec();
                    v.push([x.round(), y.round()]);
                    v.sort_by(|a, b| a[0].total_cmp(&b[0]));
                    let at = v.iter().position(|p| p[0] == x.round());
                    out = Some((v, false));
                    at
                });
            }
        } else if resp.dragged() {
            if let (Some(i), Some(q)) = (self.rt.curve_drag, resp.interact_pointer_pos()) {
                let (mut x, y) = from(q);
                let mut v = pts.to_vec();
                if i < v.len() {
                    let lo = if i == 0 { 0.0 } else { v[i - 1][0] + 1.0 };
                    let hi = if i + 1 == v.len() { 255.0 } else { v[i + 1][0] - 1.0 };
                    if i == 0 || i + 1 == v.len() {
                        x = v[i][0];
                    }
                    v[i] = [x.clamp(lo, hi).round(), y.round()];
                    out = Some((v, false));
                }
            }
        }
        if resp.drag_stopped() {
            self.rt.curve_drag = None;
            out = Some((out.map(|o| o.0).unwrap_or(pts.to_vec()), true));
        }
        out
    }
}

const HANDLES: [(i8, i8); 8] = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];

fn lerp3(a: f64, b: f64, t: i8) -> f64 {
    match t {
        -1 => a,
        1 => b,
        _ => (a + b) / 2.0,
    }
}

impl Develop {
    // --- type ---

    fn type_down(&mut self, f: [f64; 2]) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let hit = self.layers().iter().rev().find(|l| {
            rx::kind_of(l) == "text" && !rx::truthy(l, "hidden") && rx::layer_bounds(l, ow, oh).is_some_and(|b| f[0] * ow >= b[0] && f[0] * ow <= b[2] && f[1] * oh >= b[1] && f[1] * oh <= b[3])
        });
        if let Some(l) = hit {
            let id = l["id"].as_str().unwrap_or("").to_string();
            self.rt.active = Some(id.clone());
            self.rt.typing = Some(id);
            return;
        }
        let t = &self.rt.type_opts;
        let l = self.rt.long();
        let text = json!({
            "text": "", "font": t.font, "size": t.size, "color": self.rt.fg, "bold": t.bold, "italic": t.italic, "underline": false,
            "align": t.align, "tracking": 0, "leading": 1.2, "x": f[0], "y": f[1] - t.size * l * 0.6 / oh,
        });
        let layer = self.new_layer_value(Some("Text".into()), "text", json!({ "text": text }));
        let id = layer["id"].as_str().unwrap_or("").to_string();
        let active = self.rt.active.clone();
        self.change(move |s| Self::put_layer(s, active.as_deref(), layer), false);
        self.rt.active = Some(id.clone());
        self.rt.edit_mask = false;
        self.rt.typing = Some(id);
    }

    /// Done typing: an empty type layer goes, others are named after their words.
    pub(super) fn finish_typing(&mut self) {
        let Some(id) = self.rt.typing.take() else { return };
        let Some(l) = self.layers().iter().find(|l| l["id"].as_str() == Some(&id)).cloned() else { return };
        let words = l["text"]["text"].as_str().unwrap_or("").trim().to_string();
        if words.is_empty() {
            self.change(move |s| s.layers.retain(|x| x["id"].as_str() != Some(&id)), true);
            self.rt.active = self.layers().last().and_then(|l| l["id"].as_str()).map(String::from);
            return;
        }
        let name: String = words.lines().next().unwrap_or("").chars().take(30).collect();
        self.change_layer(&id, move |l| l["name"] = json!(name), true);
    }

    fn type_box(&mut self, ui: &Ui, id: &str, to_screen: &dyn Fn(f64, f64) -> Pos2) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let Some(l) = self.layers().iter().find(|l| l["id"].as_str() == Some(id)).cloned() else {
            self.rt.typing = None;
            return;
        };
        let b = rx::layer_bounds(&l, ow, oh).unwrap_or([rx::n0(&l["text"], "x") * ow, rx::n0(&l["text"], "y") * oh, rx::n0(&l["text"], "x") * ow, rx::n0(&l["text"], "y") * oh]);
        let (a, c) = (to_screen(b[0] / ow, b[1] / oh), to_screen(b[2] / ow, b[3] / oh));
        ui.painter().rect_stroke(egui::Rect::from_two_pos(a, c), CornerRadius::ZERO, Stroke::new(1.0, Color32::from_white_alpha(160)), egui::StrokeKind::Middle);
        let mut text = l["text"]["text"].as_str().unwrap_or("").to_string();
        let mut done = false;
        egui::Area::new(ui.scope_id().with("rt-type")).fixed_pos(egui::pos2(a.x.min(c.x), a.y.max(c.y) + 8.0)).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::multiline(&mut text).desired_rows(1).desired_width(260.0).hint_text("Type here"));
                    r.request_focus();
                    if r.changed() {
                        let t = text.clone();
                        self.change_layer(id, move |l| l["text"]["text"] = json!(t), false);
                    }
                    if widgets::primary(ui, "Done").on_hover_text(crate::native::t("Ctrl+Enter or Escape")).clicked() {
                        done = true;
                    }
                });
            });
        });
        if ui.input(|i| i.key_pressed(Key::Escape) || (i.modifiers.command && i.key_pressed(Key::Enter))) {
            done = true;
        }
        if done {
            self.finish_typing();
        }
    }

    // --- shapes ---

    fn add_shape(&mut self, kind: &str, b: [f64; 4]) {
        let o = &self.rt.shape_opts;
        let shape = json!({
            "kind": kind, "x0": b[0], "y0": b[1], "x1": b[2], "y1": b[3],
            "fill": if o.no_fill { Value::Null } else { json!(self.rt.fg) },
            "stroke": if o.stroke_on || kind == "line" { json!({ "color": self.rt.bg, "width": o.stroke_w }) } else { Value::Null },
            "radius": o.radius, "sides": o.sides, "star": o.star, "weight": o.weight,
        });
        let label = match kind {
            "rect" => "Rectangle",
            "ellipse" => "Ellipse",
            "triangle" => "Triangle",
            "polygon" => "Polygon",
            _ => "Line",
        };
        let name = rx::next_name(self.layers(), label);
        let l = self.new_layer_value(Some(name), "shape", json!({ "shape": shape }));
        self.insert_layer(l);
    }

    // --- free transform ---

    /// Free Transform (Ctrl+T): the active layer, or the selection when there's no layer to move.
    pub(super) fn start_transform(&mut self) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let cur = self.cur_layer().cloned().filter(|l| rx::kind_of(l) != "group");
        if let Some(l) = cur {
            if rx::truthy(&l["lock"], "position") || rx::truthy(&l["lock"], "all") {
                self.rt.say(format!("{} is locked", l["name"].as_str().unwrap_or("This layer")));
                return;
            }
            let mut flat = l.clone();
            if let Some(o) = flat.as_object_mut() {
                o.remove("tf");
            }
            let tf0 = rx::tf_of(&l["tf"]).unwrap_or(rx::IDENT);
            let bx = rx::layer_bounds(&flat, ow, oh).unwrap_or([0.0, 0.0, ow, oh]);
            self.rt.xform = Some(Xform { layer: true, id: l["id"].as_str().unwrap_or("").into(), bx, tf0, tf: tf0 });
            return;
        }
        if let Some(sel) = &self.rt.selection {
            let mut flat = sel.clone();
            if let Some(o) = flat.as_object_mut() {
                o.remove("tf");
            }
            let Some(b) = rx::selection_bounds(&flat, ow, oh) else { return };
            let tf0 = rx::tf_of(&sel["tf"]).unwrap_or(rx::IDENT);
            self.rt.xform = Some(Xform { layer: false, id: String::new(), bx: [b[0] * ow, b[1] * oh, b[2] * ow, b[3] * oh], tf0, tf: tf0 });
            return;
        }
        self.rt.say("Pick a layer to transform");
    }

    fn set_xf(&mut self, tf: rx::Tf) {
        let Some(x) = self.rt.xform.as_mut() else { return };
        x.tf = tf;
        let x = x.clone();
        if x.layer {
            self.change_layer(&x.id, move |l| l["tf"] = json!(tf), false);
        } else if let Some(s) = self.rt.selection.as_mut() {
            s["tf"] = json!(tf);
        }
    }

    pub(super) fn commit_transform(&mut self) {
        let Some(x) = self.rt.xform.take() else { return };
        if x.layer {
            let ident = rx::is_ident(&x.tf);
            self.change_layer(&x.id, move |l| {
                if ident {
                    l.as_object_mut().map(|o| o.remove("tf"));
                } else {
                    l["tf"] = json!(x.tf);
                }
            }, true);
        }
    }

    pub(super) fn cancel_transform(&mut self) {
        let Some(x) = self.rt.xform.take() else { return };
        if x.layer {
            if let (Some(b), Some(o)) = (self.drag_start.take(), self.open.as_mut()) {
                o.s = b;
                self.dirty = true;
            }
        } else if let Some(s) = self.rt.selection.as_mut() {
            s["tf"] = json!(x.tf0);
        }
    }

    /// Turns or flips the active layer (or the selection) about its middle at once.
    pub(super) fn quick_transform(&mut self, deg: f64, sx: f64, sy: f64) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        self.start_transform();
        let Some(x) = self.rt.xform.clone() else { return };
        let m0 = rx::tf_px(&x.tf0, ow, oh);
        let c = rx::tf_apply(&m0, (x.bx[0] + x.bx[2]) / 2.0, (x.bx[1] + x.bx[3]) / 2.0);
        let tf = rx::tf_units(&rx::tf_mul(&rx::tf_about(c[0], c[1], sx, sy, deg), &m0), ow, oh);
        self.set_xf(tf);
        self.commit_transform();
    }

    fn xform_down(&mut self, at: Pos2, f: [f64; 2]) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let Some(x) = self.rt.xform.clone() else { return };
        let m0 = rx::tf_px(&x.tf, ow, oh);
        let k = self.rt.k.max(1e-6);
        let [x0, y0, x1, y1] = x.bx;
        let p = [f[0] * ow, f[1] * oh];
        let near = HANDLES.iter().find(|(hx, hy)| {
            let q = rx::tf_apply(&m0, lerp3(x0, x1, *hx), lerp3(y0, y1, *hy));
            ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt() * k < 9.0
        });
        let local = rx::tf_apply(&rx::tf_inv(&m0), p[0], p[1]);
        let inside = local[0] >= x0.min(x1) && local[0] <= x0.max(x1) && local[1] >= y0.min(y1) && local[1] <= y0.max(y1);
        let h = match near {
            Some((hx, hy)) => Handle::Side(*hx, *hy),
            None if inside => Handle::Move,
            None => Handle::Rotate,
        };
        let c = rx::tf_apply(&m0, (x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let _ = at;
        self.rt.drag = Some(Drag::Xf { h, m0, p0: p, c });
    }

    fn xform_move(&mut self, h: Handle, m0: rx::Tf, p0: [f64; 2], c: [f64; 2], p: [f64; 2], m: egui::Modifiers) {
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let Some(x) = self.rt.xform.clone() else { return };
        let tf = match h {
            Handle::Move => rx::tf_mul(&[1.0, 0.0, p[0] - p0[0], 0.0, 1.0, p[1] - p0[1]], &m0),
            Handle::Rotate => {
                let mut deg = ((p[1] - c[1]).atan2(p[0] - c[0]) - (p0[1] - c[1]).atan2(p0[0] - c[0])).to_degrees();
                if m.shift {
                    deg = (deg / 15.0).round() * 15.0;
                }
                rx::tf_mul(&rx::tf_about(c[0], c[1], 1.0, 1.0, deg), &m0)
            }
            Handle::Side(hx, hy) => {
                // About the opposite handle (or the middle, with Alt), in the box's own space.
                let [x0, y0, x1, y1] = x.bx;
                let l = rx::tf_apply(&rx::tf_inv(&m0), p[0], p[1]);
                let hp = [lerp3(x0, x1, hx), lerp3(y0, y1, hy)];
                let a = if m.alt { [(x0 + x1) / 2.0, (y0 + y1) / 2.0] } else { [lerp3(x0, x1, -hx), lerp3(y0, y1, -hy)] };
                let d = |v: f64| if v.abs() < 1e-9 { 1.0 } else { v };
                let mut sx = if hx != 0 { (l[0] - a[0]) / d(hp[0] - a[0]) } else { 1.0 };
                let mut sy = if hy != 0 { (l[1] - a[1]) / d(hp[1] - a[1]) } else { 1.0 };
                // Corners keep the proportions (Shift frees them), as in Photoshop.
                if hx != 0 && hy != 0 && !m.shift {
                    let s = if sx.abs() > sy.abs() { sx } else { sy };
                    sx = s;
                    sy = s;
                }
                let nz = |v: f64| if v == 0.0 { 0.001 } else { v };
                rx::tf_mul(&m0, &rx::tf_about(a[0], a[1], nz(sx), nz(sy), 0.0))
            }
        };
        self.set_xf(rx::tf_units(&tf, ow, oh));
    }
}
