//! Retouch layers drawn on top of the developed photo (3.x src/develop/compose.js),
//! on the graphics card, every time the photo is drawn. The developed photo
//! goes into a buffer first; then each layer is made in a layer buffer (its
//! strokes, a live copy of the photo, an adjustment of what's below, a
//! fill...), run through its filters, given its mask and layer styles, and
//! blended onto what's below (Photoshop's blend modes), the last one straight
//! into the target. Clones and heals draw the developed photo again, shifted
//! by their source offset, just inside their own small box, so they follow
//! every Develop change. Heals then even out the colour difference at their
//! edge with a smooth fill (push-pull pyramid), like a healing brush.
//!
//! The same draws with the same uniforms as 3.x, so the pictures match.

use crate::color::inv3;
use crate::gpu::{Blend, Data, Fmt, Gpu, Target, Tex, U};
use crate::render::{ap, gl_mat, mat, mm, Geometry, Logged, Mat, Renderer, Us, Uv};
use crate::retouch::*;
use serde_json::{json, Value};
use std::cell::OnceCell;

const MEM_CAP: u32 = 1024; // the heal fill is worked out at up to this size

fn kind_num(t: &str) -> f64 {
    match t {
        "paint" => 0.0,
        "erase" => 1.0,
        "clone" => 2.0,
        "heal" | "patch" => 3.0,
        "fill" => 4.0,
        "clear" => 5.0,
        "gradient" => 6.0,
        "dodge" => 8.0,
        "burn" => 9.0,
        "sponge" => 10.0,
        "blur" => 11.0,
        "sharpen" => 12.0,
        "smudge" => 13.0,
        "redeye" => 14.0,
        _ => 0.0,
    }
}
fn grad_num(s: &str) -> f64 {
    match s {
        "radial" => 1.0,
        "angle" => 2.0,
        "reflected" => 3.0,
        "diamond" => 4.0,
        _ => 0.0,
    }
}
fn bevel_num(s: &str) -> f64 {
    match s {
        "outer" => 1.0,
        "emboss" => 2.0,
        "pillow" => 3.0,
        _ => 0.0,
    }
}
const STYLE_KEYS: [&str; 10] = ["shadow", "glow", "innerShadow", "innerGlow", "satin", "pattern", "gradient", "overlay", "stroke", "bevel"];

// Full-size buffers per output size, each made the first time it's needed.
const ACC0: usize = 0;
const SRC: usize = 2;
const LAYER: usize = 3;
const TMP: usize = 4;
const SNAP: usize = 5;
const MASK: usize = 6;
const GMASK: usize = 7;
const CLIPA: usize = 8;
const FXA: usize = 9;
const FXB: usize = 10;
const COV: usize = 11;

struct Set {
    w: u32,
    h: u32,
    b: [OnceCell<Target>; 12],
    /// Two buffers at 1/2, 1/4 ... 1/32 of the size, for big blurs.
    small: [OnceCell<[Target; 2]>; 6],
}

impl Set {
    fn t(&self, gpu: &Gpu, i: usize) -> &Target {
        self.b[i].get_or_init(|| gpu.target(self.w, self.h, Fmt::Rgba8, false))
    }
    fn small(&self, gpu: &Gpu, f: u32) -> &[Target; 2] {
        self.small[f.trailing_zeros() as usize].get_or_init(|| {
            let (w, h) = (1u32.max(self.w.div_ceil(f)), 1u32.max(self.h.div_ceil(f)));
            [gpu.target(w, h, Fmt::Rgba8, false), gpu.target(w, h, Fmt::Rgba8, false)]
        })
    }
}

/// Where a blur's result is.
#[derive(Clone, Copy)]
enum Buf {
    Main(usize),
    Small(u32, usize),
}

#[derive(Clone, Copy)]
struct Blurred {
    at: Buf,
    w: u32,
    h: u32,
    f: u32,
}

/// How a layer is drawn onto the output.
#[derive(Clone)]
struct Ctx {
    w: u32,
    h: u32,
    ow: f64,
    oh: f64,
    ori2out: Mat,
    out2ori: Mat,
    /// output px per oriented px
    k: f64,
    moved: bool,
}

impl Ctx {
    fn u_out2ori(&self) -> Uv<'static> {
        Uv::W(gl_mat(&self.out2ori))
    }
    fn u_ori2out(&self) -> Uv<'static> {
        Uv::W(gl_mat(&self.ori2out))
    }
    fn ori_size(&self) -> Uv<'static> {
        Uv::V(vec![self.ow, self.oh])
    }
    fn out_size(&self) -> Uv<'static> {
        Uv::V(vec![self.w as f64, self.h as f64])
    }
}

/// Draws the developed photo into a target; with a matrix, mapped by it (output px -> oriented px) instead.
/// `op`: the op (or layer) it's drawn for, which may have a sharper part of the photo of its own.
pub type Base<'b, 'g> = dyn FnMut(&mut Renderer<'g>, &Target, Option<Mat>, Option<&str>) + 'b;

/// Saving a document (3.x psdsave.js): each wanted layer's own pixels and mask,
/// and the masks of wanted groups, read back as they're drawn.
#[derive(Default)]
pub struct Capture {
    /// layer id -> slot
    pub px: std::collections::HashMap<String, usize>,
    pub mask: std::collections::HashMap<String, usize>,
    /// Groups whose masks are wanted (drawn on their own).
    pub groups: Vec<Value>,
    /// (a mask?, slot, RGBA of the whole target, bottom row first)
    pub got: Vec<(bool, usize, Vec<u8>)>,
}

#[derive(Default)]
pub struct Composer {
    pub capture: Option<Capture>,
    sets: Vec<Set>,
    sels: Vec<(String, Tex)>,
    luts: Vec<(String, Tex)>,
    /// Text, shape and placed-picture layers as drawn (key, picture, where it sits).
    rasters: Vec<(String, Tex, [f64; 4])>,
    /// Pattern Overlay pictures.
    pats: Vec<(String, Tex)>,
    pyr: OnceCell<(Vec<Target>, Vec<Target>)>,
    cur: usize,
}

fn f(x: f64) -> Uv<'static> {
    Uv::F(x)
}
fn vv(a: &[f64]) -> Uv<'static> {
    Uv::V(a.to_vec())
}
fn tx(t: &Target) -> Uv<'_> {
    Uv::T(&t.tex)
}

impl Composer {
    fn take_set(&mut self, gpu: &Gpu, w: u32, h: u32) -> Set {
        let _ = gpu;
        if let Some(i) = self.sets.iter().position(|s| s.w == w && s.h == h) {
            return self.sets.remove(i);
        }
        Set { w, h, b: Default::default(), small: Default::default() }
    }

