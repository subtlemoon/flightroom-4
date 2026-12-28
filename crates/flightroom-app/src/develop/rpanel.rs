//! Develop's right panel as 3.x lays it out (develop.jsx Panel): the histogram,
//! the camera and shot, the Vectorscope, stars / copy / paste / Reset all, AI
//! grade, then the sections with their groups.

use super::panels::{self, Section, SECTIONS};
use super::*;
use egui::{Align, Layout, Rect, UiBuilder};

/// Lightroom's histogram colours (3.x HIST_FILLS): red, then blue, then green on top.
const HIST_FILLS: [(usize, [u8; 3]); 3] = [(0, [236, 40, 40]), (2, [10, 100, 225]), (1, [46, 172, 74])];
const HIST_GREY: egui::Color32 = egui::Color32::from_rgb(194, 194, 194);
const MIXER_MODES: [(&str, &str); 5] = [("color", "Color"), ("hue", "Hue"), ("sat", "Saturation"), ("lum", "Luminance"), ("all", "All")];

/// .dev-line.dev-wb: a 12 px muted label, the control at the right.
pub(super) fn dev_line<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 28.0), Sense::hover());
    ui.painter().text(egui::pos2(rect.left(), rect.center().y - 1.0), Align2::LEFT_CENTER, label, FontId::proportional(12.0), MUTED);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(egui::pos2(rect.left() + 60.0, rect.top()), egui::pos2(rect.right(), rect.bottom() - 2.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 4.0;
    add(&mut child)
}

/// The panels' 26 px dropdown (.dev-wb .dd).
pub(super) fn dd(salt: &str, text: impl Into<egui::WidgetText>) -> crate::widgets::Dd {
    crate::widgets::Dd::from_id_salt(salt.to_string()).width(150.0).size(26.0, 12.0).selected_text(text)
}

/// A group's title (.dev-group-title): 12 px semibold, bright.
pub(super) fn group_title(ui: &mut Ui, title: &str) -> Rect {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), Sense::hover());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, title, theme::semibold(12.0), TEXT);
    r
}

