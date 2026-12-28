//! Right-click on the photo or a filmstrip photo, as in Lightroom (3.x
//! develop.jsx photoMenu). What needs the app (stars, Culling, the panel) is
//! done after the menu, in `menu_done`.

use super::copy;
use super::*;
use crate::widgets::{menu_head, menu_sep, menu_style, Item};

pub(super) enum MenuAct {
    Rate(i32),
    Crop,
    Cull,
}

/// A submenu (3.x items: [...]), its label lined up with the items' text.
fn sub(ui: &mut Ui, label: &str, enabled: bool, add: impl FnOnce(&mut Ui)) {
    if !enabled {
        Item::new(label).enabled(false).show(ui);
        return;
    }
    ui.menu_button(format!("      {label}"), |ui| {
        menu_style(ui);
        ui.set_min_width(196.0);
        ui.set_max_width(236.0);
        add(ui)
    });
}

impl Develop {
    /// `on_stage`: the view's items too (before / after, clipping, crop, overlay, zoom).
    pub(super) fn photo_menu(&mut self, ui: &mut Ui, keys: &[String], on_stage: bool) {
        let Some(p) = self.list.get(self.cur).cloned() else { return };
        // As wide as its longest item (3.x .cm), not the whole screen.
        ui.set_max_width(236.0);
        let many = {
            let n = self.targets().len();
            if n > 1 { n } else { 0 }
        };
        let ready = self.open.as_ref().is_some_and(|o| o.problem.is_none() && o.id == p.id);
        let label = match p.copy {
            Some(n) => format!("{} · Copy {n}", p.name),
            None => p.name.clone(),
        };
        menu_head(ui, &if many > 0 { format!("{many} photos selected") } else { label });
        let cur = if many > 0 { -1 } else { p.rating.unwrap_or(0) };
        sub(ui, "Set rating", true, |ui| {
            for r in 0..=5 {
                let l = if r == 0 { "No stars".to_string() } else { "★".repeat(r) };
                let key = keys.get(if r == 0 { 5 } else { r - 1 }).cloned().unwrap_or_default();
                if Item::new(&l).hint(&key).checked(cur == r as i32).show(ui) {
                    self.menu_act = Some(MenuAct::Rate(r as i32));
                }
            }
        });
        sub(ui, "Develop settings", true, |ui| {
            if Item::new("Copy settings…").hint("Ctrl+C").enabled(ready).show(ui) {
                self.open_copy();
            }
            let l = if many > 0 { format!("Paste settings to {many} photos") } else { "Paste settings".into() };
            if Item::new(&l).hint("Ctrl+V").enabled(self.cp.clip.is_some()).show(ui) {
                self.paste();
            }
            menu_sep(ui);
            let auto = ready && !self.rt.on;
            if Item::new("Auto tone").enabled(auto).show(ui) {
                self.auto(super::engine::Auto::Tone);
            }
            if Item::new("Auto white balance").enabled(auto).show(ui) {
                self.auto(super::engine::Auto::Wb);
            }
            menu_sep(ui);
            if Item::new("Reset all settings").enabled(ready).show(ui) {
                self.reset_all();
            }
        });
        let l = if many > 0 { format!("Apply preset to {many} photos") } else { "Apply preset".into() };
        sub(ui, &l, ready, |ui| {
            let mine = self.cp.presets().clone();
            let mut chosen = None;
            for (head, list) in [("Yours", mine), ("Flightroom", copy::built_in()), ("Glow", copy::glow_built_in())] {
                if list.is_empty() {
                    continue;
                }
                menu_head(ui, head);
                for x in list {
                    if Item::new(&x.name).show(ui) {
                        chosen = Some(x);
                    }
                }
            }
            if let Some(x) = chosen {
                self.apply_preset(&x);
            }
        });
        if Item::new("New preset from this photo…").enabled(ready).show(ui) {
            self.new_preset();
        }
        menu_sep(ui);
        if on_stage && !self.rt.on {
            if Item::new("Before / after").hint("\\").checked(self.before).enabled(ready).show(ui) {
                self.before = !self.before;
                self.dirty = true;
            }
            if Item::new("Show clipping").hint("J").checked(self.clip).show(ui) {
                self.clip = !self.clip;
                self.dirty = true;
            }
            if Item::new("Crop and straighten").hint("R").checked(self.crop_mode).enabled(ready).show(ui) {
                self.menu_act = Some(MenuAct::Crop);
            }
            sub(ui, "Mask overlay", true, |ui| {
                if Item::new("Show mask on photo").hint("O").checked(self.mk.overlay).show(ui) {
                    self.mk.overlay = !self.mk.overlay;
                    self.dirty = true;
                }
                if Item::new("Outlines and pins").hint("H").checked(self.mk.pins).show(ui) {
                    self.mk.pins = !self.mk.pins;
                }
                sub(ui, "Overlay style", true, |ui| {
                    for (i, l) in super::masking::OVERLAY_STYLES.iter().enumerate() {
                        if Item::new(l).checked(self.mk.ov_style == i).show(ui) {
                            self.mk.ov_style = i;
                            self.dirty = true;
                        }
                    }
                });
            });
            let zk = keys.get(6).cloned().unwrap_or_default();
            if Item::new("Zoom in / fit").hint(&zk).show(ui) {
                if !self.crop_mode {
                    self.zoom = if self.zoom.is_some() { None } else { Some((0.5, 0.5)) };
                    self.zk = 1.0;
                }
            }
            menu_sep(ui);
        }
        let (l, icon) = if self.rt.on { ("Back to Develop", "develop") } else { ("Edit in Retouch", "layers") };
        if Item::new(l).icon(icon).hint("Ctrl+E").enabled(ready).show(ui) {
            self.rt.on = !self.rt.on;
            if self.rt.on {
                self.mk.sel = None;
            }
        }
        if Item::new("Show in Culling").icon("photo").hint("G").show(ui) {
            self.menu_act = Some(MenuAct::Cull);
        }
        let l = if many > 0 { format!("Export {many} photos…") } else { "Export…".into() };
        if Item::new(&l).icon("export").hint("Ctrl+Shift+E").enabled(ready).show(ui) {
            self.open_export();
        }
        if many == 0 {
            menu_sep(ui);
            let file = p.raw.clone().or(p.jpeg.clone()).unwrap_or_else(|| library::photo_file(&p.id).to_string());
            if Item::new(crate::native::SHOW_IN).icon("folder").show(ui) {
                crate::cull::reveal(&file);
            }
            if Item::new("Copy file path").icon("copy").show(ui) {
                ui.ctx().copy_text(file);
            }
        }
    }

    /// What the menu left for the app to do.
    pub(super) fn menu_done(&mut self, sh: &mut Shared) {
        match self.menu_act.take() {
            Some(MenuAct::Rate(n)) => {
                let ids: Vec<usize> = self.targets();
                for i in ids {
                    if let Some(p) = self.list.get_mut(i) {
                        p.rating = Some(n);
                        let p = p.clone();
                        sh.rate(p, n);
                    }
                }
                sh.say(if n > 0 { format!("{} saved", "★".repeat(n as usize)) } else { "Stars cleared".into() });
            }
            Some(MenuAct::Crop) => self.toggle_crop(sh),
            Some(MenuAct::Cull) => self.to_cull(sh),
            None => {}
        }
    }
}
