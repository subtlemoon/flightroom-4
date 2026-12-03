//! Auto-rate's subject finder (3.x src/cull/subject.js): the same small object
//! detector 3.x runs through MediaPipe (EfficientDet-Lite2, int8, Apache-2.0,
//! from MediaPipe's model zoo), converted to ONNX and built into the app, so
//! it needs no download beyond the AI runtime. Decoded as MediaPipe does: its
//! anchors, box coding and per-class non-maximum suppression, so it finds the
//! same things in a photo as 3.x.

use crate::Ai;
use ort::value::Tensor;
use std::sync::{Arc, Mutex};

const MODEL: &[u8] = include_bytes!("../models/detector.onnx");
const SIZE: usize = 448;
const MIN_SCORE: f32 = 0.15;
const MAX_RESULTS: usize = 10;
const NMS_IOU: f32 = 0.5;

/// COCO's labels, by the model's class index ("" for the unused ones).
const LABELS: [&str; 90] = [
    "person", "bicycle", "car", "motorcycle", "airplane", "bus", "train", "truck", "boat", "traffic light",
    "fire hydrant", "", "stop sign", "parking meter", "bench", "bird", "cat", "dog", "horse", "sheep",
    "cow", "elephant", "bear", "zebra", "giraffe", "", "backpack", "umbrella", "", "",
    "handbag", "tie", "suitcase", "frisbee", "skis", "snowboard", "sports ball", "kite", "baseball bat", "baseball glove",
    "skateboard", "surfboard", "tennis racket", "bottle", "", "wine glass", "cup", "fork", "knife", "spoon",
    "bowl", "banana", "apple", "sandwich", "orange", "broccoli", "carrot", "hot dog", "pizza", "donut",
    "cake", "chair", "couch", "potted plant", "bed", "", "dining table", "", "", "toilet",
    "", "tv", "laptop", "mouse", "remote", "keyboard", "cell phone", "microwave", "oven", "toaster",
    "sink", "refrigerator", "", "book", "clock", "vase", "scissors", "teddy bear", "hair drier", "toothbrush",
];

/// One thing the detector saw: its label, how sure it is, and its box as fractions of the picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub label: &'static str,
    pub score: f32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// MediaPipe's SSD anchors for EfficientDet-Lite (levels 3-7, 3 scales, 3
/// aspect ratios, anchor scale 3): centre y, centre x, height, width, in pixels.
fn anchors() -> &'static [[f32; 4]] {
    static A: std::sync::OnceLock<Vec<[f32; 4]>> = std::sync::OnceLock::new();
    A.get_or_init(|| {
        let mut v = Vec::new();
        for level in 3..8 {
            let stride = (1usize << level) as f32;
            let n = (SIZE as f32 / stride).ceil() as usize;
            for y in 0..n {
                for x in 0..n {
                    for scale in [1.0f32, 2f32.powf(1.0 / 3.0), 2f32.powf(2.0 / 3.0)] {
                        for (ax, ay) in [(1.0f32, 1.0f32), (1.4, 0.7), (0.7, 1.4)] {
                            let base = 3.0 * stride * scale;
                            v.push([(y as f32 + 0.5) * stride, (x as f32 + 0.5) * stride, base * ay, base * ax]);
                        }
                    }
                }
            }
        }
        v
    })
}

