//! Placing pictures in Retouch, as Photoshop does: File > Place Embedded, a
//! photo dragged from the filmstrip onto the picture or the Layers panel, or
//! files dropped on the window from Explorer. Each one becomes a picture layer
//! ("image", 3.x raster.js), sized to fit 80% of the document and centred where
//! it was dropped, with Free Transform on it to size it.
//!
//! Plain pictures (JPEG, PNG, WebP, GIF, BMP) are read as they are (PNG keeps
//! its see-through parts). RAW files and photos from the filmstrip are developed
//! with their edits first; Photoshop files give their flattened picture. All of
//! it happens on a thread of its own, so a big RAW never holds up the window.

use super::Develop;
use flightroom_core::library::{self, Photo};
use flightroom_core::photolib::{ext_of, JPEG_EXTS, RAW_EXTS};
use flightroom_engine::retouch as rx;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

/// The longest side a placed picture is kept at (as 3.x's loadPlaced).
const EDGE: u32 = 4096;
/// Pictures read as they are, without developing.
const PLAIN: &[&str] = &[".jpg", ".jpeg", ".jpe", ".png", ".webp", ".gif", ".bmp"];

/// A filmstrip photo being dragged (its place in the filmstrip's list).
#[derive(Clone, Copy)]
pub struct StripDrag(pub usize);
/// A layer being dragged in the Layers panel.
pub struct LayerDrag(pub String);

/// What's let go on this widget, when it's of this kind. egui's own
/// dnd_release_payload throws the payload away when it's another kind.
fn let_go<T: std::any::Any + Send + Sync>(resp: &egui::Response) -> Option<std::sync::Arc<T>> {
    resp.dnd_hover_payload::<T>()?;
    resp.dnd_release_payload::<T>()
}

impl StripDrag {
    pub fn dropped(resp: &egui::Response) -> Option<std::sync::Arc<Self>> {
        let_go(resp)
    }
}

impl LayerDrag {
    pub fn dropped(resp: &egui::Response) -> Option<std::sync::Arc<Self>> {
        let_go(resp)
    }
}

/// Where a layer goes in the Layers panel.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Above(String),
    Below(String),
    /// At the top of a group.
    Into(String),
    /// At the very bottom, just above the developed photo.
    Bottom,
}

/// Where a placed picture goes.
#[derive(Clone, Debug)]
pub enum Drop {
    /// The middle of the document, above the active layer (File > Place, Explorer).
    Middle,
    /// Centred on this spot (fractions of the upright photo), above the active layer.
    At([f64; 2]),
    /// In the Layers panel, centred.
    Layer(Target),
}

pub enum Src {
    File(PathBuf),
    Photo(Box<Photo>),
    /// A picture from the clipboard (straight RGBA).
    Pixels(u32, u32, Vec<u8>),
}

pub struct Placed {
    pub name: String,
    /// "asset:<hash>.<ext>" (raster.rs).
    pub src: String,
    pub w: u32,
    pub h: u32,
    pub drop: Drop,
}

pub enum Msg {
    Done(Placed),
    Failed(String),
    /// Nothing more to come.
    End,
}

/// Pictures being got ready, and how many are left.
pub struct Placing {
    pub rx: Receiver<Msg>,
    /// The photo or document they're for: never placed in another one opened meanwhile.
    pub doc: String,
    pub left: usize,
}

/// Whether Place takes this file.
pub fn placeable(path: &Path) -> bool {
    let e = ext_of(&path.to_string_lossy());
    PLAIN.contains(&e.as_str()) || RAW_EXTS.contains(&e.as_str()) || flightroom_core::formats::IMAGE_EXTS.contains(&e.as_str())
}

fn stem(name: &str) -> String {
    let n = Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if n.is_empty() { "Placed picture".into() } else { n }
}

