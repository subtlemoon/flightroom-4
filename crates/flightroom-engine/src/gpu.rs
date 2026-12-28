//! The drawing layer on wgpu: the same calls as 3.x's WebGPU device
//! (src/develop/gpu/webgpu.js), so the renderer above it ports line for line.
//!
//! The shaders are the ones 3.x runs: src/develop/gpu/wgsl.gen.js (made by
//! tools/wgsl.mjs from the GLSL), read in at build time, so both versions
//! always draw with the same code. Targets keep WebGL's row order (row 0 is
//! the bottom of the picture), as in 3.x.

use half::f16;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const WGSL_GEN: &str = include_str!("../shaders/wgsl.gen.js");

const QUAD: &str = "@vertex fn main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  var p = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(p[i], 0.0, 1.0);
}";

// The engine's own small programs (as webgpu.js OWN): a picture scaled into a target.
const FR_BLIT: &str = "struct FrU { uDst: vec4f, frFlip: f32, frH: f32 }
@group(0) @binding(0) var<uniform> u: FrU;
@group(0) @binding(1) var uTex: texture_2d<f32>;
@group(0) @binding(2) var uTex_s: sampler;
@fragment fn main(@builtin(position) p: vec4f) -> @location(0) vec4f {
  let y = select(p.y, u.frH - p.y, u.frFlip > 0.5);
  return textureSampleLevel(uTex, uTex_s, (vec2f(p.x, y) - u.uDst.xy) / u.uDst.zw, 0.0);
}";

const FR_CLEAR: &str = "struct FrU { uColor: vec4f, frFlip: f32, frH: f32 }
@group(0) @binding(0) var<uniform> u: FrU;
@fragment fn main() -> @location(0) vec4f { return u.uColor; }";

