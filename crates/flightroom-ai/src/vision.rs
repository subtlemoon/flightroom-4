//! The AI grade's eyes (3.x src/develop/vision.js): a small vision language
//! model (SmolVLM 500M Instruct, Apache-2.0) that looks at the photo and says
//! what it is: the place, the light, the subject. It comes with the "grade"
//! download; here it runs with ONNX Runtime instead of transformers.js, with
//! the same prompt, picture size and greedy decoding, so it says the same kind
//! of thing. flightroom-engine's mood.rs turns what it says into the grade.

use crate::Ai;
use ort::value::{DynValue, Tensor};

/// What SmolVLM sees without splitting the photo into tiles.
pub const VISION_EDGE: usize = 512;
const VISION: &str = "smolvlm--onnx--vision_encoder_q4f16.onnx";
const EMBED: &str = "smolvlm--onnx--embed_tokens_q4f16.onnx";
const DECODER: &str = "smolvlm--onnx--decoder_model_merged_q4f16.onnx";
const TOKENIZER: &str = "smolvlm--tokenizer.json";
const IMAGE_TOKEN: u32 = 49190;
const IMAGE_SEQ_LEN: usize = 64;
const END_OF_UTTERANCE: u32 = 49279;
const EOS: u32 = 2;
const LAYERS: usize = 32;
const KV_HEADS: i64 = 5;
const HEAD_DIM: i64 = 64;
const HIDDEN: usize = 960;
const MAX_TOKENS: usize = 80;
const REPETITION_PENALTY: f32 = 1.1;

pub const DESCRIBE: &str = "Describe this photo in two sentences: what and where it is, the light and time of day, and the main subject.";

fn err(e: impl std::fmt::Display) -> String {
    format!("The vision model failed: {e}")
}

