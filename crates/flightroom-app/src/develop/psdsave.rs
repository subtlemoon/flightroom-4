//! Retouch's own documents (3.x retouchdocs.rs, rtdocs.jsx, psdsave.js):
//! Photoshop files in their own folder (Pictures\Flightroom Retouch). A new
//! one starts blank; opening a picture or a Photoshop file makes a copy there
//! (the original is never changed). Retouch saves its work into the copy as
//! it goes: every layer as Photoshop has it, Flightroom's own layers beside
//! them. Each layer's own pixels and mask and the flattened picture are
//! rendered (export.rs render_document); layers that haven't changed since the
//! last save are written from memory.

use flightroom_core::psd::Doc;
use flightroom_core::psdwrite::{self, Pixels, Spec};
use flightroom_engine::retouch::{kind_of, layers_to_text, ops, render_layers, snapshot, truthy};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// The Retouch documents folder (made when missing). FR4_RETOUCH overrides it.
pub fn folder() -> Result<PathBuf, String> {
    let d = match std::env::var_os("FR4_RETOUCH") {
        Some(d) => PathBuf::from(d),
        None => dirs::picture_dir().or_else(dirs::document_dir).or_else(dirs::data_local_dir).ok_or("No Pictures folder")?.join("Flightroom Retouch"),
    };
    std::fs::create_dir_all(&d).map_err(|e| format!("Couldn't make the Retouch folder: {e}"))?;
    Ok(d)
}

/// Whether a photo is one of Retouch's documents (a Photoshop file in its folder): Retouch saves into those.
pub fn is_document(file: &str) -> bool {
    let p = Path::new(file);
    flightroom_core::psd::is_psd(&flightroom_core::photolib::ext_of(file))
        && folder().ok().and_then(|d| std::fs::canonicalize(d).ok()).is_some_and(|d| p.parent().and_then(|x| std::fs::canonicalize(x).ok()).is_some_and(|x| x == d))
}

/// "<name>.psd" in the folder, numbered when taken.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let safe: String = name.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    let safe = safe.trim().trim_end_matches('.');
    let safe = if safe.is_empty() { "Untitled" } else { safe };
    let mut p = dir.join(format!("{safe}.psd"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{safe} {n}.psd"));
        n += 1;
    }
    p
}

/// A blank document: `colour` (0-1 RGB) all over. Its path.
pub fn new_document(name: &str, w: usize, h: usize, colour: [f64; 3]) -> Result<PathBuf, String> {
    if w == 0 || h == 0 || w > 30000 || h > 30000 || w * h > 300_000_000 {
        return Err("The size must be between 1 and 30,000 pixels a side".into());
    }
    let dir = folder()?;
    let px = colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u16 * 257);
    let rgb: Vec<u16> = std::iter::repeat_n(px, w * h).flatten().collect();
    let path = free_name(&dir, name);
    flightroom_core::library::atomic_write(&path, &psdwrite::plain(w, h, 8, &rgb, None)).map_err(|e| e.to_string())?;
    Ok(path)
}

