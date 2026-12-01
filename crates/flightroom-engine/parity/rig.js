// Runs 3.x's own Develop renderer (src/develop/renderer.js) on WebGPU and
// records every call it makes to its drawing device: textures, uploads, draws
// with their uniforms, and what it reads back. The log is what 4.0 replays
// (and later produces itself) to prove it draws the same pictures.
import { initEngine } from '/@3x/develop/gpu/engine.js';
import { GPUDev, GTex } from '/@3x/develop/gpu/webgpu.js';
import { Geometry, Renderer, parseFrame, mat } from '/@3x/develop/renderer.js';
import { fromXmp } from '/@3x/develop/params.js';
import { asShotTempTint } from '/@3x/develop/color.js';
import { withAdobe } from '/@3x/develop/adobe.js';
import { exportSize, exportPhoto } from '/@3x/develop/export.js';
import { bridge } from './bridge-stub.js';

// Headless Chromium's software WebGPU dies once a real canvas is configured:
// the engine's start-up check gets a stand-in canvas (nothing here draws to a screen).
const realGet = OffscreenCanvas.prototype.getContext;
OffscreenCanvas.prototype.getContext = function (kind, ...rest) {
  if (kind !== 'webgpu') return realGet.call(this, kind, ...rest);
  let device = null;
  return {
    configure(c) { device = c.device; },
    unconfigure() {},
    getCurrentTexture: () => device.createTexture({ size: [4, 4], format: 'bgra8unorm', usage: GPUTextureUsage.RENDER_ATTACHMENT }),
  };
};

// --- the recorder -----------------------------------------------------------
let log = null, chunks = [], size = 0, depth = 0;
// Exports send big parts of the photo: their half floats are left out of the log (4.0 makes its own).
let skipHalf = false;
const blob = (data) => {
  if (data == null) return null;
  let a = data;
  if (Array.isArray(a)) a = Float32Array.from(a);
  const type = a instanceof Float32Array ? 'f32' : a instanceof Uint16Array ? 'u16' : 'u8';
  if (skipHalf && type === 'u16') return { off: 0, len: 0, type, skipped: true };
  const bytes = new Uint8Array(a.buffer, a.byteOffset, a.byteLength).slice();
  const ref = { off: size, len: a.length, type };
  chunks.push(bytes); size += bytes.length;
  // keep 4-byte alignment
  const pad = (4 - (size % 4)) % 4;
  if (pad) { chunks.push(new Uint8Array(pad)); size += pad; }
  return ref;
};
const texId = (t) => (t instanceof GTex ? t.id : t && t.gpu ? t.tex.id : null);
const uval = (v) => {
  if (v instanceof GTex) return { tex: v.id, filter: v.opts.filter, mips: !!v.opts.mips };
  if (v && v.gpu) return { tex: v.tex.id, filter: v.tex.opts.filter, mips: !!v.tex.opts.mips };
  if (typeof v === 'number') return v;
  if (v == null) return null;
  return Array.from(v);
};
const P = GPUDev.prototype;
const wrap = (name, rec) => {
  const orig = P[name];
  P[name] = function (...args) {
    const outer = depth === 0 && log;
    depth++;
    let out;
    try { out = orig.apply(this, args); } finally { depth--; }
    if (outer) rec.call(this, args, out);
    return out;
  };
};
wrap('texture', ([fmt, w, h, data, opts = {}], t) => log.push({ op: 'tex', id: t.id, fmt, w, h, filter: opts.filter || 'linear', wrap: opts.wrap || 'clamp', mips: !!opts.mips, data: blob(data) }));
wrap('target', ([w, h, fmt = 'rgba16f', opts = {}], t) => log.push({ op: 'target', id: t.tex.id, w, h, fmt, mips: !!opts.mips }));
wrap('upload', ([t, x, y, w, h, data]) => log.push({ op: 'upload', id: texId(t), x, y, w, h, data: blob(data) }));
wrap('draw', ([name, target, uniforms, rect]) => {
  const u = {};
  for (const k in uniforms) u[k] = uval(uniforms[k]);
  log.push({ op: 'draw', name, target: target ? texId(target) : null, u, rect: rect || null });
});
wrap('free', ([t]) => { const id = texId(t); if (id != null) log.push({ op: 'free', id }); });
wrap('mipmaps', ([t]) => log.push({ op: 'mipmaps', id: texId(t) }));
wrap('blit', ([from, to, linear]) => log.push({ op: 'blit', from: texId(from), to: to ? texId(to) : null, linear: !!linear }));
wrap('clear', ([t, c]) => log.push({ op: 'clear', id: t ? texId(t) : null, c: Array.from(c) }));
wrap('setBlend', ([mode]) => log.push({ op: 'blend', mode: mode || null }));
wrap('setScissor', ([rect]) => log.push({ op: 'scissor', rect: rect ? Array.from(rect) : null }));
// Reads: the answer is recorded once it's there.
{
  const orig = P.read;
  P.read = function (target, x, y, w, h, kind = 'u8') {
    const outer = depth === 0 && log;
    const p = orig.call(this, target, x, y, w, h, kind);
    if (outer) {
      const e = { op: 'read', id: target ? texId(target) : null, x, y, w, h, kind, data: null };
      log.push(e);
      return Promise.resolve(p).then((px) => { e.data = blob(px); return px; });
    }
    return p;
  };
}