    fn put_set(&mut self, t: Set) {
        self.sets.push(t);
        // screen, refinement, histogram, preview, thumbnail
        while self.sets.len() > 5 {
            self.sets.remove(0);
        }
    }

    /// The developed photo with `layers` (already renderLayers'd) on top, into `target`.
    pub fn render<'g>(&mut self, r: &mut Renderer<'g>, base: &mut Base<'_, 'g>, layers: &[Value], geo: &Geometry, out2ori: &Mat, target: &Target) {
        let gpu = r.gpu;
        let (w, h) = (target.w, target.h);
        let mut t = self.take_set(gpu, w, h);
        let ori2out = inv3(out2ori);
        let ctx = Ctx { w, h, ow: geo.ow, oh: geo.oh, ori2out, out2ori: *out2ori, k: ori2out[0].hypot(ori2out[3]), moved: false };
        gpu.set_scissor(None);
        self.cur = 0;
        base(r, t.t(gpu, ACC0), None, None);
        for (li, layer) in layers.iter().enumerate() {
            let lc = layer_ctx(&ctx, &layer["tf"]);
            let masked = layer["mask"].is_object() && !truthy(&layer["mask"], "off");
            self.content(r, base, layer, &mut t, &lc);
            if masked {
                self.draw_mask(r, base, layer, &mut t, &lc);
            }
            let last = li == layers.len() - 1;
            self.finish(r, layer, &mut t, &ctx, &lc, if last { Some(target) } else { None }, last, layers.get(li + 1));
        }
        // Saving a document: the masks of groups (drawn on their own).
        let groups = self.capture.as_ref().map(|c| c.groups.clone()).unwrap_or_default();
        for g in &groups {
            let m = &g["mask"];
            let v = num(m, "base", 1.0);
            gpu.set_scissor(None);
            gpu.clear(t.t(gpu, GMASK), [v, v, v, 1.0]);
            let lc = layer_ctx(&ctx, &Value::Null);
            for op in ops(m) {
                self.draw_op(r, base, op, &mut t, &lc, GMASK);
            }
            self.take(gpu, &t, GMASK, g, true);
        }
        gpu.set_scissor(None);
        self.put_set(t);
    }

    fn acc<'a>(&self, gpu: &Gpu, t: &'a Set) -> &'a Target {
        t.t(gpu, ACC0 + self.cur)
    }

    fn sel_tex(&mut self, gpu: &Gpu, sel: &Value, ctx: &Ctx) -> usize {
        let k = 1f64.min(4096f64.min(gpu.max_tex as f64) / ctx.ow.max(ctx.oh));
        let (w, h) = (8f64.max((ctx.ow * k + 0.5).floor()) as u32, 8f64.max((ctx.oh * k + 0.5).floor()) as u32);
        let key = format!("{w}x{h}|{}x{}|{sel}", ctx.ow, ctx.oh);
        if let Some(i) = self.sels.iter().position(|(k, _)| *k == key) {
            return i;
        }
        let a = selection_alpha(sel, w, h, ctx.ow, ctx.oh);
        let px: Vec<u8> = a.iter().flat_map(|v| [255, 255, 255, *v]).collect();
        let tex = gpu.tex(Fmt::Rgba8, w, h, Some(Data::U8(&px)));
        self.sels.push((key, tex));
        if self.sels.len() > 12 {
            self.sels.remove(0);
        }
        self.sels.len() - 1
    }

    fn lut_tex(&mut self, r: &Renderer, adj: &Value) -> Option<usize> {
        let key = adj.to_string();
        if let Some(i) = self.luts.iter().position(|(k, _)| *k == key) {
            return Some(i);
        }
        let (w, h, data) = adjustment_lut(adj)?;
        r.note(Logged::Data { tex: (w, h, Fmt::Rgba8), rect: [0, 0, w, h], data: data.iter().map(|v| *v as f32).collect() });
        let tex = r.gpu.tex(Fmt::Rgba8, w, h, Some(Data::U8(&data)));
        self.luts.push((key, tex));
        if self.luts.len() > 16 {
            self.luts.remove(0);
        }
        Some(self.luts.len() - 1)
    }

    /// A layer's own pixels into the layer buffer.
    fn content<'g>(&mut self, r: &mut Renderer<'g>, base: &mut Base<'_, 'g>, layer: &Value, t: &mut Set, lc: &Ctx) {
        let gpu = r.gpu;
        let kind = kind_of(layer);
        let fd = &layer["fillDef"];
        let solid = kind == "fill" && st(fd, "type") != "gradient";
        let c = if solid { Some(nums(fd, "color", &[0.0, 0.0, 0.0])) } else { None };
        gpu.set_scissor(None);
        gpu.clear(t.t(gpu, LAYER), match &c {
            Some(c) => [c[0], c[1], c[2], 1.0],
            None => [0.0; 4],
        });
        match kind {
            "photo" => {
                base(r, t.t(gpu, LAYER), Some(lc.out2ori), None);
                if lc.moved {
                    gpu.set_blend(Some(Blend::Multiply));
                    r.draw("inside", t.t(gpu, LAYER), &vec![("uOut2Ori", lc.u_out2ori()), ("uOriSize", lc.ori_size())]);
                    gpu.set_blend(None);
                }
            }
            "stretch" if layer["stretch"].is_object() => {
                let s = &layer["stretch"];
                let sl = stretch_line(s, lc.ow, lc.oh);
                base(r, t.t(gpu, LAYER), Some(mm(&stretch_map(s, lc.ow, lc.oh), &lc.out2ori)), layer["id"].as_str());
                gpu.set_blend(Some(Blend::Multiply));
                r.draw("stretch", t.t(gpu, LAYER), &vec![("uOut2Ori", lc.u_out2ori()), ("uS", vv(&[if sl.col { 1.0 } else { 0.0 }, sl.line, sl.a0, sl.a1]))]);
                gpu.set_blend(None);
            }
            "stamp" => blit(gpu, self.acc(gpu, t), t.t(gpu, LAYER)),
            "adjust" if layer["adj"].is_object() => {
                let (ty, p) = adjustment_uniforms(&layer["adj"]);
                let lut = self.lut_tex(r, &layer["adj"]);
                let back = self.acc(gpu, t);
                let lut_t = lut.map_or(&back.tex, |i| &self.luts[i].1);
                r.draw("adj", t.t(gpu, LAYER), &vec![("uBack", tx(back)), ("uAdj", f(ty)), ("uP", Uv::V(p)), ("uLut", Uv::T(lut_t))]);
            }
            "fill" if st(fd, "type") == "gradient" => {
                let mut op = json!({ "t": "gradient", "opacity": 100 });
                if let Some(g) = fd["g"].as_object() {
                    for (k, v) in g {
                        op[k] = v.clone();
                    }
                }
                self.draw_op(r, base, &op, t, lc, LAYER);
            }
            "text" | "shape" | "image" if layer[kind].is_object() => {
                let Some(i) = self.raster_of(gpu, layer, lc) else {
                    // Not drawn yet (a picture still to come): just its strokes.
                    for op in ops(layer) {
                        self.draw_op(r, base, op, t, lc, LAYER);
                    }
                    return;
                };
                gpu.set_blend(Some(Blend::Over));
                let (tex, rect) = (&self.rasters[i].1, self.rasters[i].2);
                let tt = || Uv::T(tex);
                r.draw("op", t.t(gpu, LAYER), &vec![
                    ("uKind", f(7.0)),
                    ("uImg", tt()),
                    ("uImgRect", vv(&rect)),
                    ("uOpacity", f(1.0)),
                    ("uUseCov", f(0.0)),
                    ("uUseSel", f(0.0)),
                    ("uOut2Ori", lc.u_out2ori()),
                    ("uOriSize", lc.ori_size()),
                    ("uCov", tt()),
                    ("uSrcTex", tt()),
                    ("uMem", tt()),
                    ("uSel", tt()),
                    ("uSnap", tt()),
                    ("uBack", tt()),
                ]);
                gpu.set_blend(None);
            }
            _ => {}
        }
        for op in ops(layer) {
            self.draw_op(r, base, op, t, lc, LAYER);
        }
    }

    /// A Pattern Overlay's picture as a texture (None if it can't be read).
    fn pat_tex(&mut self, gpu: &Gpu, src: &str) -> Option<usize> {
        let key = format!("{}|{}", src.len(), &src[src.len().saturating_sub(120)..]);
        if let Some(i) = self.pats.iter().position(|(k, _)| *k == key) {
            return Some(i);
        }
        let (w, h, data) = crate::raster::picture_rgba(src)?;
        self.pats.push((key, gpu.tex(Fmt::Rgba8, w, h, Some(Data::U8(&data)))));
        if self.pats.len() > 8 {
            self.pats.remove(0);
        }
        Some(self.pats.len() - 1)
    }

    /// A text, shape or placed-picture layer drawn at about the size it's shown
    /// (in steps, so zooming doesn't draw it again every frame).
    fn raster_of(&mut self, gpu: &Gpu, l: &Value, lc: &Ctx) -> Option<usize> {
        let step = 1.25f64.powf((lc.k.max(1e-3).ln() / 1.25f64.ln()).ceil());
        let kind = kind_of(l);
        let what = if kind == "image" {
            let src = st(&l["image"], "src");
            let mut im = l["image"].clone();
            im["src"] = json!(format!("{}{}", src.len(), &src[src.len().saturating_sub(120)..]));
            im
        } else {
            l[kind].clone()
        };
        let key = format!("{kind}|{what}|{step:.4}|{}x{}", lc.ow, lc.oh);
        if let Some(i) = self.rasters.iter().position(|(k, ..)| *k == key) {
            let hit = self.rasters.remove(i);
            self.rasters.push(hit);
            return Some(self.rasters.len() - 1);
        }
        // Pictures (a Photoshop document's layers among them) up to 8192 px, so they keep their detail in an export.
        let max = (if kind == "image" { 8192 } else { 4096 }).min(gpu.max_tex) as f64;
        let (pm, rect) = crate::raster::rasterize(l, lc.ow, lc.oh, step, max)?;
        let tex = gpu.tex(Fmt::Rgba8, pm.width(), pm.height(), Some(Data::U8(pm.data())));
        self.rasters.push((key, tex, rect));
        if self.rasters.len() > 24 {
            self.rasters.remove(0);
        }
        Some(self.rasters.len() - 1)
    }

    /// A layer mask into the mask buffer: reveal or hide all, then its strokes, fills and gradients.
    fn draw_mask<'g>(&mut self, r: &mut Renderer<'g>, base: &mut Base<'_, 'g>, layer: &Value, t: &mut Set, lc: &Ctx) {
        let gpu = r.gpu;
        let m = &layer["mask"];
        let v = num(m, "base", 1.0);
        gpu.set_scissor(None);
        gpu.clear(t.t(gpu, MASK), [v, v, v, 1.0]);
        for op in ops(m) {
            self.draw_op(r, base, op, t, lc, MASK);
        }
        self.take(gpu, t, MASK, layer, true);
        // The masks of the groups it's in, multiplied in.
        for g in layer["groupMasks"].as_array().map_or(&[][..], |a| a.as_slice()) {
            let gv = num(g, "base", 1.0);
            gpu.clear(t.t(gpu, GMASK), [gv, gv, gv, 1.0]);
            for op in ops(g) {
                self.draw_op(r, base, op, t, lc, GMASK);
            }
            gpu.set_blend(Some(Blend::Multiply));
            r.draw("maskMul", t.t(gpu, MASK), &vec![("uTex", tx(t.t(gpu, GMASK)))]);
            gpu.set_blend(None);
        }
    }

    /// Saving a document: a layer's pixels or mask, read back when wanted.
    fn take(&mut self, gpu: &Gpu, t: &Set, buf: usize, layer: &Value, mask: bool) {
        let Some(c) = self.capture.as_mut() else { return };
        let id = layer["id"].as_str().unwrap_or("");
        let Some(&slot) = (if mask { c.mask.get(id) } else { c.px.get(id) }) else { return };
        let tg = t.t(gpu, buf);
        let px = gpu.read_u8(tg, 0, 0, tg.w, tg.h);
        c.got.push((mask, slot, px));
    }

    fn tex_of<'a>(&self, gpu: &Gpu, t: &'a Set, b: Buf) -> &'a Tex {
        match b {
            Buf::Main(i) => &t.t(gpu, i).tex,
            Buf::Small(f, i) => &t.small(gpu, f)[i].tex,
        }
    }

    /// Filters, mask feather and layer styles, then the layer onto what's below.
    #[allow(clippy::too_many_arguments)]
    fn finish(&mut self, r: &mut Renderer, layer: &Value, t: &mut Set, ctx: &Ctx, lc: &Ctx, target: Option<&Target>, last: bool, next: Option<&Value>) {
        let gpu = r.gpu;
        gpu.set_scissor(None);
        for fl in layer["filters"].as_array().map_or(&[][..], |a| a.as_slice()) {
            if on(fl) {
                self.filter(r, fl, t, ctx);
            }
        }
        // Saving a document: each layer's own pixels; a hidden layer is drawn for them, but not shown.
        self.take(gpu, t, LAYER, layer, false);
        if truthy(layer, "_ghost") {
            if last {
                gpu.blit(self.acc(gpu, t), target.unwrap(), false);
            }
            return;
        }
        let mask = &layer["mask"];
        let masked = mask.is_object() && !truthy(mask, "off");
        let l = ctx.ow.max(ctx.oh);
        if masked && n0(mask, "feather") > 0.0 {
            let b = self.blur(r, t, Buf::Main(MASK), n0(mask, "feather") * l * lc.k * 0.5, 0.0, None);
            let mut us: Us = vec![("uTex", tx(t.t(gpu, MASK))), ("uBlur", Uv::T(self.tex_of(gpu, t, b.at))), ("uFx", f(1.0)), ("uOutSize", ctx.out_size())];
            us.push(blur_scale(&b, ctx));
            us.extend([("uUseSel", f(0.0)), ("uSel", tx(t.t(gpu, MASK)))]);
            r.draw("fx", t.t(gpu, TMP), &us);
            t.b.swap(MASK, TMP);
        }
        let density = if masked { num(mask, "density", 100.0) / 100.0 } else { 0.0 };
        let clip = truthy(layer, "clip");
        let style = &layer["style"];
        let sty = |k: &str| if style.is_object() && !truthy(style, "hidden") { &style[k] } else { &Value::Null };
        let fill = num(layer, "fill", 100.0) / 100.0;
        let opacity = n0(layer, "opacity") / 100.0;
        let blend = st(layer, "blend").to_string();
        // The base of a clipping group: its shape, for the layers clipped to it.
        if next.is_some_and(|n| truthy(n, "clip")) && !clip {
            let (lt, mt) = (t.t(gpu, LAYER), t.t(gpu, MASK));
            r.draw("clipa", t.t(gpu, CLIPA), &vec![
                ("uTex", tx(lt)),
                ("uMask", tx(if masked { mt } else { lt })),
                ("uUseMask", f(if masked { 1.0 } else { 0.0 })),
                ("uDensity", f(density)),
                ("uOpacity", f(opacity)),
            ]);
        }
        // One layer (or effect) onto what's below.
        let comp = |me: &mut Composer, t: &Set, src: Buf, mode: &str, op: f64, fin: bool| {
            let back = me.acc(gpu, t);
            let out = if fin { target.unwrap() } else { t.t(gpu, ACC0 + 1 - me.cur) };
            let lt = me.tex_of(gpu, t, src);
            r.draw("comp", out, &vec![
                ("uBack", tx(back)),
                ("uLayer", Uv::T(lt)),
                ("uMode", f(blend_index(mode))),
                ("uOpacity", f(op)),
                ("uMask", Uv::T(if masked { &t.t(gpu, MASK).tex } else { lt })),
                ("uUseMask", f(if masked { 1.0 } else { 0.0 })),
                ("uDensity", f(density)),
                ("uClip", Uv::T(if clip { &t.t(gpu, CLIPA).tex } else { lt })),
                ("uUseClip", f(if clip { 1.0 } else { 0.0 })),
                ("uOut2Ori", ctx.u_out2ori()),
                ("uOriSize", ctx.ori_size()),
            ]);
            if !fin {
                me.cur = 1 - me.cur;
            }
        };
        if !STYLE_KEYS.iter().any(|k| on(sty(k))) {
            comp(self, t, Buf::Main(LAYER), &blend, opacity * fill, last);
            return;
        }
        let lin = |dx: f64, dy: f64| {
            let (a, o) = (ap(&ctx.ori2out, dx, dy), ap(&ctx.ori2out, 0.0, 0.0));
            [a[0] - o[0], a[1] - o[1]]
        };
        let shift = |sh: &Value| {
            let ang = num(sh, "angle", 120.0).to_radians();
            lin(-ang.cos() * n0(sh, "distance") * l, ang.sin() * n0(sh, "distance") * l)
        };
        // Shadows and glows go under the layer, each with its own blend mode.
        for fx in ["shadow", "glow"] {
            let sh = sty(fx);
            if !on(sh) {
                continue;
            }
            let b = self.blur(r, t, Buf::Main(LAYER), 0.01f64.max(n0(sh, "size") * l * ctx.k * 0.5), 0.0, None);
            let mut us: Us = vec![("uTex", Uv::T(self.tex_of(gpu, t, b.at))), ("uOff", vv(&if fx == "shadow" { shift(sh) } else { [0.0, 0.0] })), ("uOutSize", ctx.out_size())];
            us.push(blur_scale(&b, ctx));
            us.extend([("uColor", Uv::V(nums(sh, "color", &[0.0, 0.0, 0.0]))), ("uGain", f(if fx == "shadow" { 1.0 } else { 2.0 } + n0(sh, "spread") / 20.0))]);
            r.draw("shade", t.t(gpu, FXA), &us);
            let mode = match sh["blend"].as_str() {
                Some(m) if !m.is_empty() => m,
                _ => if fx == "shadow" { "multiply" } else { "screen" },
            };
            comp(self, t, Buf::Main(FXA), mode, (opacity * n0(sh, "opacity")) / 100.0, false);
        }
        // The stroke's shape (ends in snap), then inner glow and inner shadow over it in tmp.
        let dil = if on(sty("stroke")) { Some(self.dilate(r, t, LAYER, 0.5f64.max(n0(sty("stroke"), "size") * l * ctx.k))) } else { None };
        let mut inner = false;
        for fx in ["innerGlow", "innerShadow"] {
            let sh = sty(fx);
            if !on(sh) {
                continue;
            }
            let b = self.blur(r, t, Buf::Main(LAYER), 0.01f64.max(n0(sh, "size") * l * ctx.k * 0.5), 0.0, None);
            if inner {
                gpu.set_blend(Some(Blend::Over));
            }
            let mut us: Us = vec![("uTex", tx(t.t(gpu, LAYER))), ("uBlur", Uv::T(self.tex_of(gpu, t, b.at))), ("uOff", vv(&if fx == "innerShadow" { shift(sh) } else { [0.0, 0.0] })), ("uOutSize", ctx.out_size())];
            us.push(blur_scale(&b, ctx));
            us.extend([("uColor", Uv::V(nums(sh, "color", &[0.0, 0.0, 0.0]))), ("uGain", f(1.0 + n0(sh, "choke") / 20.0)), ("uOpacity", f(n0(sh, "opacity") / 100.0))]);
            r.draw("inner", t.t(gpu, TMP), &us);
            gpu.set_blend(None);
            inner = true;
        }
        // Gradient Overlay: across the layer's box (the whole photo for a photo layer), at its angle.
        let gr = sty("gradient");
        let (mut g0, mut g1) = ([0.0, 0.0], [0.0, 0.0]);
        if on(gr) {
            let mut untf = layer.clone();
            untf["tf"] = Value::Null;
            let bx = layer_bounds(&untf, ctx.ow, ctx.oh).unwrap_or([0.0, 0.0, ctx.ow, ctx.oh]);
            let (cx, cy, ang) = ((bx[0] + bx[2]) / 2.0, (bx[1] + bx[3]) / 2.0, num(gr, "angle", 90.0).to_radians());
            let (dx, dy) = (ang.cos(), -ang.sin());
            let radial = st(gr, "style") == "radial";
            let ext = if radial { (bx[2] - bx[0]).hypot(bx[3] - bx[1]) / 2.0 } else { dx.abs() * (bx[2] - bx[0]) / 2.0 + dy.abs() * (bx[3] - bx[1]) / 2.0 };
            g0 = ap(&lc.ori2out, if radial { cx } else { cx - dx * ext }, if radial { cy } else { cy - dy * ext });
            g1 = ap(&lc.ori2out, cx + dx * ext, cy + dy * ext);
        }
        let rev = truthy(gr, "reverse");
        let (c0, c1) = (nums(gr, "c0", &[0.0, 0.0, 0.0]), nums(gr, "c1", &[1.0, 1.0, 1.0]));
        let pt = sty("pattern");
        let pat = if on(pt) { pt["src"].as_str().filter(|s| !s.is_empty()).and_then(|src| self.pat_tex(gpu, src)) } else { None };
        let tile = if pat.is_some() {
            let sc = num(pt, "scale", 100.0) / 100.0;
            let d = |k: &str| { let v = n0(pt, k); if v == 0.0 { 64.0 } else { v } };
            [1f64.max(d("w") * sc), 1f64.max(d("h") * sc)]
        } else {
            [1.0, 1.0]
        };
        let lt = t.t(gpu, LAYER);
        let stroke = sty("stroke");
        let ov = sty("overlay");
        r.draw("style", t.t(gpu, FXB), &vec![
            ("uUsePat", f(if pat.is_some() { 1.0 } else { 0.0 })),
            ("uPat", Uv::T(pat.map_or(&lt.tex, |i| &self.pats[i].1))),
            ("uPatA", f(num(pt, "opacity", 100.0) / 100.0)),
            ("uPatTile", vv(&[tile[0], tile[1], n0(pt, "x") * tile[0], n0(pt, "y") * tile[1]])),
            ("uOut2Ori", lc.u_out2ori()),
            ("uTex", tx(lt)),
            ("uDil", Uv::T(dil.map_or(&lt.tex, |d| self.tex_of(gpu, t, d.at)))),
            ("uInner", tx(if inner { t.t(gpu, TMP) } else { lt })),
            ("uUseInner", f(if inner { 1.0 } else { 0.0 })),
            ("uOutSize", ctx.out_size()),
            ("uScale", vv(&[1.0, 1.0])),
            ("uFill", f(fill)),
            ("uUseStroke", f(if dil.is_some() { 1.0 } else { 0.0 })),
            ("uStrokeC", Uv::V(nums(stroke, "color", &[0.0, 0.0, 0.0]))),
            ("uStrokeA", f(num(stroke, "opacity", 100.0) / 100.0)),
            ("uUseOverlay", f(if on(ov) { 1.0 } else { 0.0 })),
            ("uOverlayC", Uv::V(nums(ov, "color", &[1.0, 0.0, 0.0]))),
            ("uOverlayA", f(num(ov, "opacity", 100.0) / 100.0)),
            ("uUseGrad", f(if on(gr) { 1.0 } else { 0.0 })),
            ("uG0", vv(&g0)),
            ("uG1", vv(&g1)),
            ("uGC0", Uv::V(if rev { c1.clone() } else { c0.clone() })),
            ("uGC1", Uv::V(if rev { c0 } else { c1 })),
            ("uGradA", f(num(gr, "opacity", 100.0) / 100.0)),
            ("uGradRadial", f(if st(gr, "style") == "radial" { 1.0 } else { 0.0 })),
        ]);
        // Satin and Bevel & Emboss: laid on top of the layer, each with its own blend mode.
        let mut post: Vec<(&str, &Value)> = Vec::new();
        if on(sty("satin")) {
            post.push(("satin", sty("satin")));
        }
        if on(sty("bevel")) {
            post.push(("hi", sty("bevel")));
            post.push(("lo", sty("bevel")));
        }
        comp(self, t, Buf::Main(FXB), &blend, opacity, last && post.is_empty());
        let mut bev: Option<Blurred> = None;
        let n = post.len();
        for (i, (fx, v)) in post.into_iter().enumerate() {
            let fin = last && i == n - 1;
            let sm = |k: &str, d: &str| match v[k].as_str() {
                Some(m) if !m.is_empty() => m.to_string(),
                _ => d.to_string(),
            };
            if fx == "satin" {
                let b = self.blur(r, t, Buf::Main(LAYER), 0.01f64.max(n0(v, "size") * l * ctx.k * 0.5), 0.0, None);
                let mut us: Us = vec![("uTex", tx(t.t(gpu, LAYER))), ("uBlur", Uv::T(self.tex_of(gpu, t, b.at))), ("uOff", vv(&shift(v))), ("uOutSize", ctx.out_size())];
                us.push(blur_scale(&b, ctx));
                us.extend([("uColor", Uv::V(nums(v, "color", &[0.0, 0.0, 0.0]))), ("uInvert", f(if v["invert"] == Value::Bool(false) { 0.0 } else { 1.0 })), ("uOpacity", f(n0(v, "opacity") / 100.0))]);
                r.draw("satin", t.t(gpu, TMP), &us);
                comp(self, t, Buf::Main(TMP), &sm("blend", "multiply"), opacity, fin);
                continue;
            }
            let size = 0.5f64.max(n0(v, "size") * l * ctx.k);
            let b = match bev {
                Some(b) => b,
                None => {
                    let b = self.blur(r, t, Buf::Main(LAYER), 0.5f64.max(size * 0.5 + n0(v, "soften") * l * ctx.k * 0.5), 0.0, None);
                    bev = Some(b);
                    b
                }
            };
            let ang = num(v, "angle", 120.0).to_radians();
            let ld = lin(ang.cos(), -ang.sin());
            let nn = { let x = ld[0].hypot(ld[1]); if x == 0.0 { 1.0 } else { x } };
            let hi = fx == "hi";
            let mut us: Us = vec![("uTex", tx(t.t(gpu, LAYER))), ("uBlur", Uv::T(self.tex_of(gpu, t, b.at))), ("uOutSize", ctx.out_size())];
            us.push(blur_scale(&b, ctx));
            us.extend([
                ("uLight", vv(&[ld[0] / nn, ld[1] / nn])),
                ("uColor", Uv::V(if hi { nums(v, "hiColor", &[1.0, 1.0, 1.0]) } else { nums(v, "loColor", &[0.0, 0.0, 0.0]) })),
                ("uStyle", f(bevel_num(st(v, "style")))),
                ("uDepth", f(size * num(v, "depth", 100.0) / 100.0)),
                ("uAlt", f(num(v, "altitude", 30.0).to_radians())),
                ("uWhich", f(if hi { 0.0 } else { 1.0 })),
                ("uOpacity", f(if hi { num(v, "hiOpacity", 75.0) } else { num(v, "loOpacity", 75.0) } / 100.0)),
                ("uDown", f(if truthy(v, "down") { 1.0 } else { 0.0 })),
            ]);
            r.draw("bevel", t.t(gpu, TMP), &us);
            comp(self, t, Buf::Main(TMP), &if hi { sm("hiBlend", "screen") } else { sm("loBlend", "multiply") }, opacity, fin);
        }
    }

    /// src blurred (sigma in output px; mode 0 Gaussian, 1 box, 2 max, 3 min;
    /// dir: along one direction only). Big blurs are worked out on a smaller copy.
    fn blur(&mut self, r: &Renderer, t: &Set, src: Buf, sigma: f64, mode: f64, dir: Option<[f64; 2]>) -> Blurred {
        let gpu = r.gpu;
        let mut fct = 1u32;
        if mode < 2.0 {
            while sigma / fct as f64 > 12.0 && fct < 32 {
                fct *= 2;
            }
        }
        let mut from = src;
        let pair: [Buf; 2] = if fct > 1 {
            // Halving step by step keeps every pixel counted.
            let mut g = 2;
            while g <= fct {
                let a = &t.small(gpu, g)[0];
                let fr: &Target = match from {
                    Buf::Main(i) => t.t(gpu, i),
                    Buf::Small(ff, i) => &t.small(gpu, ff)[i],
                };
                blit_linear(gpu, fr, a);
                from = Buf::Small(g, 0);
                g *= 2;
            }
            [Buf::Small(fct, 0), Buf::Small(fct, 1)]
        } else {
            [Buf::Main(FXA), Buf::Main(FXB)]
        };
        let same = |a: Buf, b: Buf| match (a, b) {
            (Buf::Main(x), Buf::Main(y)) => x == y,
            (Buf::Small(f1, x), Buf::Small(f2, y)) => f1 == f2 && x == y,
            _ => false,
        };
        let tgt = |b: Buf| -> &Target {
            match b {
                Buf::Main(i) => t.t(gpu, i),
                Buf::Small(ff, i) => &t.small(gpu, ff)[i],
            }
        };
        let mut cur = from;
        let dirs: Vec<[f64; 2]> = match dir {
            Some(d) => vec![d],
            None => vec![[1.0, 0.0], [0.0, 1.0]],
        };
        for d in dirs {
            let out = if same(cur, pair[0]) { pair[1] } else { pair[0] };
            let ot = tgt(out);
            r.draw("fxBlur", ot, &vec![("uTex", tx(tgt(cur))), ("uDir", vv(&d)), ("uSize", vv(&[ot.w as f64, ot.h as f64])), ("uSigma", f(sigma / fct as f64)), ("uMode", f(mode))]);
            cur = out;
        }
        let ct = tgt(cur);
        Blurred { at: cur, w: ct.w, h: ct.h, f: fct }
    }

    /// src's shape grown by r output px (an octagon, near enough round).
    fn dilate(&mut self, r: &Renderer, t: &Set, src: usize, rad: f64) -> Blurred {
        let gpu = r.gpu;
        let (a, b) = (rad * (std::f64::consts::SQRT_2 - 1.0), rad * (2.0 - std::f64::consts::SQRT_2) * 0.5);
        let pair = [TMP, SNAP];
        let mut cur = src;
        for (d, rr) in [([1.0, 0.0], a), ([0.0, 1.0], a), ([1.0, 1.0], b), ([1.0, -1.0], b)] {
            let out = if cur == pair[0] { pair[1] } else { pair[0] };
            let ot = t.t(gpu, out);
            r.draw("fxBlur", ot, &vec![("uTex", tx(t.t(gpu, cur))), ("uDir", vv(&d)), ("uSize", vv(&[ot.w as f64, ot.h as f64])), ("uSigma", f(0.5f64.max(rr))), ("uMode", f(2.0))]);
            cur = out;
        }
        let ct = t.t(gpu, cur);
        Blurred { at: Buf::Main(cur), w: ct.w, h: ct.h, f: 1 }
    }

    /// One filter on the layer buffer.
    fn filter(&mut self, r: &Renderer, fl: &Value, t: &mut Set, ctx: &Ctx) {
        let gpu = r.gpu;
        let plan = filter_plan(fl);
        let l = ctx.ow.max(ctx.oh);
        let b = if plan.blur != 0.0 {
            Some(self.blur(r, t, Buf::Main(LAYER), 0.05f64.max(plan.blur * ctx.k), 0.0, None))
        } else if plan.boxr != 0.0 {
            Some(self.blur(r, t, Buf::Main(LAYER), 0.5f64.max(plan.boxr * ctx.k), 1.0, None))
        } else if plan.max != 0.0 || plan.min != 0.0 {
            let rr = if plan.max != 0.0 { plan.max } else { plan.min };
            Some(self.blur(r, t, Buf::Main(LAYER), 0.5f64.max(rr * ctx.k), if plan.max != 0.0 { 2.0 } else { 3.0 }, None))
        } else if let Some((dist, deg)) = plan.motion {
            let a = deg.to_radians();
            let (p, o) = (ap(&ctx.ori2out, a.cos(), -a.sin()), ap(&ctx.ori2out, 0.0, 0.0));
            let v = [p[0] - o[0], p[1] - o[1]];
            let n = { let x = v[0].hypot(v[1]); if x == 0.0 { 1.0 } else { x } };
            Some(self.blur(r, t, Buf::Main(LAYER), 0.5f64.max(dist * ctx.k * 0.5), 1.0, Some([v[0] / n, v[1] / n])))
        } else {
            None
        };
        let sel = if fl["clip"].is_object() { Some(self.sel_tex(gpu, &fl["clip"], ctx)) } else { None };
        let c = nums(fl, "center", &[0.5, 0.5]);
        let lt = t.t(gpu, LAYER);
        let mut p = plan.p.clone();
        p.resize(4, 0.0);
        let mut us: Us = vec![("uTex", tx(lt)), ("uBlur", Uv::T(b.map_or(&lt.tex, |b| self.tex_of(gpu, t, b.at))))];
        us.push(match &b {
            Some(b) => blur_scale(b, ctx),
            None => ("uScale", vv(&[1.0, 1.0])),
        });
        us.extend([
            ("uSel", Uv::T(sel.map_or(&lt.tex, |i| &self.sels[i].1))),
            ("uOutSize", ctx.out_size()),
            ("uOriSize", ctx.ori_size()),
            ("uOut2Ori", ctx.u_out2ori()),
            ("uOri2Out", ctx.u_ori2out()),
            ("uFx", f(plan.fx)),
            ("uK", f(ctx.k)),
            ("uUseSel", f(if sel.is_some() { 1.0 } else { 0.0 })),
            ("uSeed", f(n0(fl, "seed"))),
            ("uP", Uv::V(p)),
            ("uFg", Uv::V(nums(fl, "fg", &[0.0, 0.0, 0.0]))),
            ("uBg", Uv::V(nums(fl, "bg", &[1.0, 1.0, 1.0]))),
            ("uCenter", vv(&[c[0] * ctx.ow, c[1] * ctx.oh, num(fl, "rad", 0.5) * l])),
        ]);
        r.draw("fx", t.t(gpu, TMP), &us);
        t.b.swap(LAYER, TMP);
    }

    /// Where an op draws on the output (px, y up): [x, y, w, h], or None when off it.
    fn out_rect(op: &Value, ctx: &Ctx, pad: f64) -> Option<[i32; 4]> {
        let (w, h) = (ctx.w as f64, ctx.h as f64);
        let Some(b) = op_bounds(op, ctx.ow, ctx.oh) else { return Some([0, 0, ctx.w as i32, ctx.h as i32]) };
        let p = [[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]]].map(|[x, y]| ap(&ctx.ori2out, x, y));
        let mn = |i: usize| p.iter().map(|q| q[i]).fold(f64::INFINITY, f64::min);
        let mx = |i: usize| p.iter().map(|q| q[i]).fold(f64::NEG_INFINITY, f64::max);
        let x0 = 0f64.max((mn(0) - pad).floor());
        let x1 = w.min((mx(0) + pad).ceil());
        let y0 = 0f64.max((mn(1) - pad).floor());
        let y1 = h.min((mx(1) + pad).ceil());
        (x1 > x0 && y1 > y0).then(|| [x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32])
    }

    /// One op onto dst (a layer or mask buffer); acc[cur] is what's under the layer.
    fn draw_op<'g>(&mut self, r: &mut Renderer<'g>, base: &mut Base<'_, 'g>, op: &Value, t: &mut Set, ctx: &Ctx, dst: usize) {
        let gpu = r.gpu;
        let ty = st(op, "t");
        let is_stroked = stroked(ty);
        let is_region = region(ty);
        if is_stroked && op["pts"].as_array().is_none_or(|p| p.is_empty()) {
            return;
        }
        let heal = ty == "heal" || ty == "patch";
        let rad = if is_stroked { n0(op, "size") * ctx.ow.max(ctx.oh) * ctx.k } else { 0.0 };
        let pad = if heal { 6f64.max(rad * 0.5) } else if matches!(ty, "blur" | "sharpen" | "smudge") { 4.0 + rad } else { 0.0 };
        let Some(rc) = Self::out_rect(op, ctx, pad) else { return };
        let sel = if op["clip"].is_object() { Some(self.sel_tex(gpu, &op["clip"], ctx)) } else { None };
        // Its coverage: dabs added up (flow builds up within a stroke; opacity caps it), or its selection.
        if is_stroked || is_region {
            gpu.set_scissor(Some(rc));
            gpu.clear(t.t(gpu, COV), [0.0; 4]);
            if is_stroked {
                let dabs = stroke_dabs(op, ctx.ow, ctx.oh);
                gpu.set_blend(Some(Blend::Over));
                let m = gl_mat(&ctx.ori2out);
                let size = [ctx.w as f32, ctx.h as f32];
                gpu.draw_dabs("dab", t.t(gpu, COV), &[
                    ("uOri2Out", U::V(&m)),
                    ("uOutSize", U::V(&size)),
                    ("uScale", U::F(ctx.k as f32)),
                    ("uHard", U::F(0.999f64.min(num(op, "hard", 100.0) / 100.0) as f32)),
                    ("uFlow", U::F((num(op, "flow", 100.0) / 100.0) as f32)),
                    ("uAlias", U::F(if truthy(op, "alias") { 1.0 } else { 0.0 })),
                ], &dabs);
                gpu.set_blend(None);
            } else if let Some(i) = sel {
                r.draw("covsel", t.t(gpu, COV), &vec![("uSel", Uv::T(&self.sels[i].1)), ("uOut2Ori", ctx.u_out2ori()), ("uOriSize", ctx.ori_size())]);
            }
        }
        // Clones and heals: the developed photo, shifted by the source offset, just in this box.
        if sourced(ty) {
            gpu.set_scissor(Some(rc));
            let m = mm(&mat(1.0, 0.0, n0(op, "dx") * ctx.ow, 0.0, 1.0, n0(op, "dy") * ctx.oh), &ctx.out2ori);
            base(r, t.t(gpu, SRC), Some(m), op["id"].as_str());
        }
        let mem = if heal { Some(self.heal(r, t, rc)) } else { None };
        if snapshot(ty) {
            blit(gpu, t.t(gpu, dst), t.t(gpu, SNAP));
        }
        gpu.set_scissor(Some(rc));
        gpu.set_blend(Some(if ty == "erase" || ty == "clear" { Blend::Erase } else if truthy(op, "keepAlpha") { Blend::KeepAlpha } else { Blend::Over }));
        let strength = num(op, "strength", 50.0) / 100.0;
        let src = t.t(gpu, SRC);
        let pyr_tex = mem.as_ref().map(|_| &self.pyr.get().unwrap().1[0].tex);
        let g = if ty == "gradient" { [n0(op, "x0") * ctx.ow, n0(op, "y0") * ctx.oh, n0(op, "x1") * ctx.ow, n0(op, "y1") * ctx.oh] } else { [0.0, 0.0, 1.0, 0.0] };
        r.draw("op", t.t(gpu, dst), &vec![
            ("uCov", tx(t.t(gpu, COV))),
            ("uSrcTex", tx(src)),
            ("uMem", Uv::T(pyr_tex.unwrap_or(&src.tex))),
            ("uSel", Uv::T(sel.map_or(&src.tex, |i| &self.sels[i].1))),
            ("uSnap", tx(t.t(gpu, SNAP))),
            ("uBack", tx(self.acc(gpu, t))),
            ("uImg", tx(src)),
            ("uKind", f(kind_num(ty))),
            ("uColor", Uv::V(nums(op, "color", &[0.0, 0.0, 0.0]))),
            ("uOpacity", f(num(op, "opacity", 100.0) / 100.0)),
            ("uK", f(ctx.k)),
            ("uUseCov", f(if is_stroked || is_region { 1.0 } else { 0.0 })),
            ("uUseSel", f(if sel.is_some() && !is_region { 1.0 } else { 0.0 })),
            ("uOut2Ori", ctx.u_out2ori()),
            ("uOriSize", ctx.ori_size()),
            ("uMemRect", vv(&match mem {
                Some((s, _, _)) => [rc[0] as f64, rc[1] as f64, s],
                None => [0.0, 0.0, 1.0],
            })),
            ("uMemSize", vv(&match mem {
                Some((_, w, h)) => [w as f64, h as f64],
                None => [1.0, 1.0],
            })),
            ("uMemCap", vv(&[MEM_CAP as f64, MEM_CAP as f64])),
            ("uG", vv(&g)),
            ("uGStyle", f(grad_num(st(op, "style")))),
            ("uC0", Uv::V(nums(op, "c0", &[0.0, 0.0, 0.0, 1.0]))),
            ("uC1", Uv::V(nums(op, "c1", &[1.0, 1.0, 1.0, 1.0]))),
            ("uP", vv(&[num(op, "range", 1.0), strength, if truthy(op, "protect") { 1.0 } else { 0.0 }, if ty == "smudge" { rad * strength * 1.2 } else { 0.0 }])),
        ]);
        gpu.set_blend(None);
    }

    /// The heal's colour correction for box rc: a smooth fill of the difference at its edge.
    /// Returns its scale and size (the fill is the pyramid's first level).
    fn heal(&mut self, r: &Renderer, t: &Set, rc: [i32; 4]) -> (f64, u32, u32) {
        let gpu = r.gpu;
        let (lv, fv) = self.pyr.get_or_init(|| {
            let (mut l, mut f) = (Vec::new(), Vec::new());
            let mut s = MEM_CAP;
            while s >= 1 {
                l.push(gpu.target(s, s, Fmt::Rgba16f, false));
                f.push(gpu.target(s, s, Fmt::Rgba16f, false));
                s >>= 1;
            }
            (l, f)
        });
        let scale = 1f64.min(MEM_CAP as f64 / rc[2].max(rc[3]) as f64);
        let mut sizes: Vec<[u32; 2]> = Vec::new();
        let (mut w, mut h) = (1u32.max((rc[2] as f64 * scale).ceil() as u32), 1u32.max((rc[3] as f64 * scale).ceil() as u32));
        for _ in 0..lv.len() {
            sizes.push([w, h]);
            if w == 1 && h == 1 {
                break;
            }
            w = 1u32.max(w.div_ceil(2));
            h = 1u32.max(h.div_ceil(2));
        }
        let n = sizes.len();
        let at = |i: usize| gpu.set_scissor(Some([0, 0, sizes[i][0] as i32, sizes[i][1] as i32]));
        at(0);
        r.draw("healL0", &lv[0], &vec![("uBack", tx(self.acc(gpu, t))), ("uSrcTex", tx(t.t(gpu, SRC))), ("uCov", tx(t.t(gpu, COV))), ("uMemRect", vv(&[rc[0] as f64, rc[1] as f64, scale]))]);
        for i in 1..n {
            at(i);
            r.draw("pull", &lv[i], &vec![("uTex", tx(&lv[i - 1])), ("uMax", vv(&[sizes[i - 1][0] as f64 - 1.0, sizes[i - 1][1] as f64 - 1.0]))]);
        }
        for i in (0..n).rev() {
            at(i);
            let top = i == n - 1;
            if top {
                r.draw("push", &fv[i], &vec![("uL", tx(&lv[i])), ("uUp", tx(&lv[i])), ("uUpSize", vv(&[1.0, 1.0])), ("uUpCap", vv(&[1.0, 1.0])), ("uTop", f(1.0))]);
            } else {
                r.draw("push", &fv[i], &vec![
                    ("uL", tx(&lv[i])),
                    ("uUp", tx(&fv[i + 1])),
                    ("uUpSize", vv(&[sizes[i + 1][0] as f64, sizes[i + 1][1] as f64])),
                    ("uUpCap", vv(&[fv[i + 1].w as f64, fv[i + 1].h as f64])),
                    ("uTop", f(0.0)),
                ]);
            }
        }
        (scale, sizes[0][0], sizes[0][1])
    }
}

fn blur_scale(b: &Blurred, ctx: &Ctx) -> (&'static str, Uv<'static>) {
    ("uScale", Uv::V(vec![ctx.w as f64 / b.f as f64 / b.w as f64, ctx.h as f64 / b.f as f64 / b.h as f64]))
}

fn blit(gpu: &Gpu, from: &Target, to: &Target) {
    gpu.blit(from, to, false);
}
fn blit_linear(gpu: &Gpu, from: &Target, to: &Target) {
    gpu.blit(from, to, true);
}

/// ctx for drawing a layer moved / turned / scaled by its transform.
fn layer_ctx(ctx: &Ctx, tf: &Value) -> Ctx {
    let Some(tf) = tf_of(tf) else { return ctx.clone() };
    let m = tf_px(&tf, ctx.ow, ctx.oh);
    let ori2out = mm(&ctx.ori2out, &[m[0], m[1], m[2], m[3], m[4], m[5], 0.0, 0.0, 1.0]);
    let out2ori = inv3(&ori2out);
    Ctx { ori2out, out2ori, k: ctx.k * tf_scale(&m), moved: true, ..ctx.clone() }
}
