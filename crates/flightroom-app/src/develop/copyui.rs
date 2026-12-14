//! Develop's Copy Settings (Ctrl+C), Paste (Ctrl+V), picking several photos in
//! the filmstrip, and the Presets section (3.x components/copy.jsx).

use super::copy::{self, Preset};
use super::Develop;
use crate::app::Shared;
use crate::theme::*;
use crate::widgets;
use egui::Ui;
use serde_json::{Map, Value};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Cp {
    /// Photos picked in the filmstrip besides the one on screen (Ctrl+click, Shift+click, Ctrl+A).
    pub picked: HashSet<String>,
    /// Where a Shift+click range starts.
    pub anchor: Option<usize>,
    /// The copied settings and which groups they came from.
    pub(super) clip: Option<(Map<String, Value>, Vec<String>)>,
    /// The groups last copied (the dialog starts with them).
    groups: Option<Vec<String>>,
    dlg: Option<Dlg>,
    presets: Option<Vec<Preset>>,
    /// A preset under the pointer: shown on the photo until the pointer leaves.
    pub hover: Option<Map<String, Value>>,
    hover_id: Option<String>,
    /// Settings to put on the target photos at the next frame (needs Shared).
    pending: Option<(Map<String, Value>, String)>,
}

struct Dlg {
    naming: bool,
    name: String,
    groups: Vec<String>,
}

impl Cp {
    fn presets(&mut self) -> &mut Vec<Preset> {
        self.presets.get_or_insert_with(copy::load_presets)
    }
}

impl Develop {
    /// The photos an action applies to: the one on screen and any picked in the filmstrip.
    fn targets(&self) -> Vec<usize> {
        (0..self.list.len()).filter(|&i| i == self.cur || self.cp.picked.contains(&self.list[i].id)).collect()
    }

    pub(super) fn open_copy(&mut self) {
        if self.open.as_ref().is_some_and(|o| o.problem.is_none()) {
            let groups = self.cp.groups.clone().unwrap_or_else(copy::default_groups);
            self.cp.dlg = Some(Dlg { naming: false, name: String::new(), groups });
        }
    }

    fn new_preset(&mut self) {
        if self.open.as_ref().is_some_and(|o| o.problem.is_none()) {
            self.cp.dlg = Some(Dlg { naming: true, name: String::new(), groups: copy::default_groups() });
        }
    }

    pub(super) fn paste(&mut self) {
        if let Some((part, _)) = &self.cp.clip {
            self.cp.pending = Some((part.clone(), "Settings pasted to".into()));
        }
    }

    fn apply_preset(&mut self, p: &Preset) {
        self.cp.hover = None;
        self.cp.hover_id = None;
        self.dirty = true;
        self.cp.pending = Some((p.part.clone(), format!("{} applied to", p.name)));
    }

    /// Puts pending settings onto the target photos. The one on screen changes
    /// at once (one undo step); the others get them written to their sidecars,
    /// without decoding their RAW files.
    pub(super) fn copy_frame(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        if let Some((part, what)) = self.cp.pending.take() {
            let mut n = 0;
            for i in self.targets() {
                if i == self.cur {
                    let Some(o) = &self.open else { continue };
                    if o.problem.is_some() {
                        continue;
                    }
                    let a = o.as_shot;
                    self.change(|s| *s = copy::apply_to(s, &part, Some(a)), true);
                } else {
                    let p = &mut self.list[i];
                    sh.paste_develop(p.sidecar.clone(), part.clone());
                    p.developed = true;
                }
                n += 1;
            }
            if n > 0 {
                sh.say(if n > 1 { format!("{what} {n} photos") } else { format!("{what} this photo") });
            }
        }
        self.copy_dialog(ctx, sh);
    }

