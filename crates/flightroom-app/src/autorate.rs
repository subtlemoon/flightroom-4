//! Culling's auto-rate on this side (3.x cull.jsx's analyze/applyAll and
//! measure.worker.js): measures a folder's photos on a few threads, keeps the
//! results per folder, and turns them into suggested stars. The measuring
//! itself is flightroom-core's autorate; the subject detector is flightroom-ai's.

use crate::images::{decode_jpeg, rotation, turn_picture};
use flightroom_ai::Ai;
use flightroom_core::autorate::{self as ar, Analysis, Measured, Rect, Suggestion};
use flightroom_core::formats;
use flightroom_core::library::{photo_file, Photo, Photos};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

fn dir() -> PathBuf {
    crate::config::data_dir().join("autorate")
}

enum Msg {
    /// What the run is doing besides measuring (getting the AI runtime).
    Note(Option<String>),
    One(String, Option<Measured>),
    Finished,
}

pub struct Run {
    pub done: usize,
    pub total: usize,
    pub note: Option<String>,
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    folder: String,
}

/// What a frame of polling brought.
#[derive(Default)]
pub struct Polled {
    /// New measurements came in.
    pub more: bool,
    /// A run ended: photos measured, and whether it was stopped.
    pub finished: Option<(usize, bool)>,
}

#[derive(Default)]
pub struct AutoRate {
    folder: Option<String>,
    pub a: Analysis,
    pub sug: HashMap<String, Suggestion>,
    pub run: Option<Run>,
    pub dialog: bool,
    /// The pointer is on the suggestion: the stage outlines the subject.
    pub hover: bool,
    stale: bool,
}

impl AutoRate {
    /// A folder's saved results (the run of another folder is stopped and kept).
    pub fn load(&mut self, folder: &str) {
        if self.folder.as_deref() == Some(folder) {
            return;
        }
        self.stop();
        self.a = ar::load_analysis(&dir(), folder);
        self.folder = Some(folder.to_string());
        self.sug.clear();
        self.stale = true;
    }

    fn save(&self) {
        if let Some(f) = &self.folder {
            if let Err(e) = ar::save_analysis(&dir(), f, &self.a) {
                eprintln!("[auto-rate] couldn't save: {e}");
            }
        }
    }

    pub fn measured(&self, id: &str) -> Option<&Measured> {
        self.a.measured.get(id)
    }

    pub fn measured_count(&self, photos: &[Photo]) -> usize {
        photos.iter().filter(|p| self.a.measured.contains_key(&p.id)).count()
    }

    /// Suggestions for the measured photos, in folder order (worked out again after new measurements).
    pub fn refresh(&mut self, photos: &[Photo]) {
        if !self.stale {
            return;
        }
        self.stale = false;
        let items: Vec<(&str, &str, &Measured)> = photos.iter().filter_map(|p| self.a.measured.get(&p.id).map(|m| (p.id.as_str(), p.name.as_str(), m))).collect();
        self.sug = ar::suggest(&items);
    }

    /// Auto-rate never changes stars you gave yourself: only unrated photos, or ones it rated.
    pub fn may_rate(&self, id: &str, rating: i32) -> bool {
        rating <= 0 || self.a.applied.get(id) == Some(&rating)
    }

    /// Notes stars auto-rate wrote (accepting one suggestion or all).
    pub fn applied(&mut self, ids: &[(String, i32)]) {
        for (id, n) in ids {
            self.a.applied.insert(id.clone(), *n);
        }
        self.save();
    }

    /// Photos deleted: their results go too.
    pub fn forget(&mut self, ids: &[String]) {
        for id in ids {
            self.a.measured.remove(id);
            self.a.applied.remove(id);
        }
        self.stale = true;
        self.save();
    }

    /// Start over: measurements go (stars it wrote are still known as its own).
    pub fn reset(&mut self) {
        self.stop();
        self.a.measured.clear();
        self.sug.clear();
        self.stale = true;
        self.save();
    }

    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    /// Measures every photo not measured yet, a few at a time.
    pub fn analyze(&mut self, ctx: &egui::Context, photos: &Arc<Photos>, ai: &Arc<Ai>, list: &[Photo]) {
        let Some(folder) = self.folder.clone() else { return };
        if self.run.is_some() {
            return;
        }
        let todo: Vec<String> = list.iter().filter(|p| !self.a.measured.contains_key(&p.id)).map(|p| p.id.clone()).collect();
        if todo.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.run = Some(Run { done: 0, total: todo.len(), note: None, rx, cancel: cancel.clone(), folder });
        let (photos, ai, ctx) = (photos.clone(), ai.clone(), ctx.clone());
        std::thread::Builder::new()
            .name("auto-rate".into())
            .spawn(move || {
                let started = std::time::Instant::now();
                // The detector needs the AI runtime (a small download, once). Without it, photos are judged on the whole frame.
                let mut detector = true;
                if !ai.ready("runtime") {
                    let _ = tx.send(Msg::Note(Some("Getting the AI runtime…".into())));
                    ctx.request_repaint();
                    if let Err(e) = ai.install("runtime", |_, _| {}) {
                        eprintln!("[auto-rate] no AI runtime: {e}");
                        detector = false;
                    }
                }
                if detector {
                    if let Err(e) = ai.detect(8, 8, &[0u8; 192]) {
                        eprintln!("[auto-rate] subject detection unavailable: {e}");
                        detector = false;
                    }
                }
                let _ = tx.send(Msg::Note((!detector).then(|| crate::native::t("Subjects can't be found on this PC, so focus is judged on the whole frame").into())));
                let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
                let pool = rayon::ThreadPoolBuilder::new().num_threads(cores.saturating_sub(2).clamp(1, 4)).thread_name(|i| format!("auto-rate-{i}")).build().expect("auto-rate pool");
                let det = detector.then_some(&*ai);
                pool.install(|| {
                    use rayon::prelude::*;
                    todo.par_iter().for_each(|id| {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let m = measure_one(&photos, det, id);
                        if !cancel.load(Ordering::Relaxed) {
                            let _ = tx.send(Msg::One(id.clone(), m));
                            ctx.request_repaint();
                        }
                    });
                });
                eprintln!("[auto-rate] measured {} photos in {} ms", todo.len(), started.elapsed().as_millis());
                let _ = tx.send(Msg::Finished);
                ctx.request_repaint();
            })
            .expect("auto-rate thread");
    }