/// A picture or a Photoshop file copied into the folder as a document to work on. Its path.
pub fn import(src: &Path) -> Result<PathBuf, String> {
    let dir = folder()?;
    let ext = flightroom_core::photolib::ext_of(&src.to_string_lossy());
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
    let bytes = std::fs::read(src).map_err(|e| format!("Couldn't read {}: {e}", src.display()))?;
    let out = free_name(&dir, &stem);
    if flightroom_core::psd::is_psd(&ext) {
        Doc::parse(&bytes)?;
        std::fs::write(&out, &bytes).map_err(|e| e.to_string())?;
    } else {
        let deep = flightroom_core::formats::decode_deep(&bytes, &ext)?;
        let rgb = to_srgb(&deep.rgb, deep.icc.as_deref());
        let depth = if matches!(ext.as_str(), ".jpg" | ".jpeg" | ".jpe" | ".webp" | ".gif" | ".bmp") { 8 } else { 16 };
        flightroom_core::library::atomic_write(&out, &psdwrite::plain(deep.w, deep.h, depth, &rgb, None)).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// A developed picture (8-bit sRGB, as exported) as a new document. Its path.
pub fn from_picture(name: &str, w: usize, h: usize, rgb: &[u8]) -> Result<PathBuf, String> {
    let dir = folder()?;
    let rgb16: Vec<u16> = rgb.iter().map(|&v| v as u16 * 257).collect();
    let out = free_name(&dir, name);
    flightroom_core::library::atomic_write(&out, &psdwrite::plain(w, h, 8, &rgb16, None)).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Pictures in another colour space as sRGB (documents are sRGB, like Retouch's layers).
fn to_srgb(rgb: &[u16], icc: Option<&[u8]>) -> Vec<u16> {
    use flightroom_core::icc;
    let p = icc::read(icc);
    if icc.is_none() {
        return rgb.to_vec();
    }
    let s = icc::srgb();
    let m = mul3(icc::from_xyz(&s), p.to_xyz);
    let same = p.curves[0][32768] == s.curves[0][32768] && m.iter().zip([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]).all(|(a, b)| (a - b).abs() < 1e-3);
    if same {
        return rgb.to_vec();
    }
    let enc = |v: f32| -> u16 {
        let v = v.clamp(0.0, 1.0);
        let e = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (e * 65535.0 + 0.5) as u16
    };
    rgb.chunks_exact(3)
        .flat_map(|c| {
            let l = [p.curves[0][c[0] as usize], p.curves[1][c[1] as usize], p.curves[2][c[2] as usize]];
            [0, 1, 2].map(|r| enc(m[r * 3] * l[0] + m[r * 3 + 1] * l[1] + m[r * 3 + 2] * l[2]))
        })
        .collect()
}

fn mul3(a: [f32; 9], b: [f32; 9]) -> [f32; 9] {
    let mut o = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            o[r * 3 + c] = (0..3).map(|k| a[r * 3 + k] * b[k * 3 + c]).sum();
        }
    }
    o
}

// --- what to write (psdsave.js) ----------------------------------------------------------

/// Adjustment layers Photoshop has as its own (written live); others are written as their result.
const NATIVE_ADJ: &[&str] = &["brightness", "levels", "curves", "exposure", "vibrance", "hsl", "balance", "bw", "photo", "mixer", "selective", "invert", "posterize", "threshold"];

fn hash(s: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// A layer record to write, with the layer it's for and the keys of its pixels and mask
/// (what they depend on: none, it has none to write).
pub struct SaveSpec {
    pub spec: Spec,
    pub id: Option<String>,
    pub key: Option<String>,
    pub mask_key: Option<String>,
}

/// What a layer's own pixels depend on, apart from what's below it.
fn pixels_of(l: &Value) -> Value {
    let mut v = l.clone();
    if let Some(o) = v.as_object_mut() {
        for k in ["name", "hidden", "opacity", "blend", "clip", "style", "mask", "lock", "parent"] {
            o.remove(k);
        }
    }
    v
}

fn depends_below(l: &Value) -> bool {
    matches!(kind_of(l), "stamp" | "adjust") || ops(l).iter().any(|op| snapshot(op["t"].as_str().unwrap_or("")))
}

/// The layer records to write, bottom first (a group: its end marker, its layers,
/// then itself). `size` names the document; `under` also what's under the
/// layers (the Develop settings), which layers drawing from below depend on.
pub fn save_specs(layers: &[Value], size: &str, under: &str) -> Vec<SaveSpec> {
    let ids: Vec<&str> = layers.iter().filter_map(|l| l["id"].as_str()).collect();
    let mut kids: Vec<(Option<String>, Vec<&Value>)> = Vec::new();
    for l in layers {
        let p = l["parent"].as_str().filter(|p| ids.contains(p)).map(String::from);
        match kids.iter_mut().find(|(k, _)| *k == p) {
            Some((_, v)) => v.push(l),
            None => kids.push((p, vec![l])),
        }
    }
    let mut below: HashMap<String, String> = HashMap::new();
    let mut acc = hash(under);
    for l in layers {
        below.insert(l["id"].as_str().unwrap_or("").to_string(), acc.clone());
        acc = hash(&format!("{acc}{l}"));
    }
    let base = |l: &Value, t: &str| Spec {
        t: t.into(),
        name: l["name"].as_str().unwrap_or("Layer").into(),
        hidden: truthy(l, "hidden"),
        opacity: l["opacity"].as_f64().unwrap_or(100.0),
        blend: l["blend"].as_str().filter(|b| !b.is_empty()).unwrap_or(if t == "group" { "pass" } else { "normal" }).into(),
        ..Default::default()
    };
    let mask_key = |l: &Value| {
        let m = &l["mask"];
        (m.is_object() && !truthy(m, "off")).then(|| {
            let mut m = m.clone();
            m["off"] = json!(false);
            hash(&format!("{size}|m|{m}"))
        })
    };
    let mut specs = Vec::new();
    // Iterative walk (groups: end marker, children, the group).
    fn go(p: Option<&str>, kids: &[(Option<String>, Vec<&Value>)], out: &mut Vec<SaveSpec>, mk: &dyn Fn(&Value) -> Vec<SaveSpec>, grp: &dyn Fn(&Value) -> (SaveSpec, SaveSpec)) {
        let Some((_, list)) = kids.iter().find(|(k, _)| k.as_deref() == p) else { return };
        for l in list {
            if l["kind"] == "group" {
                let (end, me) = grp(l);
                out.push(end);
                go(l["id"].as_str(), kids, out, mk, grp);
                out.push(me);
            } else {
                out.extend(mk(l));
            }
        }
    }
    let mk = |l: &Value| -> Vec<SaveSpec> {
        let mut sp = base(l, "layer");
        sp.fill = Some(l["fill"].as_f64().unwrap_or(100.0));
        sp.clip = truthy(l, "clip");
        sp.style = (l["style"].is_object() && !truthy(&l["style"], "hidden")).then(|| l["style"].clone());
        let kind = kind_of(l);
        let mut key = None;
        let fd = &l["fillDef"];
        if kind == "adjust" && NATIVE_ADJ.contains(&l["adj"]["type"].as_str().unwrap_or("")) {
            sp.adj = Some(l["adj"].clone());
        } else if kind == "fill" && fd["type"] != "gradient" && ops(l).is_empty() && l["filters"].as_array().is_none_or(|f| f.is_empty()) {
            sp.solid = Some(if fd["color"].is_array() { fd["color"].clone() } else { json!([0, 0, 0]) });
        } else {
            let id = l["id"].as_str().unwrap_or("");
            let dep = if depends_below(l) { below.get(id).cloned().unwrap_or_default() } else { String::new() };
            key = Some(hash(&format!("{size}|{dep}|{}", pixels_of(l))));
        }
        vec![SaveSpec { spec: sp, id: l["id"].as_str().map(String::from), key, mask_key: mask_key(l) }]
    };
    let grp = |l: &Value| -> (SaveSpec, SaveSpec) {
        let end = Spec { t: "end".into(), name: "</Layer group>".into(), opacity: 100.0, blend: "normal".into(), ..Default::default() };
        let me = base(l, "group");
        (SaveSpec { spec: end, id: None, key: None, mask_key: None }, SaveSpec { spec: me, id: l["id"].as_str().map(String::from), key: None, mask_key: mask_key(l) })
    };
    go(None, &kids, &mut specs, &mk, &grp);
    specs
}

/// The layers drawn for a save: hidden ones too (marked, so they're drawn but not shown).
pub fn save_draw_list(layers: &[Value]) -> Vec<Value> {
    let shown: Vec<String> = render_layers(layers, None).iter().filter_map(|l| l["id"].as_str().map(String::from)).collect();
    let all: Vec<Value> = layers
        .iter()
        .map(|l| {
            let mut l = l.clone();
            l["hidden"] = json!(false);
            l["opacity"] = json!(l["opacity"].as_f64().unwrap_or(100.0).max(0.01));
            l
        })
        .collect();
    render_layers(&all, None)
        .into_iter()
        .map(|mut l| {
            if !shown.iter().any(|s| l["id"].as_str() == Some(s)) {
                l["_ghost"] = json!(true);
            }
            l
        })
        .collect()
}

/// Layer pixels and masks last written, by their keys (kept across saves).
#[derive(Clone)]
pub enum Cached {
    Px(Pixels),
    Mask(Pixels, u8),
}

/// Writes the document at `path`: `render` draws what `save_specs` asks for.
pub fn write_document(
    path: &Path,
    specs: Vec<SaveSpec>,
    layers: &[Value],
    cache: &mut HashMap<String, Cached>,
    render: &mut dyn FnMut(flightroom_engine::export::SaveWant) -> Result<flightroom_engine::export::Document, String>,
) -> Result<(), String> {
    let old = std::fs::read(path).map_err(|e| e.to_string())?;
    let doc = Doc::parse(&old)?;
    let (w, h) = (doc.w, doc.h);
    let mut want = flightroom_engine::export::SaveWant { draw_list: save_draw_list(layers), px: HashMap::new(), mask: HashMap::new(), groups: Vec::new() };
    for (i, s) in specs.iter().enumerate() {
        let Some(id) = &s.id else { continue };
        if s.key.as_ref().is_some_and(|k| !cache.contains_key(k)) {
            want.px.insert(id.clone(), i);
        }
        if s.mask_key.as_ref().is_some_and(|k| !cache.contains_key(k)) {
            want.mask.insert(id.clone(), i);
        }
    }
    want.groups = layers.iter().filter(|l| l["kind"] == "group" && l["id"].as_str().is_some_and(|id| want.mask.contains_key(id))).cloned().collect();
    let mut drawn = render(want)?;
    if (drawn.picture.w as usize, drawn.picture.h as usize) != (w, h) {
        return Err("The document changed size while it was saved".into());
    }
    let depth = if doc.depth == 8 { 8 } else { 16 };
    let base = doc.base()?;
    // The pictures image layers draw from: kept in the document if they'd be lost.
    let mut srcs: Vec<String> = Vec::new();
    for l in layers {
        if let Some(s) = l["image"]["src"].as_str().filter(|s| (s.starts_with("psd:") || s.starts_with("asset:")) && l["kind"] == "image") {
            if !srcs.iter().any(|x| x == s) {
                srcs.push(s.to_string());
            }
        }
    }
    let mut assets: Vec<(String, Vec<u8>)> = Vec::new();
    for src in &srcs {
        // Placed pictures: the file as it was kept, so the document carries it along.
        if src.starts_with("asset:") {
            if let Some(b) = flightroom_engine::raster::asset_bytes(src) {
                assets.push((src.clone(), b));
            }
            continue;
        }
        if let Some(a) = psdwrite::asset(&doc, src) {
            assets.push((src.clone(), a.to_vec()));
        } else if let Some(l) = src.strip_prefix("psd:").and_then(|i| i.parse::<usize>().ok()).and_then(|i| doc.layers.get(i)) {
            let (lw, lh, rgba) = doc.layer_rgba(l)?;
            if lw > 0 && lh > 0 {
                assets.push((src.clone(), png(lw, lh, &rgba)?));
            }
        }
    }
    let mut keep: HashMap<String, Cached> = HashMap::new();
    let mut out: Vec<Spec> = Vec::with_capacity(specs.len());
    for (i, ss) in specs.into_iter().enumerate() {
        let mut sp = ss.spec;
        if let Some(k) = ss.key {
            let px = match (drawn.px.remove(&i), cache.remove(&k)) {
                (Some(rgba), _) => psdwrite::layer_pixels(&rgba, w, h, depth),
                (None, Some(Cached::Px(p))) => p,
                _ => psdwrite::layer_pixels(&[], 0, 0, depth),
            };
            keep.insert(k, Cached::Px(px.clone()));
            sp.pixels = Some(px);
        }
        if let Some(k) = ss.mask_key {
            let m = match (drawn.masks.remove(&i), cache.remove(&k)) {
                (Some(grey), _) => psdwrite::mask_pixels(&grey, w, h, depth),
                (None, Some(Cached::Mask(p, d))) => (p, d),
                _ => (Pixels::default(), 255),
            };
            keep.insert(k, Cached::Mask(m.0.clone(), m.1));
            sp.mask = Some(m);
        }
        out.push(sp);
    }
    *cache = keep;
    let merged: Vec<u16> = drawn.picture.rgb.iter().map(|&v| v as u16 * 257).collect();
    let state = json!({ "v": 1, "layers": layers_to_text(layers) });
    let bytes = psdwrite::write(&psdwrite::Out { w, h, depth, base: Some(&base), specs: &out, merged: &merged, state: Some(state), assets: &assets, icc: None });
    flightroom_core::library::atomic_write(path, &bytes).map_err(|e| e.to_string())
}

fn png(w: usize, h: usize, rgba: &[u8]) -> Result<Vec<u8>, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub)
        .write_image(rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_put_groups_around_their_layers() {
        let layers = vec![
            json!({ "id": "g", "kind": "group", "name": "G", "ops": [] }),
            json!({ "id": "a", "kind": "pixel", "name": "A", "parent": "g", "ops": [{ "t": "brush", "pts": [[0.1, 0.1]] }] }),
            json!({ "id": "b", "kind": "fill", "name": "B", "fillDef": { "type": "solid", "color": [1, 0, 0] }, "ops": [] }),
            json!({ "id": "c", "kind": "adjust", "name": "C", "adj": { "type": "hsl", "hue": 10 }, "ops": [] }),
        ];
        let s = save_specs(&layers, "doc|10x10", "doc|10x10|dev");
        let ts: Vec<&str> = s.iter().map(|x| x.spec.t.as_str()).collect();
        assert_eq!(ts, ["end", "layer", "group", "layer", "layer"]);
        assert!(s[1].key.is_some());
        assert_eq!(s[2].spec.blend, "pass");
        assert!(s[3].spec.solid.is_some() && s[3].key.is_none());
        assert!(s[4].spec.adj.is_some());
        // A layer's key changes with what it draws, not with its name.
        let mut renamed = layers.clone();
        renamed[1]["name"] = json!("A2");
        assert_eq!(save_specs(&renamed, "doc|10x10", "doc|10x10|dev")[1].key, s[1].key);
        let mut moved = layers.clone();
        moved[1]["ops"][0]["pts"] = json!([[0.2, 0.2]]);
        assert_ne!(save_specs(&moved, "doc|10x10", "doc|10x10|dev")[1].key, s[1].key);
    }

    #[test]
    fn hidden_layers_are_drawn_as_ghosts() {
        let op = json!([{ "id": "o", "t": "fill", "color": [1, 0, 0], "opacity": 100 }]);
        let layers = vec![json!({ "id": "a", "kind": "pixel", "opacity": 100, "ops": op }), json!({ "id": "b", "kind": "pixel", "opacity": 100, "hidden": true, "ops": op })];
        let list = save_draw_list(&layers);
        let ghosts: Vec<bool> = list.iter().map(|l| truthy(l, "_ghost")).collect();
        assert_eq!(ghosts, [false, true]);
    }
}

// --- the window side: File menu, New document, Retouch with nothing open ------------------

use super::Develop;
use crate::app::Shared;
use crate::theme::*;
use crate::widgets;
use egui::Ui;

/// What the File menu asked for.
pub enum FileCmd {
    New,
    Open,
    /// This photo as a new document (developed first when it's a RAW or has edits).
    Copy,
    Documents,
}

/// File > New's choices.
pub struct NewDoc {
    name: String,
    w: u32,
    h: u32,
    bg: [f64; 3],
}

const SIZES: &[(&str, u32, u32)] = &[
    ("Photo (3:2)", 6000, 4000),
    ("4K screen", 3840, 2160),
    ("Full HD", 1920, 1080),
    ("Portrait post (4:5)", 1080, 1350),
    ("Square", 2048, 2048),
    ("A4 at 300 ppi", 2480, 3508),
];
const BACKGROUNDS: &[(&str, [f64; 3])] = &[("White", [1.0, 1.0, 1.0]), ("Black", [0.0, 0.0, 0.0]), ("Grey", [0.502, 0.502, 0.502])];

#[derive(Default)]
pub struct Docs {
    pub cmd: Option<FileCmd>,
    pub new_doc: Option<NewDoc>,
}

/// Asks for a picture or a Photoshop file (Windows' own file picker).
fn pick_file() -> Option<PathBuf> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let exts: Vec<&str> = flightroom_core::photolib::JPEG_EXTS
            .iter()
            .chain(flightroom_core::formats::IMAGE_EXTS)
            .map(|e| e.trim_start_matches('.'))
            .collect();
        rfd::FileDialog::new().set_title("Open a picture or Photoshop file").add_filter("Pictures and Photoshop files", &exts).pick_file()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        std::env::var_os("FR4_PICK_FILE").map(PathBuf::from)
    }
}

