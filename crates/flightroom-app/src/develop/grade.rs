//! AI grade (3.x components/mood.jsx): type or pick a mood, and Flightroom
//! grades the photo to it, then gives the subject its own mask and grade.
//! What it makes is ordinary sliders, curve and one mask, all editable, and
//! one undo step. flightroom_engine::mood does the work; the vision model
//! (flightroom_ai::vision) looks at the photo first when Look is on.

use super::engine::{Done, Job};
use super::masking::{ai_glow, ai_part, ai_ring};
use super::Develop;
use crate::app::Shared;
use crate::theme::*;
use crate::widgets;
use egui::{CornerRadius, Sense, Stroke, Ui};
use flightroom_engine::masks::MAX_MASKS;
use flightroom_engine::mood::{self, Mood, Recipe};
use flightroom_engine::params::Settings;
use serde_json::{json, Value};
use std::collections::HashMap;

const STRENGTHS: [(f64, &str); 3] = [(0.6, "Subtle"), (1.0, "Normal"), (1.4, "Strong")];

/// Exposure and white balance as they were before this session's first AI grade
/// of a photo, so grading again starts from the photo, not from the last grade.
#[derive(Clone)]
struct From {
    exposure: f64,
    temp: f64,
    tint: f64,
    wb: String,
}

/// What the last grade did, for the note under the box.
pub struct Last {
    name: String,
    unknown: Vec<String>,
    subject: Option<&'static str>,
    saw: Option<String>,
    notes: Vec<String>,
    picked: bool,
}

/// A grade on its way.
struct Run {
    id: String,
    typed: Option<Mood>,
    from: From,
    base: Settings,
    /// Waiting for the subject (Subject is on and its model is there).
    subject: bool,
    subject_failed: bool,
    saw: Option<String>,
    r: Option<Recipe>,
    mood: Option<Mood>,
    notes: Vec<String>,
    graded: Option<(Box<Settings>, Vec<u8>, u32, u32, f64)>,
}

#[derive(Default)]
pub struct Grade {
    pub text: String,
    pub strength: f64,
    pub subject: bool,
    pub look: bool,
    loaded: bool,
    opts_changed: bool,
    /// What it's doing, and how far (0-1).
    pub busy: Option<(String, f32)>,
    run: Option<Run>,
    pub last: Option<Last>,
    started_from: HashMap<String, (From, [f64; 3])>,
    /// The vision model's download just finished: grade with the words waiting.
    pub resume: bool,
    waiting: Option<String>,
    /// Grade was pressed with these words.
    pub go: Option<String>,
}