/// A program as wgsl.gen.js describes it.
#[derive(Deserialize, Debug)]
struct ProgDef {
    frag: String,
    #[serde(default)]
    vert: Option<String>,
    size: u64,
    /// name -> [offset, type, count]
    uniforms: HashMap<String, (u32, String, u32)>,
    /// [name, binding, sampler binding, sampled (filterable)]
    textures: Vec<(String, u32, u32, bool)>,
    nearest: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Fmt {
    /// Three channels given, stored as RGBA half floats (alpha 1).
    Rgb16f,
    Rgba16f,
    Rgba32f,
    R32f,
    Rgba8,
}

impl Fmt {
    pub fn parse(s: &str) -> Option<Fmt> {
        Some(match s {
            "rgb16f" => Fmt::Rgb16f,
            "rgba16f" => Fmt::Rgba16f,
            "rgba32f" => Fmt::Rgba32f,
            "r32f" => Fmt::R32f,
            "rgba8" => Fmt::Rgba8,
            _ => return None,
        })
    }
    fn wgpu(self) -> wgpu::TextureFormat {
        match self {
            Fmt::Rgb16f | Fmt::Rgba16f => wgpu::TextureFormat::Rgba16Float,
            Fmt::Rgba32f => wgpu::TextureFormat::Rgba32Float,
            Fmt::R32f => wgpu::TextureFormat::R32Float,
            Fmt::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
        }
    }
    fn bpp(self) -> u32 {
        match self {
            Fmt::Rgb16f | Fmt::Rgba16f => 8,
            Fmt::Rgba32f => 16,
            Fmt::R32f => 4,
            Fmt::Rgba8 => 4,
        }
    }
    fn renderable(self) -> bool {
        matches!(self, Fmt::Rgb16f | Fmt::Rgba16f | Fmt::Rgba8)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Filter {
    Linear,
    Nearest,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Wrap {
    Clamp,
    Repeat,
}

/// Pixel data for an upload, as 3.x hands it over.
pub enum Data<'a> {
    /// Floats (converted to halves for 16-bit formats).
    F32(&'a [f32]),
    /// Half floats as bits (RGB for Rgb16f), uploaded as they are.
    Half(&'a [u16]),
    U8(&'a [u8]),
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A texture on the graphics card. Several handles can share one texture with
/// different sampling (as webgpu.js nearestView does).
#[derive(Clone)]
pub struct Tex {
    pub id: u64,
    pub w: u32,
    pub h: u32,
    pub fmt: Fmt,
    pub filter: Filter,
    pub wrap: Wrap,
    pub mips: bool,
    pub(crate) tex: Arc<wgpu::Texture>,
    pub(crate) view: wgpu::TextureView,
}

impl Tex {
    /// The same picture read without filtering (and without its smaller copies).
    pub fn nearest(&self) -> Tex {
        Tex { id: self.id, w: self.w, h: self.h, fmt: self.fmt, filter: Filter::Nearest, wrap: self.wrap, mips: false, tex: self.tex.clone(), view: self.view.clone() }
    }
}

/// Something drawn into: a texture and the view its passes write (mip level 0).
pub struct Target {
    pub tex: Tex,
    pub w: u32,
    pub h: u32,
    pub fmt: Fmt,
    attach: wgpu::TextureView,
}

/// A uniform's value for a draw.
pub enum U<'a> {
    F(f32),
    V(&'a [f32]),
    T(&'a Tex),
}

impl From<f32> for U<'_> {
    fn from(v: f32) -> Self {
        U::F(v)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Blend {
    Over,
    Multiply,
    Erase,
    KeepAlpha,
}

impl Blend {
    fn state(self) -> wgpu::BlendState {
        use wgpu::{BlendComponent as C, BlendFactor as F, BlendOperation as O};
        let c = |s, d| C { src_factor: s, dst_factor: d, operation: O::Add };
        match self {
            Blend::Over => wgpu::BlendState { color: c(F::One, F::OneMinusSrcAlpha), alpha: c(F::One, F::OneMinusSrcAlpha) },
            Blend::Multiply => wgpu::BlendState { color: c(F::Zero, F::Src), alpha: c(F::Zero, F::SrcAlpha) },
            Blend::Erase => wgpu::BlendState { color: c(F::Zero, F::OneMinusSrcAlpha), alpha: c(F::Zero, F::OneMinusSrcAlpha) },
            Blend::KeepAlpha => wgpu::BlendState { color: c(F::DstAlpha, F::OneMinusSrcAlpha), alpha: c(F::Zero, F::One) },
        }
    }
}

struct Program {
    def: ProgDef,
    frag: wgpu::ShaderModule,
    /// Brush dabs: the program's own vertex shader, fed one instance per dab.
    vert: Option<wgpu::ShaderModule>,
    group: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
}

const ARENA: u64 = 4 << 20; // uniforms for one batch of passes
const SLOT: u64 = 256; // dynamic offsets come in these steps

/// One graphics card, shared by every renderer (as 3.x's one GPUDevice).
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub max_tex: u32,
    pub adapter_name: String,
    quad: wgpu::ShaderModule,
    programs: HashMap<String, Program>,
    pipes: Mutex<HashMap<(String, wgpu::TextureFormat, Option<Blend>), wgpu::RenderPipeline>>,
    samplers: Mutex<HashMap<(Filter, Wrap, bool), wgpu::Sampler>>,
    state: Mutex<State>,
    arena: wgpu::Buffer,
}

struct State {
    enc: Option<wgpu::CommandEncoder>,
    cpu: Vec<u8>,
    off: u64,
    /// program -> its uniforms as last set (WebGL keeps them per program, and 3.x relies on it)
    shadow: HashMap<String, Vec<f32>>,
    blend: Option<Blend>,
    scissor: Option<[i32; 4]>,
}

fn parse_programs() -> HashMap<String, ProgDef> {
    let start = WGSL_GEN.find('{').expect("wgsl.gen.js");
    let end = WGSL_GEN.rfind('}').expect("wgsl.gen.js");
    let mut defs: HashMap<String, ProgDef> = serde_json::from_str(&WGSL_GEN[start..=end]).expect("wgsl.gen.js is JSON");
    defs.insert(
        "frBlit".into(),
        ProgDef {
            frag: FR_BLIT.into(),
            vert: None,
            size: 32,
            uniforms: [("uDst", 0, "vec4"), ("frFlip", 16, "float"), ("frH", 20, "float")].into_iter().map(|(n, o, t)| (n.to_string(), (o, t.to_string(), 0))).collect(),
            textures: vec![("uTex".into(), 1, 2, true)],
            nearest: 0,
        },
    );
    defs.insert(
        "frClear".into(),
        ProgDef {
            frag: FR_CLEAR.into(),
            vert: None,
            size: 32,
            uniforms: [("uColor", 0, "vec4"), ("frFlip", 16, "float"), ("frH", 20, "float")].into_iter().map(|(n, o, t)| (n.to_string(), (o, t.to_string(), 0))).collect(),
            textures: vec![],
            nearest: 0,
        },
    );
    defs
}

impl Gpu {
    /// The graphics card (a software one with `software`, for tests).
    pub fn new(software: bool) -> Result<Gpu, String> {
        pollster::block_on(Self::open(software))
    }

    async fn open(software: bool) -> Result<Gpu, String> {
        // The app's start-up picks the graphics setup that works on this PC and
        // passes it on in WGPU_BACKEND / WGPU_POWER_PREF / FR4_GPU_SOFTWARE.
        let software = software || std::env::var_os("FR4_GPU_SOFTWARE").is_some();
        let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
        let power_preference = wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::HighPerformance);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions { power_preference, force_fallback_adapter: software, compatible_surface: None, ..Default::default() })
            .await
            .map_err(|e| format!("no graphics card: {e}"))?;
        let info = adapter.get_info();
        let limits = adapter.limits();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("flightroom"),
                required_features: wgpu::Features::FLOAT32_FILTERABLE & adapter.features(),
                required_limits: wgpu::Limits { max_texture_dimension_2d: limits.max_texture_dimension_2d, ..wgpu::Limits::default() },
                ..Default::default()
            })
            .await
            .map_err(|e| format!("graphics card refused: {e}"))?;
        let quad = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("quad"), source: wgpu::ShaderSource::Wgsl(QUAD.into()) });
        let mut programs = HashMap::new();
        for (name, def) in parse_programs() {
            let vert = def.vert.as_ref().map(|v| device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(&name), source: wgpu::ShaderSource::Wgsl(v.as_str().into()) }));
            let frag = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(&name), source: wgpu::ShaderSource::Wgsl(def.frag.as_str().into()) });
            let vis = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
            let mut entries = vec![wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: vis,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: wgpu::BufferSize::new(def.size) },
                count: None,
            }];
            for (_, b, s, sampled) in &def.textures {
                entries.push(wgpu::BindGroupLayoutEntry {
                    binding: *b,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: *sampled }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                });
                entries.push(wgpu::BindGroupLayoutEntry {
                    binding: *s,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(if *sampled { wgpu::SamplerBindingType::Filtering } else { wgpu::SamplerBindingType::NonFiltering }),
                    count: None,
                });
            }
            if def.nearest > 0 {
                entries.push(wgpu::BindGroupLayoutEntry { binding: def.nearest, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering), count: None });
            }
            let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(&name), entries: &entries });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(&name), bind_group_layouts: &[Some(&group)], immediate_size: 0 });
            programs.insert(name, Program { def, frag, vert, group, layout });
        }
        let arena = device.create_buffer(&wgpu::BufferDescriptor { label: Some("uniforms"), size: ARENA, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Ok(Gpu {
            max_tex: device.limits().max_texture_dimension_2d,
            adapter_name: format!("{} ({:?})", info.name, info.backend),
            device,
            queue,
            quad,
            programs,
            pipes: Mutex::new(HashMap::new()),
            samplers: Mutex::new(HashMap::new()),
            state: Mutex::new(State { enc: None, cpu: vec![0; ARENA as usize], off: 0, shadow: HashMap::new(), blend: None, scissor: None }),
            arena,
        })
    }

    /// Whether a program of this name exists.
    pub fn has_program(&self, name: &str) -> bool {
        self.programs.contains_key(name)
    }

    // --- textures -----------------------------------------------------------------

    pub fn texture(&self, fmt: Fmt, w: u32, h: u32, data: Option<Data>, filter: Filter, wrap: Wrap, mips: bool) -> Tex {
        let levels = if mips { 32 - w.max(h).leading_zeros() } else { 1 };
        let mut usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC;
        if fmt.renderable() {
            usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt.wgpu(),
            usage,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let t = Tex { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), w, h, fmt, filter, wrap, mips, tex: Arc::new(tex), view };
        if let Some(d) = data {
            self.upload(&t, 0, 0, w, h, d);
        }
        t
    }

    /// A texture sampled with the usual (linear, clamped) filtering.
    pub fn tex(&self, fmt: Fmt, w: u32, h: u32, data: Option<Data>) -> Tex {
        self.texture(fmt, w, h, data, Filter::Linear, Wrap::Clamp, false)
    }

    pub fn target(&self, w: u32, h: u32, fmt: Fmt, mips: bool) -> Target {
        let tex = self.texture(fmt, w, h, None, Filter::Linear, Wrap::Clamp, mips);
        let attach = tex.tex.create_view(&wgpu::TextureViewDescriptor { base_mip_level: 0, mip_level_count: Some(1), ..Default::default() });
        Target { tex, w, h, fmt, attach }
    }

    /// Sends what was drawn so far before the queue writes data, so draws already made read the old data (as in WebGL).
    fn before_write(&self, st: &mut State) {
        if st.enc.is_some() {
            self.submit_locked(st);
        }
    }

    pub fn upload(&self, t: &Tex, x: u32, y: u32, w: u32, h: u32, data: Data) {
        if w == 0 || h == 0 {
            return;
        }
        let mut st = self.state.lock().unwrap();
        self.before_write(&mut st);
        drop(st);
        let n = (w * h) as usize;
        let bytes: Vec<u8> = match (t.fmt, data) {
            (Fmt::Rgb16f, Data::Half(d)) => {
                let one = f16::ONE.to_bits();
                let mut out = Vec::with_capacity(n * 8);
                for p in d[..n * 3].chunks_exact(3) {
                    for v in [p[0], p[1], p[2], one] {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
                out
            }
            (Fmt::Rgb16f, Data::F32(d)) => {
                let one = f16::ONE.to_bits();
                let mut out = Vec::with_capacity(n * 8);
                for p in d[..n * 3].chunks_exact(3) {
                    for v in [f16::from_f32(p[0]).to_bits(), f16::from_f32(p[1]).to_bits(), f16::from_f32(p[2]).to_bits(), one] {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
                out
            }
            (Fmt::Rgba16f, Data::F32(d)) => d[..n * 4].iter().flat_map(|v| f16::from_f32(*v).to_bits().to_le_bytes()).collect(),
            (Fmt::Rgba16f, Data::Half(d)) => d[..n * 4].iter().flat_map(|v| v.to_le_bytes()).collect(),
            (Fmt::Rgba32f, Data::F32(d)) => d[..n * 4].iter().flat_map(|v| v.to_le_bytes()).collect(),
            (Fmt::R32f, Data::F32(d)) => d[..n].iter().flat_map(|v| v.to_le_bytes()).collect(),
            (Fmt::Rgba8, Data::U8(d)) => d[..n * 4].to_vec(),
            (f, _) => panic!("can't upload that data to a {f:?} texture"),
        };
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &t.tex, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
            &bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * t.fmt.bpp()), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }

    // --- state, as WebGL has it ---------------------------------------------------

    pub fn set_blend(&self, b: Option<Blend>) {
        self.state.lock().unwrap().blend = b;
    }
    pub fn set_scissor(&self, r: Option<[i32; 4]>) {
        self.state.lock().unwrap().scissor = r;
    }

    // --- commands -----------------------------------------------------------------

    fn submit_locked(&self, st: &mut State) {
        let Some(enc) = st.enc.take() else { return };
        if st.off > 0 {
            self.queue.write_buffer(&self.arena, 0, &st.cpu[..st.off as usize]);
        }
        self.queue.submit([enc.finish()]);
        st.off = 0;
    }

    pub fn submit(&self) {
        let mut st = self.state.lock().unwrap();
        self.submit_locked(&mut st);
    }

    fn sampler(&self, filter: Filter, wrap: Wrap, mips: bool) -> wgpu::Sampler {
        let mut c = self.samplers.lock().unwrap();
        c.entry((filter, wrap, mips))
            .or_insert_with(|| {
                let f = if filter == Filter::Nearest { wgpu::FilterMode::Nearest } else { wgpu::FilterMode::Linear };
                self.device.create_sampler(&wgpu::SamplerDescriptor {
                    mag_filter: f,
                    min_filter: f,
                    mipmap_filter: if mips { wgpu::MipmapFilterMode::Linear } else { wgpu::MipmapFilterMode::Nearest },
                    address_mode_u: if wrap == Wrap::Repeat { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge },
                    address_mode_v: wgpu::AddressMode::ClampToEdge,
                    lod_max_clamp: if mips { 32.0 } else { 0.0 },
                    ..Default::default()
                })
            })
            .clone()
    }

    fn pipeline(&self, name: &str, format: wgpu::TextureFormat, blend: Option<Blend>) -> wgpu::RenderPipeline {
        let mut c = self.pipes.lock().unwrap();
        c.entry((name.to_string(), format, blend))
            .or_insert_with(|| {
                let p = &self.programs[name];
                const DAB: [Option<wgpu::VertexBufferLayout>; 1] = [Some(wgpu::VertexBufferLayout {
                    array_stride: 16,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 1 }],
                })];
                let vertex = match &p.vert {
                    Some(v) => wgpu::VertexState { module: v, entry_point: Some("main"), compilation_options: Default::default(), buffers: &DAB },
                    None => wgpu::VertexState { module: &self.quad, entry_point: Some("main"), compilation_options: Default::default(), buffers: &[] },
                };
                self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(name),
                    layout: Some(&p.layout),
                    vertex,
                    fragment: Some(wgpu::FragmentState {
                        module: &p.frag,
                        entry_point: Some("main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState { format, blend: blend.map(Blend::state), write_mask: wgpu::ColorWrites::ALL })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            })
            .clone()
    }

    /// This program's uniforms with these values put in; returns its offset in the batch.
    fn write_uniforms(&self, st: &mut State, name: &str, def: &ProgDef, uniforms: &[(&str, U)], h: u32) -> u64 {
        let sh = st.shadow.entry(name.to_string()).or_insert_with(|| vec![0f32; def.size as usize / 4]);
        for (k, v) in uniforms {
            let Some((off, ty, count)) = def.uniforms.get(*k) else { continue };
            let o = (*off >> 2) as usize;
            match v {
                U::T(_) => {}
                U::F(f) => sh[o] = *f,
                U::V(a) if ty == "mat3" => {
                    for c in 0..3 {
                        for r in 0..3 {
                            sh[o + c * 4 + r] = a[c * 3 + r];
                        }
                    }
                }
                U::V(a) if *count > 0 => {
                    let n = a.len().min(*count as usize * 4);
                    sh[o..o + n].copy_from_slice(&a[..n]);
                }
                U::V(a) => {
                    for (i, x) in a.iter().take(4).enumerate() {
                        sh[o + i] = *x;
                    }
                }
            }
        }
        sh[(def.uniforms["frFlip"].0 >> 2) as usize] = 0.0;
        sh[(def.uniforms["frH"].0 >> 2) as usize] = h as f32;
        let data: Vec<u8> = sh.iter().flat_map(|v| v.to_le_bytes()).collect();
        if st.off + def.size > ARENA {
            self.submit_locked(st);
        }
        let off = st.off;
        st.cpu[off as usize..off as usize + data.len()].copy_from_slice(&data);
        st.off = off + def.size.div_ceil(SLOT) * SLOT;
        off
    }

    /// A full-target pass of a program (or just `rect` of it, y up).
    pub fn draw(&self, name: &str, target: &Target, uniforms: &[(&str, U)], rect: Option<[i32; 4]>) {
        self.run(name, target, uniforms, rect, None);
    }

    /// Brush dabs (x, y, radius, angle each) through a program with its own vertex shader, as 3.x's drawDabs.
    pub fn draw_dabs(&self, name: &str, target: &Target, uniforms: &[(&str, U)], dabs: &[f32]) {
        if dabs.len() < 4 {
            return;
        }
        self.run(name, target, uniforms, None, Some(dabs));
    }

    fn run(&self, name: &str, target: &Target, uniforms: &[(&str, U)], rect: Option<[i32; 4]>, dabs: Option<&[f32]>) {
        let p = self.programs.get(name).unwrap_or_else(|| panic!("no program {name}"));
        let def = &p.def;
        let mut st = self.state.lock().unwrap();
        let mut r = rect.unwrap_or([0, 0, target.w as i32, target.h as i32]);
        if let Some(s) = st.scissor {
            match meet(r, s) {
                Some(m) => r = m,
                None => return,
            }
        }
        let Some(sc) = clip(r, target.w, target.h) else { return };
        let pipe = self.pipeline(name, target.fmt.wgpu(), st.blend);
        // The bind group: each texture by name (a blank one where none is given).
        let mut entries: Vec<wgpu::BindGroupEntry> = Vec::new();
        let blank;
        let mut texs: Vec<&Tex> = Vec::new();
        {
            let mut need_blank = false;
            for (tn, ..) in &def.textures {
                if !uniforms.iter().any(|(k, v)| k == tn && matches!(v, U::T(_))) {
                    need_blank = true;
                }
            }
            blank = if need_blank { Some(self.tex(Fmt::Rgba16f, 1, 1, None)) } else { None };
            for (tn, ..) in &def.textures {
                let t = uniforms.iter().find_map(|(k, v)| if k == tn { if let U::T(t) = v { Some(*t) } else { None } } else { None });
                texs.push(t.unwrap_or_else(|| blank.as_ref().unwrap()));
            }
        }
        let samplers: Vec<wgpu::Sampler> = def.textures.iter().zip(&texs).map(|((_, _, _, sampled), t)| if *sampled { self.sampler(t.filter, t.wrap, t.mips) } else { self.sampler(Filter::Nearest, Wrap::Clamp, false) }).collect();
        let near = if def.nearest > 0 { Some(self.sampler(Filter::Nearest, Wrap::Clamp, false)) } else { None };
        entries.push(wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &self.arena, offset: 0, size: wgpu::BufferSize::new(def.size) }) });
        for (i, (_, b, s, _)) in def.textures.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry { binding: *b, resource: wgpu::BindingResource::TextureView(&texs[i].view) });
            entries.push(wgpu::BindGroupEntry { binding: *s, resource: wgpu::BindingResource::Sampler(&samplers[i]) });
        }
        if let Some(n) = &near {
            entries.push(wgpu::BindGroupEntry { binding: def.nearest, resource: wgpu::BindingResource::Sampler(n) });
        }
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(name), layout: &p.group, entries: &entries });
        let off = self.write_uniforms(&mut st, name, def, uniforms, target.h);
        let enc = st.enc.get_or_insert_with(|| self.device.create_command_encoder(&Default::default()));
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(name),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &target.attach, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            ..Default::default()
        });
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &group, &[off as u32]);
        pass.set_scissor_rect(sc[0], sc[1], sc[2], sc[3]);
        match dabs {
            Some(d) => {
                use wgpu::util::DeviceExt;
                let bytes: Vec<u8> = d.iter().flat_map(|v| v.to_le_bytes()).collect();
                let vb = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("dabs"), contents: &bytes, usage: wgpu::BufferUsages::VERTEX });
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..6, 0..(d.len() / 4) as u32);
            }
            None => pass.draw(0..3, 0..1),
        }
    }

    /// Fills a target with one colour (just the scissor box while one is set, as WebGL).
    pub fn clear(&self, target: &Target, c: [f64; 4]) {
        let mut st = self.state.lock().unwrap();
        if st.scissor.is_some() {
            let blend = st.blend.take();
            drop(st);
            let col = c.map(|v| v as f32);
            self.draw("frClear", target, &[("uColor", U::V(&col))], None);
            self.state.lock().unwrap().blend = blend;
            return;
        }
        let enc = st.enc.get_or_insert_with(|| self.device.create_command_encoder(&Default::default()));
        enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.attach,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: c[0], g: c[1], b: c[2], a: c[3] }), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
    }

    /// A target's picture into another, scaled to fit; exact when the sizes match.
    /// Leaves no scissor box set, as 3.x's blit.
    pub fn blit(&self, from: &Target, to: &Target, linear: bool) {
        self.state.lock().unwrap().scissor = None;
        if from.w == to.w && from.h == to.h && from.fmt.wgpu() == to.fmt.wgpu() {
            let mut st = self.state.lock().unwrap();
            let enc = st.enc.get_or_insert_with(|| self.device.create_command_encoder(&Default::default()));
            enc.copy_texture_to_texture(from.tex.tex.as_image_copy(), to.tex.tex.as_image_copy(), wgpu::Extent3d { width: to.w, height: to.h, depth_or_array_layers: 1 });
            return;
        }
        let (blend, sc) = self.save_state();
        let src = if linear { from.tex.nearest_or_self(true) } else { from.tex.nearest() };
        self.draw("frBlit", to, &[("uTex", U::T(&src)), ("uDst", U::V(&[0.0, 0.0, to.w as f32, to.h as f32]))], None);
        self.restore_state(blend, sc);
    }

    fn save_state(&self) -> (Option<Blend>, Option<[i32; 4]>) {
        let mut st = self.state.lock().unwrap();
        let s = (st.blend, st.scissor);
        st.blend = None;
        st.scissor = None;
        s
    }
    fn restore_state(&self, blend: Option<Blend>, sc: Option<[i32; 4]>) {
        let mut st = self.state.lock().unwrap();
        st.blend = blend;
        st.scissor = sc;
    }

    /// Fills in a target's smaller copies (each half the last, linear).
    pub fn mipmaps(&self, target: &Target) {
        let levels = target.tex.tex.mip_level_count();
        let (blend, sc) = self.save_state();
        let (mut w, mut h) = (target.w, target.h);
        for l in 1..levels {
            let (pw, ph) = (w, h);
            w = (w >> 1).max(1);
            h = (h >> 1).max(1);
            let view = target.tex.tex.create_view(&wgpu::TextureViewDescriptor { base_mip_level: l - 1, mip_level_count: Some(1), ..Default::default() });
            let src = Tex { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), w: pw, h: ph, fmt: target.fmt, filter: Filter::Linear, wrap: Wrap::Clamp, mips: false, tex: target.tex.tex.clone(), view };
            let attach = target.tex.tex.create_view(&wgpu::TextureViewDescriptor { base_mip_level: l, mip_level_count: Some(1), ..Default::default() });
            let dst = Target { tex: target.tex.nearest(), w, h, fmt: target.fmt, attach };
            self.draw("frBlit", &dst, &[("uTex", U::T(&src)), ("uDst", U::V(&[0.0, 0.0, w as f32, h as f32]))], None);
        }
        self.restore_state(blend, sc);
    }

    /// Raw bytes of a part of a target (rows in memory order, as WebGL reads them: bottom first).
    fn read_bytes(&self, t: &Target, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
        let bpp = t.fmt.bpp();
        let row = (w * bpp).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("read"), size: (row * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        {
            let mut st = self.state.lock().unwrap();
            let enc = st.enc.get_or_insert_with(|| self.device.create_command_encoder(&Default::default()));
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: &t.tex.tex, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            self.submit_locked(&mut st);
        }
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("graphics card");
        let data = slice.get_mapped_range().expect("mapped");
        let mut out = Vec::with_capacity((w * h * bpp) as usize);
        for j in 0..h as usize {
            out.extend_from_slice(&data[j * row as usize..j * row as usize + (w * bpp) as usize]);
        }
        drop(data);
        buf.unmap();
        out
    }

    /// 8-bit RGBA of a part of a target (bottom row first), as 3.x's read(..., 'u8').
    pub fn read_u8(&self, t: &Target, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
        let b = self.read_bytes(t, x, y, w, h);
        match t.fmt {
            Fmt::Rgba8 => b,
            Fmt::Rgba16f | Fmt::Rgb16f => b.chunks_exact(2).map(|c| (f16::from_bits(u16::from_le_bytes([c[0], c[1]])).to_f32().clamp(0.0, 1.0) * 255.0).round() as u8).collect(),
            f => panic!("can't read {f:?} as bytes"),
        }
    }

    /// Float RGBA of a part of a target (bottom row first), as 3.x's read(..., 'f32').
    pub fn read_f32(&self, t: &Target, x: u32, y: u32, w: u32, h: u32) -> Vec<f32> {
        let b = self.read_bytes(t, x, y, w, h);
        match t.fmt {
            Fmt::Rgba8 => b.iter().map(|v| *v as f32 / 255.0).collect(),
            Fmt::Rgba16f | Fmt::Rgb16f => b.chunks_exact(2).map(|c| f16::from_bits(u16::from_le_bytes([c[0], c[1]])).to_f32()).collect(),
            Fmt::Rgba32f | Fmt::R32f => b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
        }
    }

    /// Waits for the graphics card to finish what was sent.
    pub fn wait(&self) {
        self.submit();
        let _ = self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
    }
}