/// Gets the pictures ready on a thread of its own.
pub fn start(items: Vec<(Src, Drop)>, doc: String, ctx: egui::Context) -> Placing {
    let (tx, rx) = channel();
    let left = items.len();
    let _ = std::thread::Builder::new().name("place".into()).spawn(move || {
        let send = |m: Msg| {
            let _ = tx.send(m);
            ctx.request_repaint();
        };
        // Plain files first (quick), then everything that's developed, on one graphics device.
        let mut develop: Vec<(PathBuf, Option<String>, String, Drop)> = Vec::new();
        for (src, drop) in items {
            match src {
                Src::File(path) => {
                    let name = stem(&path.to_string_lossy());
                    let e = ext_of(&path.to_string_lossy());
                    if PLAIN.contains(&e.as_str()) {
                        match plain(&path) {
                            Ok((src, w, h)) => send(Msg::Done(Placed { name, src, w, h, drop })),
                            Err(err) => send(Msg::Failed(format!("Couldn't place {name}: {err}"))),
                        }
                    } else if flightroom_core::psd::is_psd(&e) {
                        send(match flattened(&path) {
                            Ok((src, w, h)) => Msg::Done(Placed { name, src, w, h, drop }),
                            Err(err) => Msg::Failed(format!("Couldn't place {name}: {err}")),
                        });
                    } else {
                        develop.push((path, None, name, drop));
                    }
                }
                Src::Pixels(w, h, px) => {
                    let img = image::RgbaImage::from_raw(w, h, px).ok_or_else(|| "bad picture".to_string());
                    send(match img.and_then(|i| keep_image(image::DynamicImage::ImageRgba8(i))) {
                        Ok((src, w, h)) => Msg::Done(Placed { name: "Pasted picture".into(), src, w, h, drop }),
                        Err(err) => Msg::Failed(format!("Couldn't paste the picture: {err}")),
                    });
                }
                Src::Photo(p) => {
                    let name = match p.copy {
                        Some(c) => format!("{} Copy {c}", stem(&p.name)),
                        None => stem(&p.name),
                    };
                    let file = PathBuf::from(p.raw.clone().unwrap_or_else(|| library::photo_file(&p.id).to_string()));
                    if flightroom_core::psd::is_psd(&ext_of(&file.to_string_lossy())) {
                        // A Retouch document: the picture it last saved.
                        send(match flattened(&file) {
                            Ok((src, w, h)) => Msg::Done(Placed { name, src, w, h, drop }),
                            Err(err) => Msg::Failed(format!("Couldn't place {name}: {err}")),
                        });
                    } else {
                        let sidecar = library::read_sidecar(Path::new(&p.sidecar)).ok().flatten();
                        develop.push((file, sidecar, name, drop));
                    }
                }
            }
        }
        if !develop.is_empty() {
            let jobs = develop.iter().map(|(f, s, _, _)| (f.clone(), s.clone())).collect();
            super::engine::develop_pictures(jobs, EDGE as f64, |i, r| {
                let (_, _, name, drop) = &develop[i];
                match r.and_then(|(w, h, rgb)| keep_rgb(w, h, &rgb).map(|src| (src, w, h))) {
                    Ok((src, w, h)) => send(Msg::Done(Placed { name: name.clone(), src, w, h, drop: drop.clone() })),
                    Err(err) => send(Msg::Failed(format!("Couldn't place {name}: {err}"))),
                }
            });
        }
        send(Msg::End);
    });
    Placing { rx, doc, left }
}

pub(super) fn keep_rgb(w: u32, h: u32, rgb: &[u8]) -> Result<String, String> {
    let mut out = Vec::with_capacity(rgb.len() / 6);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, 95);
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
    let (w16, h16) = (u16::try_from(w).map_err(|_| "too big")?, u16::try_from(h).map_err(|_| "too big")?);
    enc.encode(rgb, w16, h16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    flightroom_engine::raster::add_asset(&out, "jpg")
}

pub(super) fn keep_rgba(w: u32, h: u32, rgba: &[u8]) -> Result<String, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive).write_image(rgba, w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
    flightroom_engine::raster::add_asset(&out, "png")
}