    fn copy_dialog(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        let Some(d) = &mut self.cp.dlg else { return };
        let mut done = false;
        let mut close = false;
        egui::Window::new(if d.naming { "New preset" } else { "Copy settings" })
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center() - egui::vec2(220.0, 200.0))
            .default_width(440.0)
            .show(ctx, |ui| {
                if d.naming {
                    let r = ui.add(egui::TextEdit::singleline(&mut d.name).hint_text("Preset name").desired_width(400.0));
                    if !r.has_focus() && d.name.is_empty() && !r.lost_focus() {
                        r.request_focus();
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        done = true;
                    }
                    ui.add_space(8.0);
                }
                egui::Grid::new("copy-groups").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                    for (k, (id, label, _)) in copy::COPY_GROUPS.iter().enumerate() {
                        let mut on = d.groups.iter().any(|g| g == id);
                        if crate::widgets::check(ui, &mut on, *label).changed() {
                            if on {
                                d.groups.push(id.to_string());
                            } else {
                                d.groups.retain(|g| g != id);
                            }
                        }
                        if k % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
                ui.add_space(8.0);
                ui.label(widgets::dim(if d.naming {
                    "The preset keeps these settings of this photo."
                } else {
                    "Paste with Ctrl+V. Pick several photos in the filmstrip first (Ctrl+click, Shift+click, Ctrl+A) to paste onto all of them."
                }));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let ok = !d.groups.is_empty() && (!d.naming || !d.name.trim().is_empty());
                    if ui.add_enabled_ui(ok, |ui| widgets::primary(ui, if d.naming { "Create" } else { "Copy" })).inner.clicked() {
                        done = true;
                    }
                    if widgets::button(ui, "Cancel").clicked() {
                        close = true;
                    }
                    ui.add_space(12.0);
                    if ui.small_button("Check all").clicked() {
                        d.groups = copy::COPY_GROUPS.iter().map(|g| g.0.to_string()).collect();
                    }
                    if ui.small_button("Check none").clicked() {
                        d.groups.clear();
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if !d.naming && ctx.input(|i| i.key_pressed(egui::Key::Enter)) && !d.groups.is_empty() {
            done = true;
        }
        let ok = !d.groups.is_empty() && (!d.naming || !d.name.trim().is_empty());
        if done && ok {
            let d = self.cp.dlg.take().unwrap();
            let Some(o) = &self.open else { return };
            let part = copy::pick(&o.s, &d.groups);
            if d.naming {
                let name = d.name.trim().to_string();
                let list = self.cp.presets();
                list.push(Preset { id: copy::new_preset_id(), name: name.clone(), groups: d.groups, part });
                list.sort_by_key(|p| p.name.to_lowercase());
                copy::save_presets(list);
                sh.say(format!("Preset \"{name}\" saved"));
            } else {
                self.cp.groups = Some(d.groups.clone());
                self.cp.clip = Some((part, d.groups));
                sh.say("Settings copied".into());
            }
        } else if close {
            self.cp.dlg = None;
        }
    }

    /// Filmstrip click: plain picks one photo, Ctrl adds or removes, Shift picks a range.
    pub(super) fn strip_click(&mut self, k: usize, m: egui::Modifiers) -> bool {
        if m.command {
            let id = self.list[k].id.clone();
            if k != self.cur && !self.cp.picked.remove(&id) {
                self.cp.picked.insert(id);
            }
            self.cp.anchor = Some(k);
            return false;
        }
        if m.shift {
            let a = self.cp.anchor.unwrap_or(self.cur);
            let (lo, hi) = (a.min(k), a.max(k));
            self.cp.picked = (lo..=hi).map(|i| self.list[i].id.clone()).collect();
            return false;
        }
        self.cp.picked.clear();
        self.cp.anchor = Some(k);
        true
    }

    pub(super) fn pick_all(&mut self) {
        self.cp.picked = self.list.iter().map(|p| p.id.clone()).collect();
    }

    /// Right-click on a filmstrip photo.
    pub(super) fn strip_menu(&mut self, ui: &mut Ui) {
        let n = self.targets().len();
        let ready = self.open.as_ref().is_some_and(|o| o.problem.is_none());
        if ui.add_enabled(ready, egui::Button::new("Copy settings…").shortcut_text("Ctrl+C")).clicked() {
            self.open_copy();
            ui.close();
        }
        let label = if n > 1 { format!("Paste settings to {n} photos") } else { "Paste settings".into() };
        if ui.add_enabled(self.cp.clip.is_some(), egui::Button::new(label).shortcut_text("Ctrl+V")).clicked() {
            self.paste();
            ui.close();
        }
        ui.separator();
        let auto = ready && !self.rt.on;
        if ui.add_enabled(auto, egui::Button::new("Auto tone")).clicked() {
            self.auto(super::engine::Auto::Tone);
            ui.close();
        }
        if ui.add_enabled(auto, egui::Button::new("Auto white balance")).clicked() {
            self.auto(super::engine::Auto::Wb);
            ui.close();
        }
        ui.separator();
        let label = if n > 1 { format!("Apply preset to {n} photos") } else { "Apply preset".into() };
        ui.add_enabled_ui(ready, |ui| {
            ui.menu_button(label, |ui| {
                let mine = self.cp.presets().clone();
                let mut chosen = None;
                for (head, list) in [("Yours", mine), ("Flightroom", copy::built_in()), ("Glow", copy::glow_built_in())] {
                    if list.is_empty() {
                        continue;
                    }
                    ui.label(egui::RichText::new(head).size(11.0).color(MUTED));
                    for p in list {
                        if ui.button(&p.name).clicked() {
                            chosen = Some(p);
                        }
                    }
                }
                if let Some(p) = chosen {
                    self.apply_preset(&p);
                    ui.close();
                }
            });
        });
        if ui.add_enabled(ready, egui::Button::new("New preset from this photo…")).clicked() {
            self.new_preset();
            ui.close();
        }
    }

    /// Presets (3.x PresetPanel): a toggle and +, then Yours / Flightroom / Glow.
    /// Hover a preset to see it on the photo, click to apply, right-click for more.
    pub(super) fn presets_block(&mut self, ui: &mut Ui, open: &mut bool, enabled: bool) {
        let mut new = false;
        ui.horizontal(|ui| {
            ui.set_height(20.0);
            super::masking::section_toggle(ui, "Presets", open);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled_ui(enabled, |ui| widgets::icon_btn(ui, "plus", "New preset from this photo", false, 20.0, 13.0)).inner.clicked() {
                    new = true;
                }
            });
        });
        if new {
            self.new_preset();
        }
        if !*open {
            self.presets_closed();
            return;
        }
        let mine = self.cp.presets().clone();
        let mut hovered: Option<Preset> = None;
        let mut apply = None;
        let mut delete = None;
        let n = self.targets().len();
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if n > 1 {
                ui.label(widgets::faint(format!("Applies to the {n} picked photos.")));
            }
            egui::ScrollArea::vertical().id_salt("preset-list").max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                for (head, list, own) in [("Yours", mine, true), ("Flightroom", copy::built_in(), false), ("Glow", copy::glow_built_in(), false)] {
                    if list.is_empty() {
                        continue;
                    }
                    let (hr, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
                    ui.painter().text(egui::pos2(hr.left() + 8.0, hr.bottom() - 2.0), egui::Align2::LEFT_BOTTOM, head, egui::FontId::proportional(12.0), MUTED);
                    for p in list {
                        let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::click());
                        let hot = r.hovered() && enabled;
                        if hot {
                            ui.painter().rect_filled(rect, egui::CornerRadius::same(R), widgets::PANEL2);
                        }
                        ui.painter().text(rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, &p.name, egui::FontId::proportional(13.0), if hot { TEXT } else { TEXT2 });
                        let mut del_hit = false;
                        if own && r.hovered() {
                            let xr = egui::Rect::from_center_size(egui::pos2(rect.right() - 13.0, rect.center().y), egui::vec2(20.0, 20.0));
                            let xresp = ui.interact(xr, ui.scope_id().with(("preset-x", &p.id)), egui::Sense::click());
                            crate::theme::icon("x", 11.0, if xresp.hovered() { TEXT } else { MUTED }).paint_at(ui, egui::Rect::from_center_size(xr.center(), egui::vec2(11.0, 11.0)));
                            if xresp.clicked() {
                                delete = Some(p.id.clone());
                                del_hit = true;
                            }
                        }
                        widgets::context_menu(&r, |ui| {
                            widgets::menu_head(ui, &p.name);
                            if widgets::Item::new("Apply").icon("check").enabled(enabled).show(ui) {
                                apply = Some(p.clone());
                            }
                            if widgets::Item::new("New preset from this photo…").icon("plus").enabled(enabled).show(ui) {
                                new = true;
                            }
                            if own {
                                widgets::menu_sep(ui);
                                if widgets::Item::new("Delete preset").icon("trash").danger().show(ui) {
                                    delete = Some(p.id.clone());
                                }
                            }
                        });
                        let r = r.on_hover_text(copy::describe(&p.groups));
                        if r.hovered() && enabled {
                            hovered = Some(p.clone());
                        }
                        if r.clicked() && enabled && !del_hit {
                            apply = Some(p.clone());
                        }
                    }
                }
            });
        });
        if new {
            self.new_preset();
        }
        let hid = hovered.as_ref().map(|p| p.id.clone());
        if hid != self.cp.hover_id {
            self.cp.hover_id = hid;
            self.cp.hover = hovered.map(|p| p.part);
            self.dirty = true;
        }
        if let Some(p) = apply {
            self.apply_preset(&p);
        }
        if let Some(id) = delete {
            let list = self.cp.presets();
            list.retain(|p| p.id != id);
            copy::save_presets(list);
        }
    }

    /// The preset under the pointer leaves with the pointer (the section may not be drawn).
    pub(super) fn presets_closed(&mut self) {
        if self.cp.hover_id.take().is_some() {
            self.cp.hover = None;
            self.dirty = true;
        }
    }
}

#[cfg(test)]
impl Develop {
    /// Shots: opens the Presets section, picks every photo and copies with the dialog's groups.
    pub(crate) fn test_copy(&mut self, step: u32) {
        match step {
            0 => {
                self.open_copy();
            }
            _ => {
                self.pick_all();
                self.paste();
            }
        }
    }
}
