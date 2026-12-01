//! Replays a log of 3.x's drawing calls (parity/rig.js records them in
//! Chromium) on wgpu, and compares what it reads back with what 3.x read.
//! The same inputs through the same shaders: any difference is the drawing
//! layer's (or the two graphics stacks').

use crate::gpu::{Data, Filter, Fmt, Gpu, Target, Tex, Wrap, U};
use serde_json::Value;
use std::collections::HashMap;

/// How a read-back compares with 3.x's.
#[derive(Debug, Clone)]
pub struct Diff {
    pub id: u64,
    pub w: u32,
    pub h: u32,
    /// Largest difference in any channel (8-bit steps for 'u8' reads).
    pub max: f32,
    /// Values that differ at all, and by more than one step.
    pub changed: usize,
    pub over_one: usize,
    pub total: usize,
    /// 4.0's pixels (as read: bottom row first).
    pub got_u8: Vec<u8>,
}

enum Blob<'a> {
    F32(Vec<f32>),
    U16(Vec<u16>),
    U8(&'a [u8]),
}

fn blob<'a>(r: &Value, bin: &'a [u8]) -> Option<Blob<'a>> {
    let off = r.get("off")?.as_u64()? as usize;
    let len = r.get("len")?.as_u64()? as usize;
    Some(match r.get("type")?.as_str()? {
        "f32" => Blob::F32(bin[off..off + len * 4].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()),
        "u16" => Blob::U16(bin[off..off + len * 2].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()),
        _ => Blob::U8(&bin[off..off + len]),
    })
}

fn as_data<'a>(b: &'a Blob) -> Data<'a> {
    match b {
        Blob::F32(v) => Data::F32(v),
        Blob::U16(v) => Data::Half(v),
        Blob::U8(v) => Data::U8(v),
    }
}

fn num(v: &Value, k: &str) -> u32 {
    v[k].as_f64().unwrap_or(0.0) as u32
}