impl Tex {
    fn nearest_or_self(&self, linear: bool) -> Tex {
        if linear {
            Tex { id: self.id, w: self.w, h: self.h, fmt: self.fmt, filter: self.filter, wrap: self.wrap, mips: self.mips, tex: self.tex.clone(), view: self.view.clone() }
        } else {
            self.nearest()
        }
    }
}

fn meet(a: [i32; 4], b: [i32; 4]) -> Option<[i32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = ((a[0] + a[2]).min(b[0] + b[2]), (a[1] + a[3]).min(b[1] + b[3]));
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// A scissor rect inside the target, in its pixels; None when nothing is left.
fn clip(r: [i32; 4], w: u32, h: u32) -> Option<[u32; 4]> {
    let (x0, y0) = (r[0].max(0), r[1].max(0));
    let (x1, y1) = ((r[0] + r[2]).min(w as i32), (r[1] + r[3]).min(h as i32));
    (x1 > x0 && y1 > y0).then_some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_3x_program_compiles_and_copies() {
        // (Macs have no software one.)
        let gpu = Gpu::new(!cfg!(target_os = "macos")).expect("a graphics card (software is fine)");
        eprintln!("adapter: {}", gpu.adapter_name);
        for name in ["down", "blur", "cnrDown", "cnrBlur", "final", "copy", "resample", "display", "glowSrc", "glowDown", "glowLine", "glowMix"] {
            assert!(gpu.has_program(name), "{name}");
            gpu.pipeline(name, wgpu::TextureFormat::Rgba16Float, None);
        }
        // 'copy' reads texels exactly: a picture copied through it comes out the same.
        let px: Vec<f32> = (0..4 * 4 * 4).map(|i| (i % 7) as f32 / 8.0).collect();
        let src = gpu.tex(Fmt::Rgba16f, 4, 4, Some(Data::F32(&px)));
        let dst = gpu.target(4, 4, Fmt::Rgba16f, false);
        gpu.draw("copy", &dst, &[("uTex", U::T(&src)), ("uRect", U::V(&[0.0, 0.0, 4.0, 4.0]))], None);
        let got = gpu.read_f32(&dst, 0, 0, 4, 4);
        assert_eq!(got, px);
    }
}