/// The documents in Retouch's folder, newest first, and where `path` is among them.
fn documents(path: Option<&Path>) -> Result<(Vec<flightroom_core::library::Photo>, usize), String> {
    let dir = folder()?;
    let mut list: Vec<_> = flightroom_core::library::scan_photos(&dir, false)?
        .into_iter()
        .filter(|p| flightroom_core::psd::is_psd(&flightroom_core::photolib::ext_of(&p.id)))
        .collect();
    list.sort_by(|a, b| b.modified.cmp(&a.modified));
    let same = |a: &str, b: &Path| std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(x, y)| x == y);
    let at = path.and_then(|p| list.iter().position(|x| same(&x.id, p))).unwrap_or(0);
    Ok((list, at))
}

impl Develop {
    /// Opens a document in Retouch (with the folder's other documents beside it).
    pub(super) fn open_document(&mut self, sh: &mut Shared, path: &Path) {
        match documents(Some(path)) {
            Ok((list, at)) if !list.is_empty() => {
                self.rt.on = true;
                self.mk.on = false;
                sh.pending = Some(crate::library_view::Action::Develop { list, at });
            }
            Ok(_) => sh.say("The Retouch folder has no documents yet".into()),
            Err(e) => sh.say(e),
        }
    }

    #[cfg(test)]
    pub fn test_file(&mut self, what: &str) {
        self.docs.cmd = Some(match what {
            "new" => FileCmd::New,
            "copy" => FileCmd::Copy,
            "docs" => FileCmd::Documents,
            _ => FileCmd::Open,
        });
    }