fn words(t: &str) -> Vec<String> {
    t.to_lowercase().split([' ', ',']).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// A chip adds its word to the mood, or takes it out again.
fn toggle_word(t: &str, w: &str) -> String {
    let lw = w.to_lowercase();
    if words(t).contains(&lw) {
        return t.split([' ', ',']).filter(|x| !x.is_empty() && x.to_lowercase() != lw).collect::<Vec<_>>().join(" ");
    }
    if t.trim().is_empty() {
        lw
    } else {
        format!("{} {lw}", t.trim())
    }
}

impl Develop {
    /// Reads Grade's options from the settings file once, and writes them back when they change.
    pub(super) fn grade_opts(&mut self, sh: &mut Shared) {
        if !self.gr.loaded {
            self.gr.loaded = true;
            self.gr.strength = sh.cfg.mood_strength;
            self.gr.subject = sh.cfg.mood_subject;
            self.gr.look = sh.cfg.mood_look;
        }
        if self.gr.opts_changed {
            self.gr.opts_changed = false;
            sh.cfg.mood_strength = self.gr.strength;
            sh.cfg.mood_subject = self.gr.subject;
            sh.cfg.mood_look = self.gr.look;
            sh.cfg.save();
        }
        if let Some(t) = self.gr.go.take() {
            self.grade(sh, &t);
        }
        if self.gr.resume {
            self.gr.resume = false;
            if let Some(t) = self.gr.waiting.take() {
                self.grade(sh, &t);
            }
        }
    }

    /// Screenshot test: grades with these words; then says when it is done.
    #[cfg(test)]
    pub fn test_grade(&mut self, sh: &mut Shared, t: &str) {
        self.gr.text = t.to_string();
        self.grade(sh, t);
    }

    #[cfg(test)]
    pub fn test_grading(&self) -> bool {
        self.gr.run.is_some() || self.gr.busy.is_some()
    }

    /// Another photo: a grade still working stops (its result would land on the new photo).
    pub(super) fn grade_photo_changed(&mut self) {
        self.gr.run = None;
        self.gr.busy = None;
        self.gr.last = None;
    }

    pub(super) fn grade_working(&self) -> bool {
        self.gr.busy.is_some() || self.gr.run.is_some()
    }

    pub(super) fn grade_cancel(&mut self) {
        self.gr.run = None;
        self.gr.busy = None;
    }

    /// Starts an AI grade for the open photo.
    pub(super) fn grade(&mut self, sh: &mut Shared, text: &str) {
        if self.gr.busy.is_some() {
            return;
        }
        let Some(o) = &self.open else { return };
        let typed = mood::parse_mood(text);
        if !text.trim().is_empty() && typed.is_none() {
            sh.say(format!("\"{}\" isn't something AI grade knows yet. Try a mood like dreamy, warm, moody or teal, or an ask like \"make the subject pop\" or \"darker background\".", text.trim()));
            return;
        }
        if typed.is_none() && !self.gr.look {
            sh.say("Type a mood, or turn on Look so AI can pick one.".into());
            return;
        }
        let id = o.id.clone();
        let s = &o.s;
        // Start from the photo's own exposure and white balance if they're still what the last grade set.
        let from = match self.gr.started_from.get(&id) {
            Some((f, set)) if set[0] == s.g("exposure") && set[1] == s.g("temp") && set[2] == s.g("tint") => f.clone(),
            _ => From { exposure: s.g("exposure"), temp: s.g("temp"), tint: s.g("tint"), wb: s.wb.clone() },
        };
        let mut base = s.clone();
        base.set("exposure", from.exposure);
        base.set("temp", from.temp);
        base.set("tint", from.tint);
        base.wb = from.wb.clone();
        let look = self.gr.look;
        if look && !self.mk.ai.ready("grade") {
            let size = self.mk.status().and_then(|st| st.sizes.get("grade").copied()).unwrap_or(0);
            self.mk.download = Some(super::masking::Download::new("grade", size));
            self.mk.refresh_status();
            self.gr.waiting = Some(text.to_string());
            return;
        }
        // The subject is found while the grade is worked out (it's the slow part).
        let subject = (self.gr.subject || typed.as_ref().is_some_and(|m| m.wants_subject())) && self.mk.ai.ready("subject");
        if subject && self.mk.subject_for(&id).is_none() {
            if let Some(e) = &self.engine {
                e.send(Job::Ai { id: id.clone(), s: Box::new(base.clone()), task: "subject".into() });
            }
        }
        self.gr.run = Some(Run {
            id: id.clone(),
            typed,
            from,
            base: base.clone(),
            subject,
            subject_failed: false,
            saw: None,
            r: None,
            mood: None,
            notes: vec![],
            graded: None,
        });
        if look {
            self.gr.busy = Some(("Looking at the photo".into(), 0.03));
            let flat = mood::look_settings(&base, &mood::recipe_for(&Mood::default(), 0.0));
            if let Some(e) = &self.engine {
                e.send(Job::Look { id, s: Box::new(flat) });
            }
        } else {
            self.gr.busy = Some(("Reading the photo".into(), 0.05));
            self.grade_solve(sh);
        }
    }

    /// The mood is known (typed, or from what the vision model saw): grade to it.
    fn grade_solve(&mut self, sh: &mut Shared) {
        let strength = self.gr.strength;
        let Some(run) = &mut self.gr.run else { return };
        let scene = mood::read_scene(run.saw.as_deref().unwrap_or(""));
        let m = match run.typed.clone().or_else(|| run.saw.as_deref().map(mood::auto_mood)) {
            Some(m) => m,
            None => {
                sh.say("Type a mood, or turn on Look so AI can pick one.".into());
                self.grade_cancel();
                return;
            }
        };
        let mut r = mood::recipe_for(&m, strength);
        run.notes = mood::scene_recipe(&mut r, &scene, strength);
        run.mood = Some(m);
        run.r = Some(r.clone());
        let (id, base) = (run.id.clone(), Box::new(run.base.clone()));
        self.gr.busy = Some(("Trying the sliders on this photo".into(), 0.1));
        if let Some(e) = &self.engine {
            e.send(Job::Grade { id, base, r: Box::new(r) });
        }
    }

    /// Takes in what the engine sends back for a grade. Returns false for messages that aren't the grade's.
    pub(super) fn grade_done(&mut self, sh: &mut Shared, m: &Done) -> bool {
        let live = self.gr.run.as_ref().map(|r| r.id.clone());
        match m {
            Done::Saw { id, text } if live.as_deref() == Some(id.as_str()) => {
                match text {
                    Ok(t) => {
                        if let Some(r) = &mut self.gr.run {
                            r.saw = Some(t.clone());
                        }
                    }
                    Err(e) => sh.say(format!("The vision model didn't run ({e}), so this grade is from your words only.")),
                }
                self.grade_solve(sh);
                true
            }
            Done::GradeStep { id, step, steps } if live.as_deref() == Some(id.as_str()) => {
                let label = if *step <= 6 { "Trying the sliders on this photo" } else { "Grading" };
                self.gr.busy = Some((label.into(), 0.1 + 0.55 * (*step as f32 / *steps as f32)));
                true
            }
            Done::Graded { id, settings, last, w, h, chroma } if live.as_deref() == Some(id.as_str()) => {
                if let Some(r) = &mut self.gr.run {
                    r.graded = Some((settings.clone(), last.clone(), *w, *h, *chroma));
                }
                self.gr.busy = Some(("Finding the subject".into(), 0.7));
                sh.ai_done("AI grade is done", "");
                self.grade_finish();
                true
            }
            Done::GradeFailed { id, err } if live.as_deref() == Some(id.as_str()) => {
                sh.say(format!("AI grade didn't work: {err}"));
                self.grade_cancel();
                true
            }
            Done::AiFailed { id, task, .. } if task == "subject" && live.as_deref() == Some(id.as_str()) && self.gr.run.as_ref().is_some_and(|r| r.subject) => {
                if let Some(r) = &mut self.gr.run {
                    r.subject_failed = true;
                }
                self.grade_finish();
                true
            }
            _ => false,
        }
    }

    /// Puts the grade on the photo once it (and the subject, when wanted) is in.
    pub(super) fn grade_finish(&mut self) {
        let Some(run) = &self.gr.run else { return };
        if run.graded.is_none() {
            return;
        }
        let sub = if run.subject && !run.subject_failed {
            match self.mk.subject_for(&run.id) {
                Some(s) => Some(s),
                None => return, // still finding it
            }
        } else {
            None
        };
        let run = self.gr.run.take().unwrap();
        self.gr.busy = None;
        let (settings, last, w, h, chroma) = run.graded.unwrap();
        let r = run.r.unwrap_or_default();
        let m = run.mood.unwrap_or_default();
        let mut mask: Option<Value> = None;
        let mut subject_note = None;
        if let Some((mw, mh, data)) = sub {
            subject_note = Some("no clear subject");
            let (inw, outw) = mood::mask_weights(&data, mw as usize, mh as usize, w as usize, h as usize);
            let adj = mood::subject_adjust(mood::measure(&last, Some(&inw)), mood::measure(&last, Some(&outw)), &r, chroma);
            if let Some(adj) = adj {
                let pid = self.mk.new_id();
                let mid = self.mk.new_id();
                let part = ai_part(pid, "subject", mw, mh, &data, "add");
                let a: serde_json::Map<String, Value> = adj.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
                mask = Some(json!({ "id": mid, "name": "Mood subject", "amount": 100, "invert": false, "hidden": false, "adj": a, "parts": [part], "mood": true }));
                subject_note = Some("subject graded separately");
            }
        }
        let keys = mood::mood_keys();
        let g = *settings;
        self.change(
            |s| {
                s.wb = g.wb.clone();
                for k in ["exposure", "temp", "tint", "glowStyle"] {
                    s.set(k, g.g(k));
                }
                for k in &keys {
                    s.set(k, g.g(k));
                }
                s.curves[0] = g.curves[0].clone();
                s.bw = g.bw;
                s.masks.retain(|m| m.get("mood").and_then(Value::as_bool) != Some(true));
                if let Some(mk) = mask.clone() {
                    if s.masks.len() < MAX_MASKS {
                        s.masks.push(mk);
                        s.masks_owned = true;
                    }
                }
            },
            true,
        );
        self.gr.started_from.insert(run.id.clone(), (run.from, [g.g("exposure"), g.g("temp"), g.g("tint")]));
        self.gr.last = Some(Last { name: m.name, unknown: m.unknown, subject: subject_note, saw: run.saw, notes: run.notes, picked: run.typed.is_none() });
    }

    /// The AI grade box at the top of Develop's right panel.
    pub(super) fn grade_ui(&mut self, ui: &mut Ui) {
        let busy = self.gr.busy.clone();
        let look = self.gr.look;
        let mut go = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let hint = if look { "A mood, or empty for AI" } else { "Describe a mood..." };
            let w = (ui.available_width() - 88.0).max(80.0);
            let r = ui
                .add_enabled(busy.is_none(), egui::TextEdit::singleline(&mut self.gr.text).hint_text(hint).desired_width(w).font(egui::FontId::proportional(13.0)).margin(egui::Margin::symmetric(8, 6)))
                .on_hover_text(format!(
                    "Any words: dreamy, warm, moody teal, faded film, golden hour, halation, vignette...{}",
                    if look { " Leave it empty and AI picks a mood for the photo." } else { "" }
                ));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            let can = busy.is_none() && (!self.gr.text.trim().is_empty() || look);
            let slot = ui.painter().add(egui::Shape::Noop);
            let b = ui.add_enabled_ui(can, |ui| widgets::btn(ui, Some("ai"), "Grade", widgets::Kind::Normal, true)).inner;
            ai_glow(ui, slot, b.rect, busy.is_some());
            ai_ring(ui, b.rect.expand(1.0), busy.is_some());
            if b.on_hover_text("AI on this computer looks at the photo and grades it to the mood: the result is normal sliders, effects and a mask you can change").clicked() {
                go = true;
            }
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            for m in mood::MOOD_CHIPS {
                let on = words(&self.gr.text).contains(&m.to_lowercase());
                let b = egui::Button::new(egui::RichText::new(m).size(12.0).color(if on { TEXT } else { TEXT2 })).fill(if on { SEL } else { egui::Color32::TRANSPARENT }).stroke(Stroke::new(1.0, LINE2)).corner_radius(CornerRadius::same(12)).min_size(egui::vec2(0.0, 24.0));
                let tip = if on { "Take it out of the mood" } else { "Add to the mood (pick several, then Grade)" };
                if ui.add_enabled(busy.is_none(), b).on_hover_text(tip).clicked() {
                    self.gr.text = toggle_word(&self.gr.text, m);
                }
            }
        });
        ui.add_space(8.0);
        if let Some((label, at)) = &busy {
            let r = ui.allocate_space(egui::vec2(ui.available_width(), 8.0)).1;
            ui.painter().rect_filled(r, CornerRadius::same(4), WELL);
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(r.width() * at.clamp(0.0, 1.0), r.height())), CornerRadius::same(4), ACCENT);
            ai_ring(ui, r.expand(3.0), true);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(widgets::dim(format!("{label}...")));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Label::new(egui::RichText::new("Cancel").size(12.0).color(MUTED)).sense(Sense::click())).clicked() {
                        self.grade_cancel();
                    }
                });
            });
        } else {
            ui.horizontal(|ui| {
                let mut st = STRENGTHS.iter().position(|s| s.0 == self.gr.strength).unwrap_or(1);
                let opts: Vec<(usize, &str)> = STRENGTHS.iter().enumerate().map(|(i, s)| (i, s.1)).collect();
                if widgets::seg_small(ui, &mut st, &opts) {
                    self.gr.strength = STRENGTHS[st].0;
                    self.gr.opts_changed = true;
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if crate::widgets::check(ui, &mut self.gr.subject, "Subject").on_hover_text("Finds the subject with AI and gives it its own mask and grade, so it stands out in the mood").changed() {
                    self.gr.opts_changed = true;
                }
                if crate::widgets::check(ui, &mut self.gr.look, "Look").on_hover_text("A vision model on this computer looks at the photo first (the place, the light, the subject) and the grade, glow and vignette follow what it sees").changed() {
                    self.gr.opts_changed = true;
                }
            });
        }
        if let Some(l) = &self.gr.last {
            ui.add_space(6.0);
            if let Some(saw) = &l.saw {
                ui.label(widgets::faint(format!("AI saw: {saw}"))).on_hover_text("What the vision model saw in the photo");
            }
            let mut extra: Vec<String> = l.notes.clone();
            if let Some(s) = l.subject {
                extra.push(s.to_string());
            }
            let extra: String = extra.iter().map(|n| format!(", {n}")).collect();
            let skipped = if l.unknown.is_empty() { String::new() } else { format!(" Skipped: {}.", l.unknown.join(", ")) };
            ui.label(widgets::faint(format!("{} \u{201c}{}\u{201d}{extra}. {} undoes it.{skipped}", if l.picked { "AI picked" } else { "Graded" }, l.name, crate::native::t("Ctrl+Z"))));
        }
        if go {
            self.gr.go = Some(self.gr.text.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn chips_add_and_take_words() {
        assert_eq!(super::toggle_word("", "Warm"), "warm");
        assert_eq!(super::toggle_word("moody", "Warm"), "moody warm");
        assert_eq!(super::toggle_word("moody warm", "Warm"), "moody");
    }
}

impl Grade {
    /// An AI grade is under way.
    pub(super) fn running(&self) -> bool {
        self.run.is_some()
    }
}