const ready = initEngine();
const fetchJson = async (u) => (await fetch(u)).json();
const fetchFrame = async (u) => parseFrame(await (await fetch(u)).arrayBuffer());

/**
 * One case: a photo's inputs (fr4 inputs) with settings changed by `set`,
 * rendered whole (overview data only) at `edge` px on the long side, read back.
 * Returns the log; the binary part is posted to /__save/<name>.bin.
 */
window.runCase = async ({ name, photo, set = {}, edge = 1024 }) => {
  const g = await ready;
  if (!g) throw new Error('no WebGPU');
  const info = withAdobe(await fetchJson(`/fr4data/in/${photo}/info.json`));
  const frame = await fetchFrame(`/fr4data/in/${photo}/overview.frim`);
  const asShot = asShotTempTint(info);
  const s = { ...fromXmp(info.settings || {}, info.curves, asShot, info.own || {}, info.look), ...set };
  log = []; chunks = []; size = 0;
  const r = new Renderer(new OffscreenCanvas(16, 16));
  r.setSource(frame);
  await r.prepare(info, s);
  const geo = new Geometry(info.width, info.height, info.orientation, info.lens);
  const f = geo.frame(s.crop);
  const { scale: k, w: EW, h: EH } = exportSize(f, edge);
  const out2frame = mat(1 / (k * f.hw), 0, (0 - EW / 2) / (k * f.hw), 0, -1 / (k * f.hh), (EH - EH / 2) / (k * f.hh));
  const px = await r.renderTile(info, s, geo, f, out2frame, EW, EH);
  r.dispose();
  const out = { name, photo, set, edge, w: EW, h: EH, asShot, s, adapter: g.info, log };
  log = null;
  const bin = new Uint8Array(size);
  let o = 0;
  for (const c of chunks) { bin.set(c, o); o += c.length; }
  await fetch(`/__save/${name}.bin`, { method: 'POST', body: bin });
  await fetch(`/__save/${name}.json`, { method: 'POST', body: JSON.stringify(out) });
  // The picture itself, for looking at (rows bottom first, as read).
  await fetch(`/__save/${name}.rgba`, { method: 'POST', body: px });
  return { w: EW, h: EH, ops: out.log.length };
};
window.rigReady = ready.then((g) => !!g);

/**
 * An export, as 3.x's Export makes it: tiles from full-resolution parts of the
 * RAW file (served by `fr4 region` at /fr4region/), joined into RGB, top row
 * first. Saved as <name>.json (log), .bin, .rgb.
 */
window.runExport = async ({ name, photo, set = {}, edge = 2048 }) => {
  const g = await ready;
  if (!g) throw new Error('no WebGPU');
  const info = withAdobe(await fetchJson(`/fr4data/in/${photo}/info.json`));
  const asShot = asShotTempTint(info);
  const s = { ...fromXmp(info.settings || {}, info.curves, asShot, info.own || {}, info.look), ...set };
  Object.assign(bridge.develop, {
    imageUrl: () => `/fr4data/in/${photo}/overview.frim`,
    regionUrl: (_p, r) => `/fr4region/${photo}?${new URLSearchParams(Object.entries(r).map(([k, v]) => [k, String(v)]))}`,
  });
  let W = 0, H = 0, rgb = null;
  const sink = {
    begin: (w, h) => { W = w; H = h; rgb = new Uint8Array(w * h * 3); return {}; },
    tile: (x, y, w, h, px) => {
      for (let row = 0; row < h; row++) {
        const src = (h - 1 - row) * w * 4, dst = ((y + row) * W + x) * 3;
        for (let i = 0; i < w; i++) { rgb[dst + i * 3] = px[src + i * 4]; rgb[dst + i * 3 + 1] = px[src + i * 4 + 1]; rgb[dst + i * 3 + 2] = px[src + i * 4 + 2]; }
      }
      return {};
    },
    finish: () => 'ok',
    cancel: () => {},
  };
  log = []; chunks = []; size = 0; skipHalf = true;
  await exportPhoto({ id: photo, name: photo }, info, s, { longEdge: edge, quality: 92, sink });
  skipHalf = false;
  const out = { name, photo, set, edge, export: true, w: W, h: H, asShot, s, adapter: g.info, log };
  log = null;
  const bin = new Uint8Array(size);
  let o = 0;
  for (const c of chunks) { bin.set(c, o); o += c.length; }
  await fetch(`/__save/${name}.bin`, { method: 'POST', body: bin });
  await fetch(`/__save/${name}.json`, { method: 'POST', body: JSON.stringify(out) });
  await fetch(`/__save/${name}.rgb`, { method: 'POST', body: rgb });
  return { w: W, h: H, ops: out.log.length };
};