impl Develop {
    pub(super) fn panel(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let Some(o) = self.open.as_ref() else {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                if self.loading.is_some() {
                    ui.label(widgets::faint("Reading RAW data…"));
                }
            });
            return;
        };
        let enabled = o.problem.is_none();
        let as_shot = o.as_shot;
        let mut open = sh.cfg.dev_open.clone();
        let mut solo = sh.cfg.dev_solo;
        let mut reset_all = false;
        egui::ScrollArea::vertical().id_salt("dev-panel-scroll").auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 14, top: 12, bottom: 20 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                self.histogram_ui(ui);
                self.shot_line(ui);
                if self.curve_mode.is_empty() {
                    self.curve_mode = if sh.cfg.curve_mode.is_empty() { "parametric".into() } else { sh.cfg.curve_mode.clone() };
                }
                if std::mem::take(&mut self.curve_mode_changed) {
                    sh.cfg.curve_mode = self.curve_mode.clone();
                    sh.cfg.save();
                }
                let c = &mut sh.cfg;
                if self.scope.ui(ui, scope::Cfg { open: &mut c.scope_open, space: &mut c.scope_space, zoom: &mut c.scope_zoom }) {
                    c.save();
                }
                reset_all |= self.panel_row(ui, sh);
                if self.crop_mode && !self.rt.on {
                    self.crop_panel(ui, sh);
                }
                if let Some(p) = &self.open.as_ref().and_then(|o| o.problem.clone()) {
                    ui.label(egui::RichText::new(p).size(12.0).color(theme::WARN));
                }

                // A mask selected: its settings in place of the sections (3.x Panel `override`).
                if self.mk.on {
                    ui.add_enabled_ui(enabled, |ui| self.mask_adjust(ui));
                    return;
                }
                // AI grade (open unless closed).
                let mood = !open.iter().any(|s| s == "-mood");
                let (toggle, _, _) = panels::header(ui, "AI grade", mood, false);
                if toggle {
                    if mood {
                        open.push("-mood".into());
                    } else {
                        open.retain(|s| s != "-mood");
                    }
                }
                if mood {
                    ui.add_enabled_ui(enabled, |ui| self.grade_ui(ui));
                    ui.add_space(6.0);
                }

                for sec in SECTIONS {
                    let edited = self.open.as_ref().is_some_and(|o| section_edited(&o.s, sec.id, o.as_shot));
                    let is_open = open.iter().any(|s| s == sec.id);
                    let (toggle, reset, resp) = panels::header(ui, sec.title, is_open, edited && enabled);
                    let mut menu_reset = false;
                    let mut all: Option<bool> = None;
                    crate::widgets::context_menu(&resp, |ui| {
                        crate::widgets::menu_head(ui, sec.title);
                        if crate::widgets::Item::new(&format!("Reset {}", sec.title)).icon("reset").enabled(edited && enabled).show(ui) {
                            menu_reset = true;
                        }
                        crate::widgets::menu_sep(ui);
                        if crate::widgets::Item::new("Solo mode").checked(solo).show(ui) {
                            solo = !solo;
                        }
                        if crate::widgets::Item::new("Expand all panels").show(ui) {
                            all = Some(true);
                        }
                        if crate::widgets::Item::new("Collapse all panels").show(ui) {
                            all = Some(false);
                        }
                        crate::widgets::menu_sep(ui);
                        if crate::widgets::Item::new("Reset all settings").icon("reset").enabled(enabled).show(ui) {
                            reset_all = true;
                        }
                    });
                    match all {
                        Some(true) => {
                            open.retain(|s| s.starts_with('-'));
                            open.extend(SECTIONS.iter().map(|s| s.id.to_string()));
                        }
                        Some(false) => open.retain(|s| s.starts_with('-')),
                        None => {}
                    }
                    if toggle {
                        if is_open {
                            open.retain(|s| s != sec.id);
                        } else {
                            if solo {
                                open.retain(|s| s.starts_with('-'));
                            }
                            open.push(sec.id.into());
                        }
                    }
                    if reset || menu_reset {
                        self.change(|s| reset_section(s, sec.id, as_shot), true);
                    }
                    if !is_open {
                        continue;
                    }
                    ui.scope(|ui| {
                        ui.add_enabled_ui(enabled, |ui| self.section_body(ui, sec));
                    });
                    ui.add_space(6.0);
                }
                if !self.graphics.is_empty() {
                    ui.add_space(10.0);
                    ui.label(widgets::faint(format!("Drawn on {}", self.graphics)));
                }
            });
        });
        if reset_all {
            self.reset_all();
        }
        let sp = Settings::start_profile();
        if sp != sh.cfg.start_profile_dev {
            sh.cfg.start_profile_dev = sp;
            sh.cfg.save();
        }
        if open != sh.cfg.dev_open || solo != sh.cfg.dev_solo {
            sh.cfg.dev_open = open;
            sh.cfg.dev_solo = solo;
            sh.cfg.save();
        }
    }

    /// Back to how the camera shot it (3.x reset: masks and layers stay).
    pub(super) fn reset_all(&mut self) {
        let Some(o) = &self.open else { return };
        let as_shot = o.as_shot;
        self.change(
            |s| {
                let mut d = Settings::defaults(as_shot, &Settings::start_profile());
                d.masks = std::mem::take(&mut s.masks);
                d.layers = std::mem::take(&mut s.layers);
                *s = d;
            },
            true,
        );
    }

    /// The camera, and the shot at the right (.dev-shot).
    fn shot_line(&self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let model = Some(o.camera.trim().to_string()).filter(|m| !m.is_empty()).or_else(|| o.model.clone()).unwrap_or_default();
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 16.0), Sense::hover());
        let p = ui.painter();
        let shot = p.layout_no_wrap(o.shot.clone(), FontId::proportional(12.0), MUTED);
        let sw = shot.size().x;
        p.galley(egui::pos2(r.right() - sw, r.center().y - shot.size().y / 2.0), shot, MUTED);
        let m = p.layout(model, FontId::proportional(12.0), TEXT2, (r.width() - sw - 8.0).max(20.0));
        p.galley(egui::pos2(r.left(), r.center().y - m.size().y / 2.0), m, TEXT2);
    }

    /// Stars, copy, paste and Reset all (.dev-row). True: reset everything.
    fn panel_row(&mut self, ui: &mut Ui, sh: &mut Shared) -> bool {
        let mut reset = false;
        let rating = self.list.get(self.cur).and_then(|p| p.rating).unwrap_or(0);
        let edited = self.open.as_ref().is_some_and(|o| SECTIONS.iter().any(|s| section_edited(&o.s, s.id, o.as_shot)));
        let can_paste = self.cp.clip.is_some();
        let mut rate = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.set_height(30.0);
            ui.add_space(6.0);
            for n in 1..=5 {
                let (r, resp) = ui.allocate_exact_size(egui::vec2(20.0, 24.0), Sense::click());
                let on = n <= rating;
                let c = if on { STAR } else if resp.hovered() { TEXT2 } else { FAINT };
                ui.painter().text(r.center(), Align2::CENTER_CENTER, "★", FontId::proportional(17.0), c);
                let key = sh.cfg.keys.get(n as usize - 1).cloned().unwrap_or_else(|| n.to_string());
                if resp.on_hover_text(format!("{n} star{} (key {key})", if n > 1 { "s" } else { "" })).clicked() {
                    rate = Some(if n == rating { 0 } else { n });
                }
                ui.add_space(-4.0);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ui
                    .add_enabled_ui(edited, |ui| widgets::btn(ui, None, "Reset all", widgets::Kind::Normal, true))
                    .inner
                    .on_hover_text("Back to how the camera shot it. Edits are saved next to each photo (.xmp), where Lightroom reads them; your RAW files are never changed.")
                    .clicked()
                {
                    reset = true;
                }
                if ui.add_enabled_ui(can_paste, |ui| widgets::icon_btn(ui, "paste", "Paste settings (Ctrl+V)", false, 32.0, 15.0)).inner.clicked() {
                    self.paste();
                }
                if widgets::icon_btn(ui, "copy", "Copy settings (Ctrl+C)", false, 32.0, 15.0).clicked() {
                    self.open_copy();
                }
            });
        });
        if let Some(n) = rate {
            if let Some(p) = self.list.get_mut(self.cur) {
                p.rating = Some(n);
                let p = p.clone();
                sh.rate(p, n);
            }
        }
        reset
    }

    fn section_body(&mut self, ui: &mut Ui, sec: &Section) {
        match sec.id {
            "basic" => self.basic_body(ui),
            "curve" => self.tone_curve(ui),
            "grading" => self.color_grading(ui),
            "color" => self.mixer(ui),
            "detail" => {
                self.denoise_ui(ui);
                self.groups(ui, sec, &[]);
            }
            "lens" => {
                self.lens_top(ui);
                self.groups(ui, sec, &[]);
            }
            "transform" => {
                self.groups(ui, sec, &[]);
                let on = self.open.as_ref().is_some_and(|o| o.s.constrain_crop);
                let mut v = on;
                widgets::check(ui, &mut v, "Constrain crop");
                if v != on {
                    self.set_constrain(v);
                }
            }
            "effects" => self.effects_body(ui, sec),
            _ => self.groups(ui, sec, &[]),
        }
    }

    /// A section's plain sliders in their groups (3.x Groups): titled unless the
    /// section has one group named as itself; a tone mapper's group only with that mapper.
    pub(super) fn groups(&mut self, ui: &mut Ui, sec: &Section, only: &[&str]) {
        let tm = self.open.as_ref().map(|o| o.s.tone_map.clone()).unwrap_or_default();
        let mut first = true;
        for g in sec.groups {
            if g.tm.is_some_and(|t| t != tm) || (!only.is_empty() && !only.contains(&g.title)) {
                continue;
            }
            if !first {
                ui.add_space(8.0);
            }
            first = false;
            if sec.groups.len() > 1 || g.title != sec.title {
                group_title(ui, g.title);
            }
            self.sliders(ui, g.sliders);
        }
    }

    fn sliders(&mut self, ui: &mut Ui, list: &[panels::Sl]) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for sl in list {
                self.slider_row(ui, sl.key, sl.label, sl.step, sl.decimals, true);
            }
        });
    }

    /// Basic: Treatment, Profile, Look, WB, then White balance (untitled), Tone, Tone mapping, Presence.
    fn basic_body(&mut self, ui: &mut Ui) {
        let Some(o) = &self.open else { return };
        let (mut profile, mut bw, mut wb, mut tm) = (o.s.profile.clone(), o.s.bw, o.s.wb.clone(), o.s.tone_map.clone());
        let as_shot = o.as_shot;
        let look = o.s.look.clone();
        dev_line(ui, "Treatment", |ui| {
            widgets::seg_small(ui, &mut bw, &[(false, "Color"), (true, "B&W")]);
        });
        dev_line(ui, "Profile", |ui| {
            dd("dev-profile", PROFILES.iter().find(|(k, _)| *k == profile).map_or("Adobe Color", |p| p.1)).show_ui(ui, |ui| {
                for (k, l) in PROFILES {
                    if crate::widgets::Item::new(l).checked(profile == k).show(ui) {
                        profile = k.to_string();
                        Settings::set_start_profile(k);
                    }
                }
            });
        });
        let look_pick = dev_line(ui, "Look", |ui| look_picker(ui, &look));
        let has_look = !look.is_empty();
        if has_look {
            self.slider_row(ui, "lookAmount", "Amount", 1.0, 0, true);
        }
        let mut auto_wb = false;
        let mut pick = false;
        let picking = self.picking;
        dev_line(ui, "WB", |ui| {
            dd("dev-wb", wb.clone()).show_ui(ui, |ui| {
                for (k, _, _) in WB_PRESETS.iter() {
                    if crate::widgets::Item::new(k).checked(wb == *k).show(ui) {
                        if *k == "Auto" {
                            auto_wb = true;
                        } else {
                            wb = k.to_string();
                        }
                    }
                }
            });
            pick = widgets::icon_btn(ui, "picker", "White balance selector (W): click something white or grey", picking, 26.0, 15.0).clicked();
        });
        if pick {
            self.picking = !self.picking;
        }
        if auto_wb {
            self.auto(super::engine::Auto::Wb);
        }
        self.sliders(ui, &[panels::Sl { key: "temp", label: "Temp", step: 50.0, decimals: 0 }, panels::Sl { key: "tint", label: "Tint", step: 1.0, decimals: 0 }]);
        let sec = &SECTIONS[0];
        ui.add_space(8.0);
        // The Tone title with 3.x's Auto beside it.
        {
            ui.add_space(4.0);
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::hover());
            ui.painter().text(r.left_center(), Align2::LEFT_CENTER, "Tone", theme::semibold(12.0), TEXT);
            // .btn.btn-sm.btn-ghost in a group title: muted, lit on hover.
            let g = ui.painter().layout_no_wrap("Auto".into(), FontId::proportional(13.0), MUTED);
            let br = Rect::from_min_max(egui::pos2(r.right() - g.size().x - 20.0, r.top()), r.right_bottom());
            let resp = ui.interact(br, ui.id().with("tone-auto"), Sense::click()).on_hover_text("Set the tone sliders for this photo");
            if resp.hovered() {
                ui.painter().rect_filled(br, CornerRadius::same(R), crate::widgets::PANEL2);
            }
            ui.painter().text(br.center(), Align2::CENTER_CENTER, "Auto", FontId::proportional(13.0), if resp.hovered() { TEXT } else { MUTED });
            if resp.clicked() {
                self.auto(super::engine::Auto::Tone);
            }
        }
        if let Some(g) = sec.groups.iter().find(|g| g.title == "Tone") {
            self.sliders(ui, g.sliders);
        }
        ui.add_space(8.0);
        group_title(ui, "Tone mapping");
        dev_line(ui, "Mapper", |ui| {
            dd("dev-tm", TONE_MAPPERS.iter().find(|(k, _)| *k == tm).map_or("Standard", |p| p.1))
                .tip("Scene-referred tone mapping (darktable style)")
                .show_ui(ui, |ui| {
                    for (k, l) in TONE_MAPPERS {
                        if crate::widgets::Item::new(l).checked(tm == k).show(ui) {
                            tm = k.to_string();
                        }
                    }
                });
        });
        let cur_tm = self.open.as_ref().map(|o| o.s.tone_map.clone()).unwrap_or_default();
        if let Some(g) = sec.groups.iter().find(|g| g.tm == Some(cur_tm.as_str())) {
            self.sliders(ui, g.sliders);
        }
        ui.add_space(8.0);
        group_title(ui, "Presence");
        if let Some(g) = sec.groups.iter().find(|g| g.title == "Presence") {
            self.sliders(ui, g.sliders);
        }

        let o = self.open.as_ref().unwrap();
        if profile != o.s.profile || bw != o.s.bw || tm != o.s.tone_map {
            self.change(
                |s| {
                    if s.profile != profile && profile == "agx" && s.tone_map == "none" {
                        s.tone_map = "agx".into();
                    } else {
                        if tm == "none" && s.tone_map != "none" && s.profile == "agx" {
                            profile = "adobe".into();
                        }
                        s.tone_map = tm;
                    }
                    s.profile = profile;
                    s.bw = bw;
                },
                true,
            );
        }
        self.look_picked(look_pick);
        if wb != self.open.as_ref().unwrap().s.wb {
            self.change(
                |s| {
                    match WB_PRESETS.iter().find(|(k, _, _)| *k == wb) {
                        Some(("As Shot", _, _)) => {
                            s.set("temp", as_shot.temp);
                            s.set("tint", as_shot.tint);
                        }
                        Some((_, t, n)) if *t > 0.0 => {
                            s.set("temp", *t);
                            s.set("tint", *n);
                        }
                        _ => {}
                    }
                    s.wb = wb;
                },
                true,
            );
        }
    }

    fn look_picked(&mut self, look_pick: Option<LookPick>) {
        match look_pick {
            Some(LookPick::Set(id)) => {
                let fresh = self.open.as_ref().is_some_and(|o| o.s.look != id);
                self.change(
                    |s| {
                        s.look = id;
                        if fresh {
                            s.set("lookAmount", 100.0);
                        }
                    },
                    true,
                )
            }
            Some(LookPick::Add) => {
                #[cfg(any(windows, target_os = "macos"))]
                let picked = rfd::FileDialog::new().set_title("Add a look (.cube file)").add_filter("Look (.cube)", &["cube", "CUBE"]).pick_file();
                #[cfg(not(any(windows, target_os = "macos")))]
                let picked = std::env::var_os("FR4_PICK_FILE").map(std::path::PathBuf::from);
                if let Some(p) = picked {
                    match flightroom_engine::looks::import(&p) {
                        Ok(id) => self.change(|s| s.look = id, true),
                        Err(e) => self.error = Some(format!("Couldn't add that look: {e}")),
                    }
                }
            }
            Some(LookPick::Folder) => {
                if let Some(d) = flightroom_engine::looks::dir() {
                    let opener = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
                    let _ = std::process::Command::new(opener).arg(d).spawn();
                }
            }
            None => {}
        }
    }

    /// Effects: Style (the vignette's), its sliders and Grain, then Glow with its own Style.
    fn effects_body(&mut self, ui: &mut Ui, sec: &Section) {
        let Some(o) = &self.open else { return };
        let (mut vs, mut gs) = (o.s.or("vignetteStyle", 1.0), o.s.or("glowStyle", 2.0));
        dev_line(ui, "Style", |ui| {
            dd("dev-vs", VIGNETTE_STYLES.iter().find(|(k, _)| *k == vs).map_or("", |p| p.1)).show_ui(ui, |ui| {
                for (k, l) in VIGNETTE_STYLES {
                    if crate::widgets::Item::new(l).checked(vs == k).show(ui) {
                        vs = k;
                    }
                }
            });
        });
        let others: Vec<&str> = sec.groups.iter().map(|g| g.title).filter(|t| *t != "Glow").collect();
        for g in sec.groups.iter().filter(|g| others.contains(&g.title)) {
            ui.add_space(8.0);
            group_title(ui, g.title);
            let list: Vec<&panels::Sl> = g.sliders.iter().filter(|s| !(vs == 3.0 && s.key == "vignetteHighlights")).collect();
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for sl in list {
                    self.slider_row(ui, sl.key, sl.label, sl.step, sl.decimals, true);
                }
            });
        }
        if let Some(g) = sec.groups.iter().find(|g| g.title == "Glow") {
            ui.add_space(8.0);
            group_title(ui, "Glow");
            if let Some((first, rest)) = g.sliders.split_first() {
                self.slider_row(ui, first.key, first.label, first.step, first.decimals, true);
                dev_line(ui, "Style", |ui| {
                    dd("dev-gs", GLOW_STYLES.iter().find(|(k, _)| *k == gs).map_or("", |p| p.1)).show_ui(ui, |ui| {
                        for (k, l) in GLOW_STYLES {
                            if crate::widgets::Item::new(l).checked(gs == k).show(ui) {
                                gs = k;
                            }
                        }
                    });
                });
                self.sliders(ui, rest);
            }
        }
        let o = self.open.as_ref().unwrap();
        if vs != o.s.or("vignetteStyle", 1.0) || gs != o.s.or("glowStyle", 2.0) {
            self.change(
                |s| {
                    s.set("vignetteStyle", vs);
                    s.set("glowStyle", gs);
                },
                true,
            );
        }
    }

    /// The Color Mixer (3.x ColorMixer): Adjust (Color / Hue / Saturation / Luminance / All).
    fn mixer(&mut self, ui: &mut Ui) {
        let bw = self.open.as_ref().is_some_and(|o| o.s.bw);
        let row = |me: &mut Develop, ui: &mut Ui, kind: &str, i: usize, label: &str| {
            me.slider_row_c(ui, &format!("{kind}{i}"), label, Some(MIX_COLORS[i]));
        };
        if bw {
            group_title(ui, "Black & white mix");
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for (i, c) in COLORS.iter().enumerate() {
                    row(self, ui, "gray", i, c);
                }
            });
            return;
        }
        let id = ui.make_persistent_id("dev-mixer-mode");
        let mut mode: String = ui.data_mut(|d| d.get_persisted::<String>(id)).unwrap_or_else(|| "color".into());
        let color_id = ui.make_persistent_id("dev-mixer-color");
        let mut color: usize = ui.data(|d| d.get_temp(color_id)).unwrap_or(0);
        dev_line(ui, "Adjust", |ui| {
            dd("dev-mixer", MIXER_MODES.iter().find(|m| m.0 == mode).map_or("Color", |m| m.1)).show_ui(ui, |ui| {
                for (k, l) in MIXER_MODES {
                    if crate::widgets::Item::new(l).checked(mode == k).show(ui) {
                        mode = k.into();
                    }
                }
            });
        });
        ui.data_mut(|d| d.insert_persisted(id, mode.clone()));
        let kinds = [("hue", "Hue"), ("sat", "Saturation"), ("lum", "Luminance")];
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            match mode.as_str() {
                "color" => {
                    // .dev-dots: one per colour; white ring on the one shown, a dot under edited ones.
                    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::hover());
                    let n = COLORS.len();
                    let gap = (r.width() - 4.0 - 20.0) / (n - 1) as f32;
                    for i in 0..n {
                        let c = egui::pos2(r.left() + 12.0 + gap * i as f32, r.top() + 14.0);
                        let cr = Rect::from_center_size(c, egui::vec2(20.0, 20.0));
                        let resp = ui.interact(cr, id.with(("dot", i)), Sense::click()).on_hover_text(COLORS[i]);
                        ui.painter().circle_filled(c, 10.0, MIX_COLORS[i]);
                        if color == i {
                            ui.painter().circle_stroke(c, 9.0, Stroke::new(2.0, egui::Color32::WHITE));
                        }
                        let edited = self.open.as_ref().is_some_and(|o| kinds.iter().any(|(k, _)| o.s.g(&format!("{k}{i}")) != 0.0));
                        if edited {
                            ui.painter().circle_filled(egui::pos2(c.x, c.y + 15.0), 2.0, MUTED);
                        }
                        if resp.clicked() {
                            color = i;
                        }
                    }
                    ui.data_mut(|d| d.insert_temp(color_id, color));
                    for (k, l) in kinds {
                        row(self, ui, k, color, l);
                    }
                }
                "all" => {
                    for (k, l) in kinds {
                        group_title(ui, l);
                        for (i, c) in COLORS.iter().enumerate() {
                            row(self, ui, k, i, c);
                        }
                        ui.add_space(6.0);
                    }
                }
                k => {
                    for (i, c) in COLORS.iter().enumerate() {
                        row(self, ui, k, i, c);
                    }
                }
            }
        });
    }

    pub(super) fn slider_row_c(&mut self, ui: &mut Ui, key: &str, label: &str, color: Option<egui::Color32>) {
        let Some(def) = panels::slider_def(key) else { return };
        let Some(o) = &self.open else { return };
        let v = o.s.g(key);
        if let Some(Change { value, done }) = panels::slider_ex(ui, key, label, v, def.min, def.max, def.def.unwrap_or(0.0), 1.0, 0, false, true, color) {
            let k = key.to_string();
            self.change(move |s| s.set(&k, value), done);
        }
    }

    /// The histogram as Lightroom draws it (3.x Histogram): 96 px, counts lightly
    /// smoothed, see-through red, blue, green, grey where all three overlap, and
    /// the clipping boxes in the corners.
    pub(super) fn histogram_ui(&self, ui: &mut Ui) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 96.0), Sense::hover());
        resp.on_hover_text("Histogram. Corner boxes light up when shadows (left) or highlights (right) clip.");
        let p = ui.painter_at(rect);
        p.rect(rect, CornerRadius::same(R2), WELL, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
        let total: u64 = self.hist[0].iter().map(|&v| v as u64).sum();
        if total == 0 {
            return;
        }
        let r = rect.shrink(1.0);
        let smooth: Vec<[f32; 256]> = self
            .hist
            .iter()
            .map(|b| {
                let mut out = [0f32; 256];
                for (i, o) in out.iter_mut().enumerate() {
                    let (mut t, mut n) = (0.0, 0.0);
                    for (j, k) in [1.0, 4.0, 6.0, 4.0, 1.0].iter().enumerate() {
                        let x = i as isize + j as isize - 2;
                        if (0..256).contains(&x) {
                            t += k * b[x as usize] as f32;
                            n += k;
                        }
                    }
                    *o = t / n / total as f32;
                }
                out
            })
            .collect();
        let max = smooth.iter().flat_map(|b| b[2..254].iter()).cloned().fold(1e-9, f32::max);
        let y_at = |ch: usize, i: usize| r.bottom() - (smooth[ch][i] / max).min(1.0) * r.height() * 0.95;
        let fill = |col: egui::Color32, y: &dyn Fn(usize) -> f32| {
            let mut mesh = egui::Mesh::default();
            for i in 0..256 {
                let x = r.left() + i as f32 / 255.0 * r.width();
                mesh.colored_vertex(egui::pos2(x, r.bottom()), col);
                mesh.colored_vertex(egui::pos2(x, y(i)), col);
                if i > 0 {
                    let k = (i as u32) * 2;
                    mesh.add_triangle(k - 2, k - 1, k);
                    mesh.add_triangle(k - 1, k + 1, k);
                }
            }
            p.add(mesh);
        };
        for (ch, c) in HIST_FILLS {
            fill(egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], 209), &|i| y_at(ch, i));
        }
        fill(HIST_GREY, &|i| y_at(0, i).max(y_at(1, i)).max(y_at(2, i)));
        let t = total as f32 * 3.0;
        let lo = (self.hist[0][0] + self.hist[1][0] + self.hist[2][0]) as f32 / t;
        let hi = (self.hist[0][255] + self.hist[1][255] + self.hist[2][255]) as f32 / t;
        let dim = egui::Color32::from_white_alpha(38);
        p.rect_filled(Rect::from_min_size(rect.min + egui::vec2(3.0, 3.0), egui::vec2(7.0, 7.0)), CornerRadius::ZERO, if lo > 0.002 { egui::Color32::from_rgb(0x5a, 0xa0, 0xff) } else { dim });
        p.rect_filled(Rect::from_min_size(egui::pos2(rect.right() - 10.0, rect.top() + 3.0), egui::vec2(7.0, 7.0)), CornerRadius::ZERO, if hi > 0.002 { egui::Color32::from_rgb(0xff, 0x5c, 0x6c) } else { dim });
    }
}
