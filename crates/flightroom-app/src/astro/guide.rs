//! The guide beside the photo: how a night-sky photo is edited, step by step,
//! each step with a button to its tools in the right panel.

use super::Astro;
use crate::app::Shared;
use crate::theme::*;
use crate::widgets::{self, Kind as B};
use egui::{Sense, Stroke as Line, Ui};

pub(super) const WIDTH: f32 = 292.0;

struct Step {
    title: &'static str,
    /// The section of the right panel it's done in; "stack" and "export" open their windows.
    at: &'static str,
    text: &'static [&'static str],
}

const STEPS: [Step; 10] = [
    Step {
        title: "Take the photos",
        at: "",
        text: &[
            "Take many photos of the same part of the sky, in RAW. Twenty is a start, and fifty is much better.",
            "On a tripod, keep each one short enough that stars stay round: about 300 divided by the lens in mm gives the seconds, so 6 s at 50 mm. With a star tracker, 1 to 3 minutes.",
            "Then put the lens cap on and take 20 more with the same settings. These are darks, and they remove hot pixels.",
            "For flats, photograph something evenly lit, such as a white shirt over the lens, without touching the focus. They remove dust spots and dark corners.",
        ],
    },
    Step {
        title: "Stack them",
        at: "stack",
        text: &["Add your sky photos, and the darks and flats if you have them. Siril lines up the stars and combines the photos.", "This helps more than any slider: four times as many photos means half the noise."],
    },
    Step {
        title: "Trim the edges",
        at: "background",
        text: &["If the edges look ragged or dark, raise Trim edges until they're gone. Do it first, because bad edges confuse the next step."],
    },
    Step {
        title: "Remove light pollution",
        at: "background",
        text: &["Turn on Remove light pollution to even out the glow of cities and the moon.", "Look for dark rings around the nebula: they mean it took some of the nebula too. Then lower Tolerance, or switch to Simple."],
    },
    Step {
        title: "Fix the colors",
        at: "color",
        text: &[
            "For the truest colors, turn on Colors from the stars and choose what's in the photo. Siril finds it in the sky and compares your stars with a star catalog.",
            "Remove green noise is safe for almost everything except comets and a few small green nebulae.",
        ],
    },
    Step {
        title: "Clean it up",
        at: "detail",
        text: &["Denoise at 30 to 60 is usually enough. If the sky looks like plastic, it's too much.", "Sharpen only a clean stack, at about 10. Dark rings around stars mean it's too much."],
    },
    Step {
        title: "Stretch it",
        at: "stretch",
        text: &[
            "A night-sky photo starts almost black. Stretching brightens the dark parts, where the nebula is, and hardly touches the bright ones.",
            "Auto is a good start. Asinh keeps star colors best, Levels is the simplest by hand, and Hyperbolic gives the most control.",
            "Keep the sky dark gray, not black. In the histogram, the big hump should sit about a fifth of the way in, clear of the left edge.",
        ],
    },
    Step {
        title: "Bring out the nebula",
        at: "nebula",
        text: &[
            "Raise Faint glow and Structure first, then the colors you see: red is hydrogen, teal is oxygen, and blue is dust lit by stars.",
            "The brush does the same in one spot. It strengthens color that's in the photo and never adds one that isn't.",
            "Bright core holds back a burnt-out middle, such as Orion's.",
        ],
    },
    Step {
        title: "Calm the stars",
        at: "stars",
        text: &["Lower the stars a little, or make them smaller, so the nebula stands out. Take off purple rings with Purple fringe."],
    },
    Step {
        title: "Finish and export",
        at: "finish",
        text: &[
            "Use the curve for the last bit of contrast: pull the lower part down a little and the middle up a little.",
            "Press \\ to compare with before. If it looks overdone, take a break and come back.",
            "Export a TIFF to keep editing, or a JPEG to share. Edit in Develop, in the ⋯ menu, takes it on from here.",
        ],
    },
];

impl Astro {
    pub(super) fn guide_panel(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let mut now = self.guide.unwrap_or(0);
        let mut close = false;
        let mut go = None;
        egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 8, top: 10, bottom: 6 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Guide").font(semibold(15.0)).color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = widgets::icon_btn(ui, "x", "Close the guide", false, 28.0, 14.0).clicked();
                });
            });
        });
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 24 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, s) in STEPS.iter().enumerate() {
                    let on = i == now;
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::click());
                    let hot = on || resp.hovered();
                    let p = ui.painter();
                    let c = egui::pos2(r.left() + 9.0, r.center().y);
                    p.circle(c, 9.0, if on { ACCENT } else { widgets::PANEL }, Line::new(1.0, if on { ACCENT } else { LINE2 }));
                    p.text(c, egui::Align2::CENTER_CENTER, format!("{}", i + 1), semibold(11.0), if on { ACCENT_INK } else { TEXT2 });
                    p.text(egui::pos2(r.left() + 28.0, r.center().y), egui::Align2::LEFT_CENTER, s.title, semibold(13.0), if hot { TEXT } else { TEXT2 });
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        now = i;
                    }
                    if !on {
                        continue;
                    }
                    egui::Frame::new().inner_margin(egui::Margin { left: 28, right: 0, top: 0, bottom: 12 }).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        for t in s.text {
                            ui.add(egui::Label::new(egui::RichText::new(*t).size(13.0).color(TEXT2)).wrap());
                        }
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let label = match s.at {
                                "" => None,
                                "stack" => Some("Stack photos"),
                                _ if self.open.is_none() => None,
                                _ => Some("Show the tools"),
                            };
                            if let Some(l) = label {
                                if widgets::btn(ui, None, l, B::Normal, true).clicked() {
                                    go = Some(s.at);
                                }
                            }
                            if i + 1 < STEPS.len() && widgets::btn(ui, None, "Next", if label.is_none() { B::Normal } else { B::Ghost }, true).clicked() {
                                now = i + 1;
                            }
                        });
                    });
                }
            });
        });
        self.guide = (!close).then_some(now);
        match go {
            Some("stack") => {
                self.stack.get_or_insert_with(Default::default);
            }
            // Only that section open, so it's what's seen.
            Some(at) => {
                sh.cfg.astro_open = vec![at.into()];
                sh.cfg.panel = true;
                sh.cfg.save();
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn steps_lead_somewhere() {
        for s in &super::STEPS {
            assert!(["", "stack"].contains(&s.at) || super::super::panel::SECTIONS.iter().any(|x| x.0 == s.at), "{}", s.title);
        }
    }
}