/// Runs every call in `log` and compares each read-back with 3.x's.
pub fn replay(gpu: &Gpu, log: &[Value], bin: &[u8]) -> Result<Vec<Diff>, String> {
    let mut texs: HashMap<u64, Tex> = HashMap::new();
    let mut targets: HashMap<u64, Target> = HashMap::new();
    let mut diffs = Vec::new();
    for e in log {
        let id = e["id"].as_u64().unwrap_or(0);
        match e["op"].as_str().unwrap_or("") {
            "tex" => {
                let fmt = Fmt::parse(e["fmt"].as_str().unwrap_or("")).ok_or("format")?;
                let filter = if e["filter"] == "nearest" { Filter::Nearest } else { Filter::Linear };
                let wrap = if e["wrap"] == "repeat" { Wrap::Repeat } else { Wrap::Clamp };
                let b = if e["data"].is_null() { None } else { blob(&e["data"], bin) };
                let t = gpu.texture(fmt, num(e, "w"), num(e, "h"), b.as_ref().map(as_data), filter, wrap, e["mips"].as_bool().unwrap_or(false));
                texs.insert(id, t);
            }
            "target" => {
                let fmt = Fmt::parse(e["fmt"].as_str().unwrap_or("")).ok_or("format")?;
                targets.insert(id, gpu.target(num(e, "w"), num(e, "h"), fmt, e["mips"].as_bool().unwrap_or(false)));
            }
            "upload" => {
                let b = blob(&e["data"], bin).ok_or("upload without data")?;
                let t = texs.get(&id).or_else(|| targets.get(&id).map(|t| &t.tex)).ok_or(format!("upload to unknown {id}"))?;
                gpu.upload(t, num(e, "x"), num(e, "y"), num(e, "w"), num(e, "h"), as_data(&b));
            }
            "draw" => {
                let name = e["name"].as_str().unwrap_or("");
                let tid = e["target"].as_u64().ok_or("a draw to the screen")?;
                let target = targets.get(&tid).ok_or(format!("draw to unknown {tid}"))?;
                let mut vecs: Vec<(String, Vec<f32>)> = Vec::new();
                let mut nums: Vec<(String, f32)> = Vec::new();
                let mut tex_ids: Vec<(String, u64)> = Vec::new();
                for (k, v) in e["u"].as_object().ok_or("uniforms")? {
                    match v {
                        Value::Number(n) => nums.push((k.clone(), n.as_f64().unwrap_or(0.0) as f32)),
                        Value::Array(a) => vecs.push((k.clone(), a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())),
                        Value::Object(o) => tex_ids.push((k.clone(), o["tex"].as_u64().unwrap_or(0))),
                        _ => {}
                    }
                }
                let mut u: Vec<(&str, U)> = Vec::new();
                for (k, v) in &nums {
                    u.push((k, U::F(*v)));
                }
                for (k, v) in &vecs {
                    u.push((k, U::V(v)));
                }
                for (k, t) in &tex_ids {
                    let tex = texs.get(t).or_else(|| targets.get(t).map(|x| &x.tex)).ok_or(format!("{name} reads unknown texture {t}"))?;
                    u.push((k, U::T(tex)));
                }
                let rect = e["rect"].as_array().map(|r| [0, 1, 2, 3].map(|i| r[i].as_f64().unwrap_or(0.0) as i32));
                gpu.draw(name, target, &u, rect);
            }
            "free" => {
                texs.remove(&id);
                targets.remove(&id);
            }
            "mipmaps" => gpu.mipmaps(targets.get(&id).ok_or("mipmaps of unknown")?),
            "blit" => {
                let from = targets.get(&e["from"].as_u64().unwrap_or(0)).ok_or("blit from unknown")?;
                let to = targets.get(&e["to"].as_u64().ok_or("blit to the screen")?).ok_or("blit to unknown")?;
                gpu.blit(from, to, e["linear"].as_bool().unwrap_or(false));
            }
            "clear" => {
                let c: Vec<f64> = e["c"].as_array().ok_or("clear colour")?.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
                gpu.clear(targets.get(&id).ok_or("clear of unknown")?, [c[0], c[1], c[2], c[3]]);
            }
            "blend" | "scissor" => return Err(format!("{} isn't replayed yet (Retouch)", e["op"])),
            "read" => {
                let t = targets.get(&id).ok_or("read of unknown")?;
                let (x, y, w, h) = (num(e, "x"), num(e, "y"), num(e, "w"), num(e, "h"));
                let want = blob(&e["data"], bin).ok_or("read without data")?;
                let mut d = Diff { id, w, h, max: 0.0, changed: 0, over_one: 0, total: 0, got_u8: Vec::new() };
                match (e["kind"].as_str(), want) {
                    (Some("f32"), Blob::F32(want)) => {
                        let got = gpu.read_f32(t, x, y, w, h);
                        d.total = got.len();
                        for (a, b) in got.iter().zip(&want) {
                            let diff = (a - b).abs();
                            if diff > 0.0 {
                                d.changed += 1;
                            }
                            if diff > 1.0 / 255.0 {
                                d.over_one += 1;
                            }
                            d.max = d.max.max(diff);
                        }
                    }
                    (_, Blob::U8(want)) => {
                        let got = gpu.read_u8(t, x, y, w, h);
                        d.total = got.len();
                        for (a, b) in got.iter().zip(want) {
                            let diff = (*a as i32 - *b as i32).unsigned_abs();
                            if diff > 0 {
                                d.changed += 1;
                            }
                            if diff > 1 {
                                d.over_one += 1;
                            }
                            d.max = d.max.max(diff as f32);
                        }
                        d.got_u8 = got;
                    }
                    _ => return Err("read of an unexpected kind".into()),
                }
                diffs.push(d);
            }
            op => return Err(format!("unknown call {op}")),
        }
    }
    gpu.wait();
    Ok(diffs)
}