/// The picture squeezed to 512 x 512 (as Idefics3's processor does without
/// splitting), scaled to -1..1, channels first.
fn pixels(w: usize, h: usize, rgb: &[u8]) -> Vec<f32> {
    let n = VISION_EDGE;
    let mut out = vec![0f32; 3 * n * n];
    for y in 0..n {
        let sy = ((y as f32 + 0.5) * h as f32 / n as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (y0, fy) = (sy as usize, sy.fract());
        let y1 = (y0 + 1).min(h - 1);
        for x in 0..n {
            let sx = ((x as f32 + 0.5) * w as f32 / n as f32 - 0.5).clamp(0.0, (w - 1) as f32);
            let (x0, fx) = (sx as usize, sx.fract());
            let x1 = (x0 + 1).min(w - 1);
            for c in 0..3 {
                let p = |xx: usize, yy: usize| rgb[(yy * w + xx) * 3 + c] as f32;
                let top = p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx;
                let bot = p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx;
                let v = (top * (1.0 - fy) + bot * fy).round() / 255.0;
                out[c * n * n + y * n + x] = (v - 0.5) / 0.5;
            }
        }
    }
    out
}

/// The chat prompt with the picture's tokens in it (Idefics3, one image, no tiles).
fn prompt(question: &str) -> String {
    let image = format!("<fake_token_around_image><global-img>{}<fake_token_around_image>", "<image>".repeat(IMAGE_SEQ_LEN));
    format!("<|im_start|>User:{image}{question}<end_of_utterance>\nAssistant:")
}

impl Ai {
    /// What the vision model sees in a picture (RGB, top row first, about
    /// VISION_EDGE on the long edge), as a short description.
    pub fn describe(&self, w: usize, h: usize, rgb: &[u8]) -> Result<String, String> {
        if w == 0 || h == 0 || rgb.len() != w * h * 3 {
            return Err("the picture for the vision model is the wrong size".into());
        }
        let tok = tokenizers::Tokenizer::from_file(self.dir.join(TOKENIZER)).map_err(err)?;
        let enc = tok.encode(prompt(DESCRIBE), true).map_err(err)?;
        let mut ids: Vec<u32> = enc.get_ids().to_vec();

        // The picture's features, one row per <image> token.
        let n = VISION_EDGE as i64;
        let feats = {
            let s = self.session(VISION)?;
            let mut s = s.lock().unwrap();
            let px = Tensor::from_array((vec![1i64, 1, 3, n, n], pixels(w, h, rgb))).map_err(err)?;
            let mask = Tensor::from_array((vec![1i64, 1, n, n], vec![true; (n * n) as usize])).map_err(err)?;
            let out = s.run(ort::inputs! { "pixel_values" => px, "pixel_attention_mask" => mask }).map_err(err)?;
            let (_, v) = out["image_features"].try_extract_tensor::<f32>().map_err(err)?;
            v.to_vec()
        };
        if feats.len() != IMAGE_SEQ_LEN * HIDDEN {
            return Err(err("unexpected picture features"));
        }

        let embed = self.session(EMBED)?;
        let embeds = |ids: &[u32]| -> Result<Vec<f32>, String> {
            let mut s = embed.lock().unwrap();
            let t = Tensor::from_array((vec![1i64, ids.len() as i64], ids.iter().map(|&i| i as i64).collect::<Vec<_>>())).map_err(err)?;
            let out = s.run(ort::inputs! { "input_ids" => t }).map_err(err)?;
            let (_, v) = out["inputs_embeds"].try_extract_tensor::<f32>().map_err(err)?;
            Ok(v.to_vec())
        };
        let mut first = embeds(&ids)?;
        let mut k = 0;
        for (i, &id) in ids.iter().enumerate() {
            if id == IMAGE_TOKEN && k < IMAGE_SEQ_LEN {
                first[i * HIDDEN..(i + 1) * HIDDEN].copy_from_slice(&feats[k * HIDDEN..(k + 1) * HIDDEN]);
                k += 1;
            }
        }

        let dec = self.session(DECODER)?;
        let mut dec = dec.lock().unwrap();
        let mut past: Vec<DynValue> = Vec::with_capacity(LAYERS * 2);
        for _ in 0..LAYERS * 2 {
            past.push(Tensor::from_array((vec![1i64, KV_HEADS, 0, HEAD_DIM], Vec::<half::f16>::new())).map_err(err)?.into_dyn());
        }
        let mut step_embeds = first;
        let mut out_ids: Vec<u32> = Vec::new();
        for _ in 0..MAX_TOKENS {
            let total = ids.len();
            let seq = step_embeds.len() / HIDDEN;
            let mut inputs: Vec<(String, DynValue)> = vec![
                ("inputs_embeds".into(), Tensor::from_array((vec![1i64, seq as i64, HIDDEN as i64], step_embeds)).map_err(err)?.into_dyn()),
                ("attention_mask".into(), Tensor::from_array((vec![1i64, total as i64], vec![1i64; total])).map_err(err)?.into_dyn()),
                ("position_ids".into(), Tensor::from_array((vec![1i64, seq as i64], ((total - seq) as i64..total as i64).collect::<Vec<_>>())).map_err(err)?.into_dyn()),
            ];
            for (i, v) in past.drain(..).enumerate() {
                inputs.push((format!("past_key_values.{}.{}", i / 2, if i % 2 == 0 { "key" } else { "value" }), v));
            }
            let mut out = dec.run(inputs).map_err(err)?;
            let next = {
                let (shape, logits) = out["logits"].try_extract_tensor::<f32>().map_err(err)?;
                let vocab = shape[2] as usize;
                let mut last = logits[(seq - 1) * vocab..seq * vocab].to_vec();
                // transformers.js's repetition penalty: over every token so far, the prompt's too.
                let mut seen = ids.clone();
                seen.sort_unstable();
                seen.dedup();
                for &t in &seen {
                    if let Some(l) = last.get_mut(t as usize) {
                        *l = if *l < 0.0 { *l * REPETITION_PENALTY } else { *l / REPETITION_PENALTY };
                    }
                }
                let mut best = 0;
                for (i, &v) in last.iter().enumerate() {
                    if v > last[best] {
                        best = i;
                    }
                }
                best as u32
            };
            for l in 0..LAYERS {
                for kind in ["key", "value"] {
                    past.push(out.remove(format!("present.{l}.{kind}")).ok_or_else(|| err("no cache from the decoder"))?);
                }
            }
            drop(out);
            if next == END_OF_UTTERANCE || next == EOS {
                break;
            }
            ids.push(next);
            out_ids.push(next);
            step_embeds = embeds(&[next])?;
        }
        let text = tok.decode(&out_ids, true).map_err(err)?;
        Ok(text.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    /// FR4_AI=<models folder> FR4_PIC=<w>x<h>:<file of RGB bytes> cargo test --release -p flightroom-ai describes -- --ignored --nocapture
    #[test]
    #[ignore]
    fn describes() {
        let ai = crate::Ai::new(std::env::var("FR4_AI").unwrap().into());
        let pic = std::env::var("FR4_PIC").unwrap();
        let (size, file) = pic.split_once(':').unwrap();
        let (w, h) = size.split_once('x').unwrap();
        let (w, h): (usize, usize) = (w.parse().unwrap(), h.parse().unwrap());
        let rgb = std::fs::read(file).unwrap();
        let t = std::time::Instant::now();
        let said = ai.describe(w, h, &rgb).unwrap();
        eprintln!("{:.1} s: {said}", t.elapsed().as_secs_f64());
        assert!(said.len() > 20);
    }
}