    /// Stops a run; what it measured so far is kept.
    pub fn stop(&mut self) {
        if let Some(r) = &self.run {
            r.cancel.store(true, Ordering::Relaxed);
        }
        self.poll();
        if let Some(r) = self.run.take() {
            // The photos it was in the middle of are measured next time.
            r.cancel.store(true, Ordering::Relaxed);
            self.save();
        }
    }

    pub fn poll(&mut self) -> Polled {
        let mut out = Polled::default();
        let Some(run) = &mut self.run else { return out };
        let mut finished = false;
        while let Ok(m) = run.rx.try_recv() {
            match m {
                Msg::Note(n) => run.note = n,
                Msg::One(id, m) => {
                    run.done += 1;
                    if let Some(m) = m {
                        if self.folder.as_deref() == Some(run.folder.as_str()) {
                            self.a.measured.insert(id, m);
                            out.more = true;
                        }
                    }
                }
                Msg::Finished => finished = true,
            }
        }
        if out.more {
            self.stale = true;
        }
        if finished {
            let r = self.run.take().unwrap();
            out.finished = Some((r.done, r.cancel.load(Ordering::Relaxed)));
            self.save();
        }
        out
    }
}

/// One photo's measurements (3.x measure.worker.js): its small preview upright,
/// the subject in it, and the subject's blur on the full-size preview.
fn measure_one(photos: &Photos, ai: Option<&Ai>, id: &str) -> Option<Measured> {
    let file = Path::new(photo_file(id));
    let (_, info) = photos.info(file).ok()?;
    let rot = rotation(info.orientation);
    // The camera's small preview; without one, the big one made small here (not the
    // window's cached copy, which may not be written yet), so results don't depend on what was shown first.
    let own = info.thumb.is_some() || info.decoded.is_some();
    let small = match own.then(|| photos.thumb(file).and_then(|j| decode_jpeg(&j))).flatten() {
        Some(p) => p,
        None => formats::shrink(&decode_jpeg(&photos.preview(file)?)?, 640),
    };
    let pic = turn_picture(small, rot);
    let subject = ai.and_then(|ai| {
        let all = ar::detect_all(pic.w, pic.h, &pic.rgb, |w, h, px| {
            ai.detect(w, h, px)
                .map(|f| f.into_iter().map(|d| (d.label.to_string(), d.score as f64, Rect { x: d.x as f64, y: d.y as f64, w: d.w as f64, h: d.h as f64 })).collect())
                .unwrap_or_default()
        });
        ar::find_subject(&all)
    });
    let blur = photos
        .meta(file)
        .and_then(|m| m.size)
        .and_then(|(pw, ph)| {
            let (x, y, w, h) = ar::full_area(pw, ph, rot, subject.as_ref())?;
            let (gw, gh, g) = ar::jpeg_gray(&photos.preview(file)?, x, y, w, h)?;
            if gw < 48 || gh < 48 {
                return None;
            }
            ar::blur_of(&g, gw, gh)
        })
        .map(|b| (b * 1000.0).round() / 1000.0);
    let mut m = ar::measure(pic.w, pic.h, &pic.rgb, subject, blur);
    m.taken_at = info.taken_at.clone();
    Some(m)
}

#[cfg(test)]
mod tests {
    /// FR4_SHOOT=<folder of photos> FR4_AI=<models folder> cargo test --release -p flightroom-app measures_a_folder -- --ignored --nocapture
    #[test]
    #[ignore]
    fn measures_a_folder() {
        let shoot = std::env::var("FR4_SHOOT").unwrap();
        let ai = flightroom_ai::Ai::new(std::env::var("FR4_AI").unwrap().into());
        let photos = flightroom_core::library::Photos::new(std::env::temp_dir().join("fr4-autorate-thumbs"));
        let list = flightroom_core::library::scan_photos(std::path::Path::new(&shoot), false).unwrap();
        let mut ms = Vec::new();
        for p in &list {
            let t = std::time::Instant::now();
            let m = super::measure_one(&photos, Some(&ai), &p.id).unwrap();
            eprintln!("{} {:.0} ms: {:?} blur {:?} sharp {} crisp {:?}", p.name, t.elapsed().as_secs_f64() * 1000.0, m.subject.as_ref().map(|s| (&s.label, s.score)), m.blur, m.sharp, m.crisp);
            ms.push((p.id.clone(), p.name.clone(), m));
        }
        let items: Vec<(&str, &str, &flightroom_core::autorate::Measured)> = ms.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c)).collect();
        let s = flightroom_core::autorate::suggest(&items);
        for (id, name, _) in &items {
            eprintln!("{name}: {} {:?}", "★".repeat(s[*id].stars as usize), s[*id].reasons);
        }
    }
}