/// A JPEG, PNG, WebP, GIF or BMP: turned upright, made smaller when it's huge,
/// kept as a JPEG unless it has see-through pixels (then a PNG). A JPEG that's
/// already upright and small enough is kept byte for byte.
fn plain(path: &Path) -> Result<(String, u32, u32), String> {
    use image::ImageDecoder;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let reader = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let jpeg = reader.format() == Some(image::ImageFormat::Jpeg);
    let mut dec = reader.into_decoder().map_err(|e| e.to_string())?;
    let orient = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(dec).map_err(|e| e.to_string())?;
    let upright = orient == image::metadata::Orientation::NoTransforms;
    img.apply_orientation(orient);
    let (w, h) = (img.width(), img.height());
    if jpeg && upright && w.max(h) <= EDGE {
        return Ok((flightroom_engine::raster::add_asset(&bytes, "jpg")?, w, h));
    }
    keep_image(img)
}

/// Made smaller when it's huge; a PNG when it has see-through pixels, else a JPEG.
fn keep_image(mut img: image::DynamicImage) -> Result<(String, u32, u32), String> {
    let (w, h) = (img.width(), img.height());
    if w.max(h) > EDGE {
        let k = EDGE as f64 / w.max(h) as f64;
        img = img.resize_exact(((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1), image::imageops::FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let see_through = rgba.as_raw().chunks_exact(4).any(|p| p[3] < 250);
    let src = if see_through {
        keep_rgba(w, h, rgba.as_raw())?
    } else {
        let rgb: Vec<u8> = rgba.as_raw().chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        keep_rgb(w, h, &rgb)?
    };
    Ok((src, w, h))
}

/// A Photoshop file's flattened picture (what Photoshop or Retouch last saved).
fn flattened(path: &Path) -> Result<(String, u32, u32), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let doc = flightroom_core::psd::Doc::parse(&bytes)?;
    let rgb16 = doc.merged()?;
    let (w, h) = (doc.w, doc.h);
    let mut rgb: Vec<u8> = rgb16.iter().map(|&v| ((v as u32 * 255 + 32767) / 65535) as u8).collect();
    let (mut w, mut h) = (w as u32, h as u32);
    if w.max(h) > EDGE {
        let img = image::RgbImage::from_raw(w, h, rgb).ok_or("bad picture")?;
        let k = EDGE as f64 / w.max(h) as f64;
        let (nw, nh) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
        rgb = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle).into_raw();
        (w, h) = (nw, nh);
    }
    Ok((keep_rgb(w, h, &rgb)?, w, h))
}

/// Where a picture goes: fitting inside 80% of the document, centred on `c`
/// (3.x placeRect), as fractions of the upright photo.
pub fn place_rect(w: f64, h: f64, ow: f64, oh: f64, c: [f64; 2]) -> [f64; 4] {
    let k = ((ow * 0.8) / w.max(1.0)).min((oh * 0.8) / h.max(1.0));
    let (pw, ph) = (w * k / ow, h * k / oh);
    [c[0] - pw / 2.0, c[1] - ph / 2.0, c[0] + pw / 2.0, c[1] + ph / 2.0]
}

// --- moving layers in the Layers panel -------------------------------------------------

/// The layers with `id` (and a group's layers with it) moved to `to`; None when it can't go there.
pub fn move_layer(layers: &[Value], id: &str, to: &Target) -> Option<Vec<Value>> {
    let target = match to {
        Target::Above(t) | Target::Below(t) | Target::Into(t) => Some(t.as_str()),
        Target::Bottom => None,
    };
    if target == Some(id) {
        return None;
    }
    // Never into itself.
    if let Some(t) = target {
        if rx::in_group(layers, id).iter().any(|l| l["id"].as_str() == Some(t)) {
            return None;
        }
    }
    let mut tree = super::retouch::tree_of(layers);
    let mut slot = take(&mut tree, id);
    slot.as_ref()?;
    if let Target::Bottom = to {
        let mut n = slot.take()?;
        set_parent(&mut n.l, None);
        tree.push(n);
    } else if !put(&mut tree, &mut slot, to, None) {
        return None;
    }
    Some(super::retouch::flatten_tree(tree))
}

fn set_parent(l: &mut Value, p: Option<&str>) {
    match p {
        Some(p) => l["parent"] = json!(p),
        None => {
            if let Some(o) = l.as_object_mut() {
                o.remove("parent");
            }
        }
    }
}

fn take(nodes: &mut Vec<super::retouch::Node>, id: &str) -> Option<super::retouch::Node> {
    if let Some(i) = nodes.iter().position(|n| n.l["id"].as_str() == Some(id)) {
        return Some(nodes.remove(i));
    }
    nodes.iter_mut().find_map(|n| take(&mut n.kids, id))
}

fn put(nodes: &mut Vec<super::retouch::Node>, slot: &mut Option<super::retouch::Node>, to: &Target, parent: Option<&str>) -> bool {
    let (t, into) = match to {
        Target::Above(t) | Target::Below(t) => (t.as_str(), false),
        Target::Into(t) => (t.as_str(), true),
        Target::Bottom => return false,
    };
    if let Some(i) = nodes.iter().position(|n| n.l["id"].as_str() == Some(t)) {
        let Some(mut n) = slot.take() else { return false };
        if into {
            set_parent(&mut n.l, Some(t));
            nodes[i].kids.insert(0, n);
        } else {
            set_parent(&mut n.l, parent);
            let at = if matches!(to, Target::Above(_)) { i } else { i + 1 };
            nodes.insert(at, n);
        }
        return true;
    }
    for k in nodes.iter_mut() {
        let id = k.l["id"].as_str().map(String::from);
        if put(&mut k.kids, slot, to, id.as_deref()) {
            return true;
        }
    }
    false
}

impl Develop {
    /// Starts placing pictures (nothing open: says so).
    pub(super) fn place(&mut self, items: Vec<(Src, Drop)>, ctx: &egui::Context) {
        if items.is_empty() {
            return;
        }
        let Some(doc) = self.open.as_ref().filter(|o| o.problem.is_none()).map(|o| o.id.clone()) else {
            self.rt.toast = Some("Open or start a document first, then place pictures in it".into());
            return;
        };
        let n = items.len();
        self.rt.toast = Some(if n == 1 { "Placing the picture…".into() } else { format!("Placing {n} pictures…") });
        self.rt.placing.push(start(items, doc, ctx.clone()));
    }

    /// File > Place Embedded: asks for pictures (Windows' own file picker).
    pub(super) fn place_files(&mut self, ctx: &egui::Context) {
        #[cfg(any(windows, target_os = "macos"))]
        let picked: Vec<PathBuf> = {
            let exts: Vec<&str> = JPEG_EXTS.iter().chain(flightroom_core::formats::IMAGE_EXTS).chain(RAW_EXTS).map(|e| e.trim_start_matches('.')).collect();
            rfd::FileDialog::new().set_title("Place Embedded").add_filter("Pictures, RAW and Photoshop files", &exts).pick_files().unwrap_or_default()
        };
        #[cfg(not(any(windows, target_os = "macos")))]
        let picked: Vec<PathBuf> = {
            let _ = JPEG_EXTS;
            std::env::var("FR4_PLACE_FILES").map(|v| v.split('|').filter(|s| !s.is_empty()).map(PathBuf::from).collect()).unwrap_or_default()
        };
        let items = picked.into_iter().filter(|p| placeable(p)).map(|p| (Src::File(p), Drop::Middle)).collect();
        self.place(items, ctx);
    }

    /// Files dropped on the window from Explorer.
    pub(super) fn place_dropped(&mut self, ctx: &egui::Context) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if files.is_empty() {
            return;
        }
        let (ok, not): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|p| placeable(p));
        if ok.is_empty() {
            self.rt.toast = Some(format!("{} can't be placed: only pictures, RAW and Photoshop files", not[0].file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
            return;
        }
        self.place(ok.into_iter().map(|p| (Src::File(p), Drop::Middle)).collect(), ctx);
    }

    /// Ctrl+V with a picture on the clipboard.
    pub(super) fn place_clipboard(&mut self, img: &egui::ColorImage, ctx: &egui::Context) {
        let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
        self.place(vec![(Src::Pixels(img.size[0] as u32, img.size[1] as u32, px), Drop::Middle)], ctx);
    }

    /// A filmstrip photo dropped on the picture or the Layers panel.
    pub(super) fn place_from_strip(&mut self, k: usize, drop: Drop, ctx: &egui::Context) {
        let Some(p) = self.list.get(k).cloned() else { return };
        self.place(vec![(Src::Photo(Box::new(p)), drop)], ctx);
    }

    /// Takes the pictures that are ready, each as a layer of its own.
    pub(super) fn poll_place(&mut self) {
        if self.rt.placing.is_empty() {
            return;
        }
        // Another photo is open now: what was on its way isn't for it.
        let open = self.open.as_ref().map(|o| o.id.clone());
        if open.is_some() {
            self.rt.placing.retain(|p| Some(&p.doc) == open.as_ref());
        } else {
            return;
        }
        let mut ready = Vec::new();
        let mut fails = Vec::new();
        self.rt.placing.retain_mut(|p| loop {
            match p.rx.try_recv() {
                Ok(Msg::Done(d)) => {
                    p.left = p.left.saturating_sub(1);
                    ready.push(d);
                }
                Ok(Msg::Failed(e)) => {
                    p.left = p.left.saturating_sub(1);
                    fails.push(e);
                }
                Ok(Msg::End) | Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
                Err(std::sync::mpsc::TryRecvError::Empty) => break true,
            }
        });
        let n = ready.len();
        for (i, d) in ready.into_iter().enumerate() {
            self.put_placed(d, i + 1 == n && self.placing_left() == 0);
        }
        if let Some(e) = fails.into_iter().next() {
            self.rt.toast = Some(e);
        }
    }

    pub(super) fn placing_left(&self) -> usize {
        self.rt.placing.iter().map(|p| p.left).sum()
    }

    fn put_placed(&mut self, d: Placed, transform: bool) {
        if self.open.is_none() {
            return;
        }
        if self.rt.xform.is_some() {
            self.commit_transform();
        }
        let (ow, oh) = (self.rt.ow, self.rt.oh);
        let c = match d.drop {
            Drop::At([u, v]) => [u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)],
            _ => [0.5, 0.5],
        };
        let [x0, y0, x1, y1] = place_rect(d.w as f64, d.h as f64, ow, oh, c);
        let image = json!({ "src": d.src, "w": d.w, "h": d.h, "x0": x0, "y0": y0, "x1": x1, "y1": y1 });
        // In the Layers panel: next to the layer it was dropped on.
        if let Drop::Layer(Target::Above(t) | Target::Below(t)) = &d.drop {
            self.rt.active = Some(t.clone());
        }
        let l = self.new_layer_value(Some(d.name), "image", json!({ "image": image }));
        let id = l["id"].as_str().unwrap_or("").to_string();
        let to = match &d.drop {
            Drop::Layer(t) => Some(t.clone()),
            _ => None,
        };
        let mut l = l;
        if let Some(Target::Below(_) | Target::Into(_) | Target::Bottom) = &to {
            // Put where it was dropped in one undo step.
            let mut next = self.layers_pub().to_vec();
            next.push(l.clone());
            if let Some(moved) = to.as_ref().and_then(|t| move_layer(&next, &id, t)) {
                self.change(move |s| s.layers = moved, true);
                self.rt.active = Some(id.clone());
                self.rt.edit_mask = false;
                l = Value::Null;
            }
        }
        if !l.is_null() {
            self.insert_layer(l);
        }
        if transform {
            self.start_transform();
            self.rt.toast = Some("Placed. Drag the handles to size it, Enter to finish".into());
        }
    }

    /// Moves a layer in the Layers panel (one undo step).
    pub(super) fn move_layer_to(&mut self, id: &str, to: &Target) {
        if let Some(next) = move_layer(self.layers_pub(), id, to) {
            if next != self.layers_pub() {
                self.change(move |s| s.layers = next, true);
            }
        }
    }
}