    /// Carries out what the File menu asked for.
    pub(super) fn file_cmd(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        let Some(cmd) = self.docs.cmd.take() else { return };
        match cmd {
            FileCmd::New => self.docs.new_doc = Some(NewDoc { name: "Untitled".into(), w: 1920, h: 1080, bg: [1.0, 1.0, 1.0] }),
            FileCmd::Open => {
                if let Some(f) = pick_file() {
                    match import(&f) {
                        Ok(p) => self.open_document(sh, &p),
                        Err(e) => sh.say(format!("Couldn't open {}: {e}", f.display())),
                    }
                }
            }
            FileCmd::Documents => match documents(None) {
                Ok((list, _)) if !list.is_empty() => {
                    self.rt.on = true;
                    sh.pending = Some(crate::library_view::Action::Develop { list, at: 0 });
                }
                Ok(_) => sh.say("No Retouch documents yet: make one with File > New document".into()),
                Err(e) => sh.say(e),
            },
            FileCmd::Copy => {
                let Some(o) = &self.open else { return };
                let file = flightroom_core::library::photo_file(&o.id).to_string();
                let stem = Path::new(&file).file_stem().map_or("Untitled".into(), |s| s.to_string_lossy().to_string());
                let edited = self.undo.len() > 0 || !o.s.layers.is_empty() || self.list.get(self.cur).is_some_and(|p| p.developed);
                // A picture without edits is copied as it is; a RAW or an edited photo is developed first (full size).
                if !o.raw_file && !edited {
                    match import(Path::new(&file)) {
                        Ok(p) => self.open_document(sh, &p),
                        Err(e) => sh.say(format!("Couldn't copy it into Retouch: {e}")),
                    }
                } else {
                    let mut s = o.s.clone();
                    s.layers.clear();
                    let id = o.id.clone();
                    sh.say("Developing the photo for Retouch…".into());
                    self.engine(ctx).send(super::engine::Job::ToDocument { id, s: Box::new(s), name: stem });
                }
            }
        }
    }