/// The picture stretched to 448 x 448 (bilinear, as MediaPipe's image-to-tensor does), RGB bytes.
fn input(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; SIZE * SIZE * 3];
    for y in 0..SIZE {
        let sy = ((y as f32 + 0.5) * h as f32 / SIZE as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (y0, fy) = (sy as usize, sy.fract());
        let y1 = (y0 + 1).min(h - 1);
        for x in 0..SIZE {
            let sx = ((x as f32 + 0.5) * w as f32 / SIZE as f32 - 0.5).clamp(0.0, (w - 1) as f32);
            let (x0, fx) = (sx as usize, sx.fract());
            let x1 = (x0 + 1).min(w - 1);
            for c in 0..3 {
                let p = |xx: usize, yy: usize| rgb[(yy * w + xx) * 3 + c] as f32;
                let top = p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx;
                let bot = p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx;
                out[(y * SIZE + x) * 3 + c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

fn iou(a: &Found, b: &Found) -> f32 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    let i = w * h;
    i / (a.w * a.h + b.w * b.h - i)
}

/// Boxes and scores (37629 anchors) to what was found: each anchor's best
/// class, most certain first, overlapping boxes of one class kept once.
fn decode(scores: &[f32], boxes: &[f32], classes: usize) -> Vec<Found> {
    let a = anchors();
    let mut cand: Vec<(f32, usize, usize)> = Vec::new();
    for (i, s) in scores.chunks_exact(classes).enumerate().take(a.len()) {
        let (c, &best) = s.iter().enumerate().fold((0, &f32::MIN), |m, (c, v)| if *v > *m.1 { (c, v) } else { m });
        if best >= MIN_SCORE && LABELS.get(c).is_some_and(|l| !l.is_empty()) {
            cand.push((best, i, c));
        }
    }
    cand.sort_by(|x, y| y.0.total_cmp(&x.0));
    let mut out: Vec<(usize, Found)> = Vec::new();
    for (score, i, c) in cand {
        let [ya, xa, ha, wa] = a[i];
        let b = &boxes[i * 4..i * 4 + 4];
        let (yc, xc, bh, bw) = (b[0] * ha + ya, b[1] * wa + xa, b[2].exp() * ha, b[3].exp() * wa);
        let s = SIZE as f32;
        let f = Found { label: LABELS[c], score, x: (xc - bw / 2.0) / s, y: (yc - bh / 2.0) / s, w: bw / s, h: bh / s };
        if out.iter().all(|(k, o)| *k != c || iou(o, &f) <= NMS_IOU) {
            out.push((c, f));
            if out.len() == MAX_RESULTS {
                break;
            }
        }
    }
    out.into_iter().map(|(_, f)| f).collect()
}

impl Ai {
    fn detector(&self) -> Result<Arc<Mutex<ort::session::Session>>, String> {
        self.engine()?;
        let mut all = self.sessions.lock().unwrap();
        if let Some(s) = all.get("detector") {
            return Ok(s.clone());
        }
        // Small and quick: on the processor, a couple of threads, while several photos are read at once.
        let load = || -> Result<ort::session::Session, ort::Error> {
            let b = ort::session::Session::builder()?;
            let b = b.with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])?;
            let mut b = b.with_intra_threads(2)?;
            b.commit_from_memory(MODEL)
        };
        let s = load().map_err(|e| format!("Couldn't load the subject detector: {e}"))?;
        let s = Arc::new(Mutex::new(s));
        all.insert("detector".into(), s.clone());
        Ok(s)
    }

    /// What the detector sees in a picture (RGB, top row first): at most 10
    /// things, most certain first, boxes as fractions of the picture (they can
    /// reach past its edges).
    pub fn detect(&self, w: usize, h: usize, rgb: &[u8]) -> Result<Vec<Found>, String> {
        if w == 0 || h == 0 || rgb.len() < w * h * 3 {
            return Err("the picture for the detector is the wrong size".into());
        }
        let s = self.detector()?;
        let t = Tensor::from_array((vec![1i64, SIZE as i64, SIZE as i64, 3], input(w, h, rgb))).map_err(|e| e.to_string())?;
        let mut s = s.lock().unwrap();
        let out = s.run(ort::inputs! { "serving_default_images:0" => t }).map_err(|e| format!("The subject detector failed: {e}"))?;
        let (shape, scores) = out["StatefulPartitionedCall:1"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let (_, boxes) = out["StatefulPartitionedCall:0"].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let classes = shape.last().copied().unwrap_or(90) as usize;
        Ok(decode(scores, boxes, classes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_cover_the_model() {
        // 56² + 28² + 14² + 7² + 4² places, 9 anchors each.
        assert_eq!(anchors().len(), 37629);
        let a = anchors()[0];
        assert_eq!((a[0], a[1], a[2], a[3]), (4.0, 4.0, 24.0, 24.0));
    }

    #[test]
    fn keeps_the_best_of_overlapping_boxes() {
        let n = anchors().len();
        let mut scores = vec![0f32; n * 90];
        let boxes = vec![0f32; n * 4];
        // Two neighbouring anchors at the same place: one person kept. A car there too.
        scores[0] = 0.9;
        scores[90] = 0.8;
        scores[2 * 90 + 2] = 0.5;
        let f = decode(&scores, &boxes, 90);
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].label, f[1].label), ("person", "car"));
    }

    /// FR4_AI=<models folder with the runtime> FR4_PIC=<w>x<h>:<RGB file> cargo test -p flightroom-ai finds_people -- --ignored --nocapture
    #[test]
    #[ignore]
    fn finds_people() {
        let ai = crate::Ai::new(std::env::var("FR4_AI").unwrap().into());
        let pic = std::env::var("FR4_PIC").unwrap();
        let (size, file) = pic.split_once(':').unwrap();
        let (w, h) = size.split_once('x').unwrap();
        let (w, h): (usize, usize) = (w.parse().unwrap(), h.parse().unwrap());
        let rgb = std::fs::read(file).unwrap();
        let t = std::time::Instant::now();
        let f = ai.detect(w, h, &rgb).unwrap();
        eprintln!("{:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
        for d in &f {
            eprintln!("{} {:.3} {:.0},{:.0},{:.0},{:.0}", d.label, d.score, d.x * w as f32, d.y * h as f32, d.w * w as f32, d.h * h as f32);
        }
        assert!(f.iter().any(|d| d.label == "person"));
    }
}