#[cfg(test)]
impl Develop {
    pub(crate) fn test_place_files(&mut self, ctx: &egui::Context) {
        self.place_files(ctx);
    }

    pub(crate) fn test_tool(&mut self, t: &'static str) {
        self.rt.tool = t;
    }

    pub(crate) fn has_selection(&self) -> bool {
        self.rt.selection.is_some()
    }

    pub(crate) fn placing_now(&self) -> usize {
        self.placing_left()
    }

    pub(crate) fn layer_names(&self) -> Vec<String> {
        self.layers_pub().iter().map(|l| format!("{}{}", l["name"].as_str().unwrap_or(""), l["parent"].as_str().map(|_| " (in group)").unwrap_or(""))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[Value]) -> Vec<(String, Option<String>)> {
        v.iter().map(|l| (l["id"].as_str().unwrap().to_string(), l["parent"].as_str().map(String::from))).collect()
    }

    fn l(id: &str, kind: &str, parent: Option<&str>) -> Value {
        let mut v = json!({ "id": id, "kind": kind });
        if let Some(p) = parent {
            v["parent"] = json!(p);
        }
        v
    }

    #[test]
    fn layers_move_like_photoshops_panel() {
        // Bottom first: a, then group g holding b and c (c on top), then d on top.
        let layers = vec![l("a", "pixel", None), l("b", "pixel", Some("g")), l("c", "pixel", Some("g")), l("g", "group", None), l("d", "pixel", None)];
        // d dragged below a: the bottom.
        let m = move_layer(&layers, "d", &Target::Below("a".into())).unwrap();
        assert_eq!(ids(&m)[0].0, "d");
        // a dragged above c: into the group, on top of it.
        let m = move_layer(&layers, "a", &Target::Above("c".into())).unwrap();
        assert_eq!(ids(&m), vec![("b".into(), Some("g".into())), ("c".into(), Some("g".into())), ("a".into(), Some("g".into())), ("g".into(), None), ("d".into(), None)]);
        // b dragged out above d: top of the stack, out of the group.
        let m = move_layer(&layers, "b", &Target::Above("d".into())).unwrap();
        assert_eq!(ids(&m).last().unwrap(), &("b".to_string(), None));
        // d into the group: its top.
        let m = move_layer(&layers, "d", &Target::Into("g".into())).unwrap();
        assert_eq!(ids(&m), vec![("a".into(), None), ("b".into(), Some("g".into())), ("c".into(), Some("g".into())), ("d".into(), Some("g".into())), ("g".into(), None)]);
        // The group moves with its layers.
        let m = move_layer(&layers, "g", &Target::Below("a".into())).unwrap();
        assert_eq!(ids(&m).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["b", "c", "g", "a", "d"]);
        // Never into itself.
        assert!(move_layer(&layers, "g", &Target::Above("b".into())).is_none());
        assert!(move_layer(&layers, "a", &Target::Above("a".into())).is_none());
        // Bottom.
        let m = move_layer(&layers, "c", &Target::Bottom).unwrap();
        assert_eq!(ids(&m)[0], ("c".to_string(), None));
    }

    #[test]
    fn placed_pictures_fit_and_centre() {
        let r = place_rect(4000.0, 2000.0, 6000.0, 4000.0, [0.5, 0.5]);
        // 80% of the width: 4800 px of 6000.
        assert!(((r[2] - r[0]) - 0.8).abs() < 1e-9);
        assert!(((r[0] + r[2]) / 2.0 - 0.5).abs() < 1e-9);
        let r = place_rect(100.0, 100.0, 1000.0, 1000.0, [0.25, 0.75]);
        assert!(((r[0] + r[2]) / 2.0 - 0.25).abs() < 1e-9 && ((r[1] + r[3]) / 2.0 - 0.75).abs() < 1e-9);
    }

    #[test]
    fn plain_pictures_are_kept_once() {
        let dir = std::env::temp_dir().join(format!("fr4-place-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        flightroom_engine::raster::set_asset_dir(dir.join("placed"));
        // A PNG with a see-through half stays a PNG.
        let mut img = image::RgbaImage::new(64, 32);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba([200, 100, 50, if x < 32 { 255 } else { 0 }]);
        }
        let f = dir.join("logo.png");
        img.save(&f).unwrap();
        let (src, w, h) = plain(&f).unwrap();
        assert!(src.starts_with("asset:") && src.ends_with(".png"), "{src}");
        assert_eq!((w, h), (64, 32));
        let back = image::load_from_memory(&flightroom_engine::raster::asset_bytes(&src).unwrap()).unwrap().to_rgba8();
        assert_eq!(back.get_pixel(40, 5)[3], 0);
        // The same file twice: one copy kept.
        let (again, _, _) = plain(&f).unwrap();
        assert_eq!(src, again);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