    /// File > New: name, size and background colour.
    pub(super) fn new_doc_dialog(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        let Some(mut d) = self.docs.new_doc.take() else { return };
        let mut keep = true;
        let mut make = false;
        egui::Window::new("New document")
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center() - egui::vec2(200.0, 180.0))
            .default_width(400.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(280.0));
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for &(label, w, h) in SIZES {
                        if ui.selectable_label(d.w == w && d.h == h, format!("{label}  {w} × {h}")).clicked() {
                            (d.w, d.h) = (w, h);
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Width");
                    ui.add(egui::DragValue::new(&mut d.w).range(1..=30000).speed(4.0));
                    if ui.small_button("⇄").on_hover_text("Swap width and height").clicked() {
                        (d.w, d.h) = (d.h, d.w);
                    }
                    ui.label("Height");
                    ui.add(egui::DragValue::new(&mut d.h).range(1..=30000).speed(4.0));
                    ui.label(widgets::dim("px"));
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Background");
                    for &(label, c) in BACKGROUNDS {
                        if ui.selectable_label(d.bg == c, label).clicked() {
                            d.bg = c;
                        }
                    }
                    let mut c = [d.bg[0] as f32, d.bg[1] as f32, d.bg[2] as f32];
                    if ui.color_edit_button_rgb(&mut c).on_hover_text("Pick a colour").changed() {
                        d.bg = c.map(|v| v as f64);
                    }
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if widgets::primary(ui, "Create").clicked() {
                        make = true;
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            keep = false;
        }
        if make {
            match new_document(&d.name, d.w as usize, d.h as usize, d.bg) {
                Ok(p) => self.open_document(sh, &p),
                Err(e) => sh.say(e),
            }
            return;
        }
        if keep {
            self.docs.new_doc = Some(d);
        }
    }

    /// Retouch with no photo open: start a document.
    pub(super) fn retouch_empty(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.3);
                ui.label(egui::RichText::new("Start something in Retouch").font(crate::theme::semibold(18.0)).color(TEXT));
                ui.add_space(6.0);
                ui.label(widgets::dim(
                    "Start from a blank document, or open a picture or a Photoshop file. Retouch works on a copy and saves it as a Photoshop file as you go; the original is never changed.",
                ));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space((ui.available_width() / 2.0 - 260.0).max(0.0));
                    if widgets::primary(ui, "New document…").clicked() {
                        self.docs.cmd = Some(FileCmd::New);
                    }
                    if widgets::button(ui, "Open a picture or Photoshop file…").clicked() {
                        self.docs.cmd = Some(FileCmd::Open);
                    }
                    if widgets::button(ui, "Your Retouch documents").clicked() {
                        self.docs.cmd = Some(FileCmd::Documents);
                    }
                });
            });
        });
    }
}
