//! The gear pages (3.x gear.jsx, groups.jsx, news.jsx, library.jsx My Gear and
//! Catalog): your gear, the catalog, monthly news, and groups of kits with
//! their compatibility report.

use crate::theme::*;
use crate::widgets;
use egui::{Color32, RichText, Sense, Stroke, Ui};
use flightroom_core::compat::{self, Level, Report};
use flightroom_core::gear::{self, Gear};
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

#[derive(Clone, PartialEq)]
pub enum Page {
    Mine,
    Catalog,
    News,
    Group(String),
    Kit(String, String),
}

struct Filter {
    q: String,
    typ: &'static str,
    brand: String,
}

impl Filter {
    fn new(typ: &'static str) -> Self {
        Filter { q: String::new(), typ, brand: String::new() }
    }

    fn keep(&self, g: &Value) -> bool {
        let needle = self.q.trim().to_lowercase();
        (self.typ == "all" || g["type"] == self.typ)
            && (self.brand.is_empty() || g["brand"] == self.brand.as_str())
            && (needle.is_empty() || ["brand", "model", "mount", "category", "focal"].iter().map(|k| g[k].as_str().unwrap_or("")).collect::<Vec<_>>().join(" ").to_lowercase().contains(&needle))
    }

    fn bar(&mut self, ui: &mut Ui, items: &[&Value], id: &str) {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.q).hint_text("Search gear, mounts, focal lengths…").desired_width(280.0));
            ui.add_space(8.0);
            widgets::segmented(ui, &mut self.typ, &[("all", "All"), ("body", "Bodies"), ("lens", "Lenses"), ("accessory", "Accessories")]);
            ui.add_space(8.0);
            let mut brands: Vec<&str> = items.iter().filter_map(|g| g["brand"].as_str()).collect();
            brands.sort_unstable_by_key(|b| b.to_lowercase());
            brands.dedup();
            crate::widgets::Dd::from_id_salt(("gear-brand", id))
                .width(150.0)
                .selected_text(if self.brand.is_empty() { "All brands" } else { &self.brand })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.brand, String::new(), "All brands");
                    for b in brands {
                        ui.selectable_value(&mut self.brand, b.to_string(), b);
                    }
                });
        });
    }
}

struct Picker {
    gid: String,
    kid: String,
    f: Filter,
    mine_only: bool,
}

enum Dlg {
    NewGroup(String),
    RenameGroup(String, String),
    NewKit(String, String),
    DeleteKit(String, String),
    DeleteGroup(String),
}

pub struct GearUi {
    pub g: Gear,
    pub page: Page,
    f: Filter,
    detail: Option<String>,
    fw: String,
    picker: Option<Picker>,
    /// The item being edited or added, and whether it's new.
    form: Option<(Value, bool)>,
    dlg: Option<Dlg>,
    report: &'static str,
    month: Option<String>,
    fetched: Receiver<(Option<Value>, Option<Value>)>,
    refresh: std::sync::mpsc::Sender<()>,
    status: String,
    checking: bool,
    fetched_at: Option<std::time::Instant>,
    pub toast: Option<String>,
}

fn get(url: &str) -> Result<String, String> {
    let res = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .new_agent()
        .get(&format!("{url}?t={}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())))
        .call()
        .map_err(|e| e.to_string())?;
    res.into_body().read_to_string().map_err(|e| e.to_string())
}

impl GearUi {
    pub fn new(ctx: &egui::Context) -> Self {
        let from3 = if std::env::var("FR4_HOME").is_err() && !crate::config::data_dir().join("gear.json").exists() {
            flightroom_core::webstore::flightroom3_dir().and_then(|d| flightroom_core::webstore::read(&d, |k| k.starts_with("gearcheck-")).ok())
        } else {
            None
        };
        let g = Gear::load(&crate::config::data_dir(), from3.as_ref());
        // The newest catalog and news: now, every 30 minutes, and on Refresh.
        let (tx, fetched) = channel();
        let (refresh, wake) = channel::<()>();
        let auto = std::env::var("FR4_HOME").is_err();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("gear list".into()).spawn(move || {
            let mut first = auto;
            loop {
                if !first && wake.recv_timeout(Duration::from_secs(30 * 60)).is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Disconnected) {
                    return;
                }
                first = false;
                if tx.send(gear::fetch(&get)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        GearUi {
            g,
            page: Page::Mine,
            f: Filter::new("all"),
            detail: None,
            fw: String::new(),
            picker: None,
            form: None,
            dlg: None,
            report: "problems",
            month: None,
            fetched,
            refresh,
            status: String::new(),
            checking: auto,
            fetched_at: None,
            toast: None,
        }
    }

    fn take_fetched(&mut self) {
        while let Ok((c, n)) = self.fetched.try_recv() {
            self.checking = false;
            self.fetched_at = Some(std::time::Instant::now());
            self.status = if c.is_some() { "Gear list is up to date".into() } else { "Couldn't reach GitHub; using the saved gear list".into() };
            if let Some(c) = c {
                self.g.set_catalog(c);
            }
            if let Some(n) = n {
                self.g.set_news(n);
            }
        }
    }

    pub fn go(&mut self, p: Page) {
        if self.page != p {
            self.f = Filter::new("all");
            self.detail = None;
            self.report = "problems";
        }
        self.page = p;
    }

    /// The sidebar's Gear section (3.x App.jsx): My Gear with its count, Catalog, News ("New" until read).
    pub fn nav_gear(&mut self, ui: &mut Ui, here: bool, rail: bool) -> bool {
        let mut chosen = None;
        let owned = self.g.owned().len().to_string();
        for (icon, label, p, extra) in [
            ("bag", "My Gear", Page::Mine, Some(owned.as_str())),
            ("grid", "Catalog", Page::Catalog, None),
            ("news", "News", Page::News, (self.g.news_new() && !(here && self.page == Page::News)).then_some("New")),
        ] {
            if widgets::nav_item_ex(ui, widgets::NavIcon::Icon(icon), label, here && self.page == p, true, extra, rail).clicked() {
                chosen = Some(p);
            }
        }
        if let Some(p) = chosen {
            self.go(p);
            return true;
        }
        false
    }

    /// The groups, each with its colour dot and its number of kits; right-click to open, add or delete one.
    pub fn nav_groups(&mut self, ui: &mut Ui, here: bool, rail: bool) -> bool {
        let mut chosen = None;
        let groups: Vec<(String, String, usize, Color32)> = self.g.groups().iter().map(|g| (s(g, "id").to_string(), s(g, "name").to_string(), g["presets"].as_array().map_or(0, Vec::len), hex(s(g, "color")))).collect();
        for (id, name, n, color) in groups {
            let on = here && matches!(&self.page, Page::Group(x) | Page::Kit(x, _) if *x == id);
            let count = n.to_string();
            let r = widgets::nav_item_ex(ui, widgets::NavIcon::Dot(color), &name, on, true, Some(&count), rail);
            if r.clicked() {
                chosen = Some(Page::Group(id.clone()));
            }
            widgets::context_menu(&r, |ui| {
                widgets::menu_head(ui, &name);
                if widgets::Item::new("Open").icon("grid").show(ui) {
                    chosen = Some(Page::Group(id.clone()));
                }
                if widgets::Item::new("New group…").icon("plus").show(ui) {
                    self.dlg = Some(Dlg::NewGroup(String::new()));
                }
                widgets::menu_sep(ui);
                if widgets::Item::new("Delete group…").icon("trash").danger().show(ui) {
                    self.dlg = Some(Dlg::DeleteGroup(id.clone()));
                }
            });
        }
        if let Some(p) = chosen {
            self.go(p);
            return true;
        }
        false
    }

    /// Asks for a new group's name (the sidebar's + beside Groups).
    pub fn new_group(&mut self) {
        self.dlg = Some(Dlg::NewGroup(String::new()));
    }

    /// The sidebar's "Refresh gear list" (3.x RefreshButton): how many items, and when the list was last checked.
    pub fn refresh_item(&mut self, ui: &mut Ui) {
        self.take_fetched();
        let sub = if self.checking {
            "Checking GitHub…".to_string()
        } else if self.status.starts_with("Couldn't") {
            "Offline: using saved list".to_string()
        } else {
            let ago = self.fetched_at.map_or("not checked yet".to_string(), |t| {
                let m = t.elapsed().as_secs() / 60;
                if m < 1 { "updated just now".into() } else if m < 60 { format!("updated {m} min ago") } else { format!("updated {} h ago", m / 60) }
            });
            format!("{} items · {ago}", self.g.all.len())
        };
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), if self.checking { Sense::hover() } else { Sense::click() });
        if resp.hovered() && !self.checking {
            ui.painter().rect_filled(rect, egui::CornerRadius::same(R2), widgets::PANEL2);
        }
        let c = if resp.hovered() { TEXT } else { TEXT2 };
        let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + 19.0, rect.top() + 19.0), egui::vec2(18.0, 18.0));
        if self.checking {
            let t = ui.input(|i| i.time) as f32;
            let img = crate::theme::icon("refresh", 18.0, c).rotate(t * std::f32::consts::TAU, egui::vec2(0.5, 0.5));
            img.paint_at(ui, icon_rect);
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        } else {
            crate::theme::icon("refresh", 18.0, c).paint_at(ui, icon_rect);
        }
        ui.painter().text(egui::pos2(rect.left() + 38.0, rect.top() + 17.0), egui::Align2::LEFT_CENTER, "Refresh gear list", egui::FontId::proportional(14.0), c);
        let err = self.status.starts_with("Couldn't");
        ui.painter().text(egui::pos2(rect.left() + 38.0, rect.top() + 36.0), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(12.0), if err { WARN } else { MUTED });
        if resp.clicked() {
            self.checking = true;
            let _ = self.refresh.send(());
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.take_fetched();
        let ctx = ui.ctx().clone();
        // The page, and the details of the item picked on the right (laid out by hand:
        // a panel that appears later would slide in from off-screen).
        let full = ui.available_rect_before_wrap();
        let (page, side) = if self.detail.is_some() {
            let split = full.max.x - 380.0;
            (egui::Rect::from_min_max(full.min, egui::pos2(split, full.max.y)), Some(egui::Rect::from_min_max(egui::pos2(split, full.min.y), full.max)))
        } else {
            (full, None)
        };
        ui.painter().rect_filled(page, 0.0, BG);
        ui.scope_builder(egui::UiBuilder::new().max_rect(page.shrink2(egui::vec2(32.0, 24.0))), |ui| {
            egui::ScrollArea::vertical().id_salt("gear-page").auto_shrink([false, false]).show(ui, |ui| match self.page.clone() {
                Page::Mine => self.mine(ui),
                Page::Catalog => self.catalog(ui),
                Page::News => self.news(ui),
                Page::Group(gid) => self.group(ui, &gid),
                Page::Kit(gid, kid) => self.kit(ui, &gid, &kid),
            });
        });
        if let Some(r) = side {
            ui.painter().rect_filled(r, 0.0, BG2);
            ui.painter().vline(r.min.x, r.y_range(), Stroke::new(1.0, LINE));
            ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink(20.0)), |ui| {
                egui::ScrollArea::vertical().id_salt("gear-detail").auto_shrink([false, false]).show(ui, |ui| self.detail_ui(ui));
            });
        }
        self.picker_ui(&ctx);
        self.form_ui(&ctx);
        self.dlg_ui(&ctx);
    }

    fn head(ui: &mut Ui, eyebrow: &str, title: &str, sub: &str) {
        ui.label(RichText::new(eyebrow).size(12.0).color(MUTED));
        ui.label(RichText::new(title).font(semibold(24.0)).color(TEXT));
        if !sub.is_empty() {
            ui.label(widgets::dim(sub));
        }
    }

    fn refresh_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let busy = self.checking;
            if ui.add_enabled_ui(!busy, |ui| widgets::button(ui, if busy { "Checking…" } else { "Refresh gear list" })).inner.clicked() {
                self.checking = true;
                let _ = self.refresh.send(());
            }
            if !self.status.is_empty() {
                ui.label(widgets::faint(&self.status));
            }
        });
    }

    fn mine(&mut self, ui: &mut Ui) {
        let mine: Vec<Value> = self.g.all.iter().filter(|g| self.g.is_owned(s(g, "id"))).cloned().collect();
        let c = |t: &str| mine.iter().filter(|g| g["type"] == t).count();
        let (b, l, a) = (c("body"), c("lens"), c("accessory"));
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                Self::head(ui, "Gear", "My Gear", &format!("{b} {} · {l} {} · {a} {}", pl(b, "body", "bodies"), pl(l, "lens", "lenses"), pl(a, "accessory", "accessories")));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::primary(ui, "Add from catalog").clicked() {
                    self.go(Page::Catalog);
                }
                if widgets::button(ui, "Add custom gear").clicked() {
                    self.form = Some((new_item(), true));
                }
            });
        });
        ui.add_space(16.0);
        if mine.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Your bag is empty").font(semibold(18.0)).color(TEXT));
                ui.label(widgets::dim("Add the cameras, lenses and accessories you own. Each one shows its full specs, and kits check how they work together."));
                ui.add_space(10.0);
                if widgets::primary(ui, "Browse the catalog").clicked() {
                    self.go(Page::Catalog);
                }
            });
            return;
        }
        let refs: Vec<&Value> = mine.iter().collect();
        self.f.bar(ui, &refs, "mine");
        ui.add_space(12.0);
        let shown: Vec<Value> = mine.iter().filter(|g| self.f.keep(g)).cloned().collect();
        self.grid(ui, &shown, false);
    }

    fn catalog(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| Self::head(ui, "Gear", "Gear catalog", &format!("{} items. Click one for full specs, or add it to My Gear.", self.g.all.len())));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::primary(ui, "Add custom gear").clicked() {
                    self.form = Some((new_item(), true));
                }
            });
        });
        ui.add_space(8.0);
        self.refresh_row(ui);
        ui.add_space(12.0);
        let all = self.g.all.clone();
        let refs: Vec<&Value> = all.iter().collect();
        self.f.bar(ui, &refs, "cat");
        ui.add_space(12.0);
        let shown: Vec<Value> = all.into_iter().filter(|g| self.f.keep(g)).collect();
        self.grid(ui, &shown, true);
    }

    /// Gear cards in rows; `own_button` adds the + / ✓ My Gear button.
    fn grid(&mut self, ui: &mut Ui, items: &[Value], own_button: bool) {
        let w = 280.0;
        let cols = ((ui.available_width() + 12.0) / (w + 12.0)).floor().max(1.0) as usize;
        for row in items.chunks(cols) {
            ui.horizontal(|ui| {
                for g in row {
                    self.card(ui, g, w, own_button);
                    ui.add_space(4.0);
                }
            });
            ui.add_space(8.0);
        }
        if items.is_empty() {
            ui.label(widgets::dim("Nothing matches."));
        }
    }

    fn card(&mut self, ui: &mut Ui, g: &Value, w: f32, own_button: bool) -> egui::Response {
        let id = s(g, "id").to_string();
        let owned = self.g.is_owned(&id);
        let (rect, r) = ui.allocate_exact_size(egui::vec2(w, 76.0), Sense::click());
        let p = ui.painter();
        let sel = self.detail.as_deref() == Some(&id);
        p.rect(rect, egui::CornerRadius::same(R3), if r.hovered() || sel { RAISED } else { BG2 }, Stroke::new(1.0, if sel { LINE2 } else { LINE }), egui::StrokeKind::Inside);
        let icon = egui::Rect::from_min_size(rect.min + egui::vec2(12.0, 14.0), egui::vec2(20.0, 20.0));
        crate::theme::icon(type_icon(g), 20.0, TEXT2).paint_at(ui, icon);
        let x = rect.min.x + 44.0;
        let mut brand = format!("{} · {}", s(g, "brand"), type_label(g));
        if g["builtIn"] == false {
            brand += " · Custom";
        }
        let tw = w - 44.0 - if own_button { 40.0 } else { 12.0 };
        let clip = ui.painter().with_clip_rect(egui::Rect::from_min_size(egui::pos2(x, rect.min.y), egui::vec2(tw, rect.height())));
        clip.text(egui::pos2(x, rect.min.y + 12.0), egui::Align2::LEFT_TOP, brand, egui::FontId::proportional(11.5), MUTED);
        clip.text(egui::pos2(x, rect.min.y + 28.0), egui::Align2::LEFT_TOP, s(g, "model"), semibold(14.0), TEXT);
        clip.text(egui::pos2(x, rect.min.y + 50.0), egui::Align2::LEFT_TOP, key_specs(g).join(" · "), egui::FontId::proportional(11.5), FAINT);
        let mut toggled = false;
        if own_button {
            let b = egui::Rect::from_center_size(egui::pos2(rect.max.x - 22.0, rect.center().y), egui::vec2(26.0, 26.0));
            let br = ui.interact(b, ui.scope_id().with(("own", &id)), Sense::click()).on_hover_text(if owned { "In My Gear (click to remove)" } else { "Add to My Gear" });
            ui.painter().rect_filled(b, egui::CornerRadius::same(6), if owned { ACCENT } else if br.hovered() { STAGE } else { RAISED });
            crate::theme::icon(if owned { "check" } else { "plus" }, 15.0, if owned { ACCENT_INK } else { TEXT2 }).paint_at(ui, b.shrink(5.5));
            if br.clicked() {
                self.g.toggle_owned(&id);
                toggled = true;
            }
        }
        if r.clicked() && !toggled {
            self.open_detail(&id);
        }
        r.context_menu(|ui| {
            ui.label(RichText::new(format!("{} {}", s(g, "brand"), s(g, "model"))).size(11.0).color(MUTED));
            if ui.button("Show details").clicked() {
                self.open_detail(&id);
                ui.close();
            }
            if ui.button(if owned { "Remove from My Gear" } else { "Add to My Gear" }).clicked() {
                self.g.toggle_owned(&id);
                ui.close();
            }
            if ui.button("Copy name").clicked() {
                ui.ctx().copy_text(format!("{} {}", s(g, "brand"), s(g, "model")));
                ui.close();
            }
        });
        r
    }

    pub fn open_detail(&mut self, id: &str) {
        self.detail = Some(id.to_string());
        self.fw = self.g.item(id).map(|g| s(g, "firmware").to_string()).unwrap_or_default();
    }

    fn detail_ui(&mut self, ui: &mut Ui) {
        let Some(id) = self.detail.clone() else { return };
        let Some(g) = self.g.item(&id).cloned() else {
            self.detail = None;
            return;
        };
        let owned = self.g.is_owned(&id);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} · {}", s(&g, "brand"), type_label(&g))).size(12.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::icon_button(ui, "x", "Close").clicked() {
                    self.detail = None;
                }
            });
        });
        ui.label(RichText::new(s(&g, "model")).font(semibold(20.0)).color(TEXT));
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            let r = if owned { widgets::button(ui, "In My Gear") } else { widgets::primary(ui, "Add to My Gear") };
            if r.clicked() {
                self.g.toggle_owned(&id);
            }
            if widgets::button(ui, "Edit").clicked() {
                self.form = Some((g.clone(), false));
            }
            if self.g.has_override(&id) && widgets::button(ui, "Reset specs").clicked() {
                self.g.reset_item(&id);
            }
            if g["builtIn"] == false && widgets::button(ui, "Delete").clicked() {
                self.g.delete_item(&id);
                self.detail = None;
            }
        });
        if g["type"] == "body" {
            ui.add_space(14.0);
            ui.label(widgets::dim("Your firmware version"));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.fw).hint_text("e.g. 3.10").desired_width(120.0));
                let changed = self.fw.trim() != s(&g, "firmware");
                if ui.add_enabled_ui(changed, |ui| widgets::button(ui, "Save")).inner.clicked() {
                    self.g.set_firmware(&id, self.fw.trim());
                }
            });
            for f in g["firmwareFeatures"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                ui.label(widgets::dim(format!("{} needs firmware {}+", s(f, "feature"), s(f, "minFirmware"))));
            }
            ui.label(widgets::faint("Used to check firmware-dependent features. Find it in the camera's setup menu."));
        }
        ui.add_space(14.0);
        egui::Grid::new("gear-specs").num_columns(2).spacing([16.0, 6.0]).max_col_width(190.0).show(ui, |ui| {
            for (k, label) in fields(s(&g, "type")) {
                let v = &g[*k];
                let text = spec_text(k, v);
                if text.is_empty() {
                    continue;
                }
                ui.label(widgets::dim(*label));
                ui.add(egui::Label::new(RichText::new(text).color(TEXT2)).wrap());
                ui.end_row();
            }
            for b in g["batteryAlso"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                ui.label(widgets::dim("Also takes"));
                ui.add(egui::Label::new(RichText::new(format!("{}: {}", s(b, "model"), s(b, "note"))).color(TEXT2)).wrap());
                ui.end_row();
            }
        });
        if !s(&g, "notes").is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new(s(&g, "notes")).color(TEXT2));
        }
        let used = self.g.used_in(&id);
        if !used.is_empty() {
            ui.add_space(14.0);
            ui.label(RichText::new("Used in kits").font(semibold(13.0)).color(TEXT));
            for u in used {
                ui.label(widgets::dim(u));
            }
        }
        if g["builtIn"] == true {
            ui.add_space(12.0);
            ui.label(widgets::faint("Specs are approximate starter data. Edit them if anything differs from your gear."));
        }
    }

    fn news(&mut self, ui: &mut Ui) {
        self.g.mark_news_seen();
        let mut months: Vec<Value> = self.g.news["months"].as_array().cloned().unwrap_or_default();
        months.sort_by(|a, b| s(b, "id").cmp(s(a, "id")));
        let Some(first) = months.first() else {
            Self::head(ui, "Monthly news", "No news yet", "The first monthly summary will appear here.");
            return;
        };
        let mid = self.month.clone().unwrap_or_else(|| s(first, "id").to_string());
        let month = months.iter().find(|m| s(m, "id") == mid).unwrap_or(first).clone();
        let items: Vec<Value> = month["items"].as_array().cloned().unwrap_or_default();
        ui.horizontal(|ui| {
            ui.vertical(|ui| Self::head(ui, "Monthly news", s(&month, "title"), &format!("{} announcements", items.len())));
            if months.len() > 1 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for m in months.iter().take(6).rev() {
                        let t = s(m, "title").split(' ').next().unwrap_or("");
                        let label = format!("{} {}", t.chars().take(3).collect::<String>(), s(m, "id").get(2..4).unwrap_or(""));
                        if ui.selectable_label(s(m, "id") == s(&month, "id"), label).clicked() {
                            self.month = Some(s(m, "id").to_string());
                        }
                    }
                });
            }
        });
        ui.add_space(16.0);
        boxed(ui, |ui| {
            ui.label(RichText::new("Month in review").font(semibold(14.0)).color(TEXT));
            ui.add_space(4.0);
            ui.label(RichText::new(s(&month, "summary")).color(TEXT2));
            if !s(&month, "forYou").is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("For your kit").size(12.0).color(MUTED));
                ui.label(RichText::new(s(&month, "forYou")).color(TEXT));
            }
        });
        let kinds = [("Camera", "Cameras"), ("Lens", "Lenses"), ("Accessory", "Accessories"), ("In development", "In development"), ("Cinema", "Cinema")];
        let mut groups: Vec<(&str, Vec<&Value>)> = kinds.iter().map(|(k, l)| (*l, items.iter().filter(|i| s(i, "kind") == *k).collect())).collect();
        groups.push(("Other", items.iter().filter(|i| !kinds.iter().any(|k| s(i, "kind") == k.0)).collect()));
        for (label, mut list) in groups {
            if list.is_empty() {
                continue;
            }
            list.sort_by(|a, b| s(b, "date").cmp(s(a, "date")));
            ui.add_space(18.0);
            ui.label(RichText::new(label).font(semibold(15.0)).color(TEXT));
            ui.add_space(6.0);
            let w = 340.0;
            let cols = ((ui.available_width() + 12.0) / (w + 12.0)).floor().max(1.0) as usize;
            for row in list.chunks(cols) {
                ui.horizontal_top(|ui| {
                    for it in row {
                        ui.allocate_ui_with_layout(egui::vec2(w, 10.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.set_width(w);
                            boxed(ui, |ui| self.news_card(ui, it));
                        });
                        ui.add_space(4.0);
                    }
                });
                ui.add_space(8.0);
            }
        }
        ui.add_space(12.0);
        ui.label(widgets::faint("Summaries are written from manufacturer announcements and photo news sites. Check the source before buying."));
    }

    fn news_card(&mut self, ui: &mut Ui, it: &Value) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(s(it, "brand")).size(12.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(widgets::faint(short_date(s(it, "date")))));
        });
        ui.label(RichText::new(s(it, "name")).font(semibold(14.0)).color(TEXT));
        for h in it["highlights"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            ui.label(RichText::new(format!("• {}", h.as_str().unwrap_or(""))).color(TEXT2));
        }
        if !s(it, "price").is_empty() {
            ui.label(widgets::dim(format!("Price: {}", s(it, "price"))));
        }
        if !s(it, "availability").is_empty() {
            ui.label(widgets::dim(format!("Available: {}", s(it, "availability"))));
        }
        if !s(it, "note").is_empty() {
            ui.label(widgets::faint(s(it, "note")));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let gid = s(it, "catalogId");
            if !gid.is_empty() && self.g.item(gid).is_some() {
                if widgets::button(ui, "View specs").clicked() {
                    self.open_detail(gid);
                }
                let owned = self.g.is_owned(gid);
                if widgets::button(ui, if owned { "Owned" } else { "Add to My Gear" }).clicked() {
                    self.g.toggle_owned(gid);
                }
            }
            let src = s(it, "source");
            if src.starts_with("https://") && ui.link("Source").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(src));
            }
        });
    }

    fn group(&mut self, ui: &mut Ui, gid: &str) {
        let Some(group) = self.g.groups().iter().find(|g| s(g, "id") == gid).cloned() else {
            self.go(Page::Mine);
            return;
        };
        let kits: Vec<Value> = group["presets"].as_array().cloned().unwrap_or_default();
        ui.horizontal(|ui| {
            ui.vertical(|ui| Self::head(ui, "Group", s(&group, "name"), &format!("{} {}", kits.len(), pl(kits.len(), "kit", "kits"))));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::primary(ui, "New kit").clicked() {
                    self.dlg = Some(Dlg::NewKit(gid.into(), String::new()));
                }
                if widgets::button(ui, "Rename").clicked() {
                    self.dlg = Some(Dlg::RenameGroup(gid.into(), s(&group, "name").into()));
                }
                if widgets::button(ui, "Delete group").clicked() {
                    self.dlg = Some(Dlg::DeleteGroup(gid.into()));
                }
            });
        });
        ui.add_space(16.0);
        let apps = self.g.apps();
        let w = 340.0;
        let cols = ((ui.available_width() + 12.0) / (w + 12.0)).floor().max(1.0) as usize;
        for row in kits.chunks(cols) {
            ui.horizontal_top(|ui| {
                for k in row {
                    let r = self.kit_card(ui, k, w, &apps);
                    let kid = s(k, "id").to_string();
                    if r.clicked() {
                        self.go(Page::Kit(gid.into(), kid.clone()));
                    }
                    r.context_menu(|ui| {
                        if ui.button("Open").clicked() {
                            self.go(Page::Kit(gid.into(), kid.clone()));
                            ui.close();
                        }
                        if ui.button("Duplicate").clicked() {
                            self.g.duplicate_kit(gid, &kid);
                            ui.close();
                        }
                        if ui.button("Delete kit…").clicked() {
                            self.dlg = Some(Dlg::DeleteKit(gid.into(), kid.clone()));
                            ui.close();
                        }
                    });
                    ui.add_space(4.0);
                }
            });
            ui.add_space(8.0);
        }
        if kits.is_empty() {
            ui.label(widgets::dim("No kits yet. A kit is a set of bodies, lenses and accessories; Flightroom checks that they work together."));
        }
    }

    fn report_for(&self, kit: &Value, apps: &[String]) -> Report {
        let resolved: Vec<String> = kit["resolved"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        compat::apply_resolved(compat::check_kit(kit, &self.g.all, Some(apps)), &resolved)
    }

    fn kit_card(&mut self, ui: &mut Ui, kit: &Value, w: f32, apps: &[String]) -> egui::Response {
        let r = self.report_for(kit, apps);
        let items: Vec<String> = ["bodyIds", "lensIds"].iter().flat_map(|k| kit[*k].as_array().cloned().unwrap_or_default()).filter_map(|id| self.g.item(id.as_str()?).map(|g| s(g, "model").to_string())).collect();
        let accs = kit["accessoryIds"].as_array().map_or(0, Vec::len);
        let resp = egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)).corner_radius(egui::CornerRadius::same(R3)).inner_margin(16).show(ui, |ui| {
            ui.set_width(w - 32.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(s(kit, "name")).font(semibold(15.0)).color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| status(ui, r.overall, short(r.overall)));
            });
            if !s(kit, "notes").is_empty() {
                ui.label(widgets::dim(s(kit, "notes")));
            }
            let mut line = items.iter().take(5).cloned().collect::<Vec<_>>().join(" · ");
            if items.len() > 5 {
                line += &format!(" +{}", items.len() - 5);
            }
            if accs > 0 {
                line += &format!("{}{accs} {}", if line.is_empty() { "" } else { " · " }, pl(accs, "accessory", "accessories"));
            }
            ui.label(widgets::faint(line));
            counts(ui, &r);
        });
        ui.interact(resp.response.rect, ui.scope_id().with(("kit", s(kit, "id"))), Sense::click())
    }

    fn kit(&mut self, ui: &mut Ui, gid: &str, kid: &str) {
        let Some(group) = self.g.groups().iter().find(|g| s(g, "id") == gid).cloned() else {
            self.go(Page::Mine);
            return;
        };
        let Some(kit) = group["presets"].as_array().and_then(|a| a.iter().find(|p| s(p, "id") == kid)).cloned() else {
            self.go(Page::Group(gid.into()));
            return;
        };
        let apps = self.g.apps();
        let r = self.report_for(&kit, &apps);
        let ids = |k: &str| -> Vec<String> { kit[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() };
        let (bodies, lenses, accs) = (ids("bodyIds"), ids("lensIds"), ids("accessoryIds"));
        ui.horizontal(|ui| {
            if widgets::icon_button(ui, "back", "Back to the group").clicked() {
                self.go(Page::Group(gid.into()));
            }
            ui.label(RichText::new(s(&group, "name")).size(12.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::button(ui, "Delete").clicked() {
                    self.dlg = Some(Dlg::DeleteKit(gid.into(), kid.into()));
                }
                if widgets::button(ui, "Duplicate").clicked() {
                    self.g.duplicate_kit(gid, kid);
                }
            });
        });
        let mut name = s(&kit, "name").to_string();
        let mut notes = s(&kit, "notes").to_string();
        let a = ui.add(egui::TextEdit::singleline(&mut name).font(semibold(22.0)).frame(egui::Frame::NONE).desired_width(600.0));
        let b = ui.add(egui::TextEdit::singleline(&mut notes).hint_text("Add a note about this kit…").frame(egui::Frame::NONE).desired_width(600.0));
        if a.changed() || b.changed() {
            if let Some(k) = self.g.kit_mut(gid, kid) {
                k["name"] = json!(name);
                k["notes"] = json!(notes);
            }
        }
        if a.lost_focus() || b.lost_focus() {
            self.g.save();
        }
        ui.add_space(12.0);
        let weight: f64 = bodies.iter().chain(&lenses).chain(&accs).filter_map(|id| self.g.item(id)).map(|g| g["weight"].as_f64().unwrap_or(0.0)).sum();
        boxed(ui, |ui| {
            ui.horizontal(|ui| {
                status(ui, r.overall, &compat::verdict(&r));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| counts(ui, &r));
            });
            let mut sub = format!("{} {} · {} {} · {} {}", bodies.len(), pl(bodies.len(), "body", "bodies"), lenses.len(), pl(lenses.len(), "lens", "lenses"), accs.len(), pl(accs.len(), "accessory", "accessories"));
            if weight > 0.0 {
                sub += &format!(" · {:.2} kg total", weight / 1000.0);
            }
            ui.label(widgets::dim(sub));
        });
        ui.add_space(16.0);
        ui.columns(2, |cols| {
            let cw = cols[0].available_width() - 34.0;
            for (title, list, typ) in [("Camera bodies", &bodies, "body"), ("Lenses", &lenses, "lens"), ("Accessories", &accs, "accessory")] {
                let ui = &mut cols[0];
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).font(semibold(14.0)).color(TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::button(ui, "Add").clicked() {
                            let mine = !self.g.owned().is_empty();
                            self.picker = Some(Picker { gid: gid.into(), kid: kid.into(), f: Filter::new(typ), mine_only: mine });
                        }
                    });
                });
                if list.is_empty() {
                    ui.label(widgets::faint("None yet."));
                }
                for id in list {
                    let Some(g) = self.g.item(id).cloned() else { continue };
                    ui.horizontal(|ui| {
                        self.card(ui, &g, cw, false);
                        if widgets::icon_button(ui, "x", "Remove from this kit").clicked() {
                            let k = list_key(&g);
                            if let Some(p) = self.g.kit_mut(gid, kid) {
                                let v: Vec<Value> = p[k].as_array().cloned().unwrap_or_default().into_iter().filter(|x| x != id.as_str()).collect();
                                p[k] = Value::Array(v);
                            }
                            self.g.save();
                        }
                    });
                    ui.add_space(4.0);
                }
                ui.add_space(14.0);
            }
            self.report_ui(&mut cols[1], &r, &bodies, &lenses, gid, kid, &kit);
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn report_ui(&mut self, ui: &mut Ui, r: &Report, bodies: &[String], lenses: &[String], gid: &str, kid: &str, kit: &Value) {
        if !bodies.is_empty() && !lenses.is_empty() {
            boxed(ui, |ui| {
                ui.label(RichText::new("Lens × body").font(semibold(14.0)).color(TEXT));
                ui.add_space(6.0);
                egui::ScrollArea::horizontal().id_salt("matrix").show(ui, |ui| {
                    egui::Grid::new("matrix").spacing([18.0, 10.0]).show(ui, |ui| {
                        ui.label("");
                        for b in bodies {
                            let g = self.g.item(b);
                            ui.vertical(|ui| {
                                ui.add(egui::Label::new(RichText::new(g.map_or("", |g| s(g, "model"))).color(TEXT2)).extend());
                                ui.add(egui::Label::new(widgets::faint(g.map_or("", |g| s(g, "mount")))).extend());
                            });
                        }
                        ui.end_row();
                        for l in lenses {
                            let Some(lg) = self.g.item(l) else { continue };
                            ui.vertical(|ui| {
                                ui.add(egui::Label::new(RichText::new(s(lg, "model")).color(TEXT2)).extend());
                                ui.add(egui::Label::new(widgets::faint(s(lg, "mount"))).extend());
                            });
                            for b in bodies {
                                match r.matrix.get(b).and_then(|row| row.get(l)) {
                                    Some(c) => {
                                        status(ui, c.level, &c.label).on_hover_text(c.notes.join(" "));
                                    }
                                    None => {
                                        ui.label("");
                                    }
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
            });
            ui.add_space(12.0);
        }
        boxed(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Compatibility report").font(semibold(14.0)).color(TEXT));
            });
            ui.add_space(6.0);
            let issues = r.counts.warn + r.counts.bad;
            let mut opts: Vec<(&'static str, String)> = vec![("problems", format!("Issues ({issues})"))];
            if r.resolved_count > 0 {
                opts.push(("resolved", format!("Resolved ({})", r.resolved_count)));
            }
            opts.push(("all", format!("All checks ({})", r.checks.len())));
            let o: Vec<(&'static str, &str)> = opts.iter().map(|(k, l)| (*k, l.as_str())).collect();
            widgets::segmented(ui, &mut self.report, &o);
            ui.add_space(8.0);
            let issue = |c: &compat::Check| c.level >= Level::Warn;
            let shown: Vec<&compat::Check> = r.checks.iter().filter(|c| match self.report {
                "all" => true,
                "resolved" => c.resolved,
                _ => issue(c) && !c.resolved,
            }).collect();
            if shown.is_empty() {
                ui.label(widgets::dim(if r.checks.is_empty() {
                    "Add a camera body to start checking compatibility.".to_string()
                } else if self.report == "resolved" {
                    "Nothing marked as resolved.".into()
                } else if r.resolved_count > 0 {
                    format!("No open issues. {} marked as resolved.", r.resolved_count)
                } else {
                    "No issues. Everything in this kit works together.".into()
                }));
            }
            let mut toggle = None;
            for cat in ["Lens mount", "Firmware", "Editing apps", "Power", "Storage", "Filters", "Hot shoe", "Audio", "Support"] {
                let mut list: Vec<&&compat::Check> = shown.iter().filter(|c| c.category == cat).collect();
                if list.is_empty() {
                    continue;
                }
                list.sort_by(|a, b| b.level.cmp(&a.level));
                ui.add_space(6.0);
                ui.label(RichText::new(cat).size(12.0).color(MUTED));
                for c in list {
                    ui.horizontal(|ui| {
                        let lv = if c.resolved { Level::Ok } else { c.level };
                        ui.label(RichText::new(if c.resolved { "✓" } else { sym(lv) }).color(level_colour(lv)));
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - if issue(c) { 110.0 } else { 0.0 });
                            ui.label(RichText::new(&c.title).color(if c.resolved { MUTED } else { TEXT }));
                            if !c.detail.is_empty() {
                                ui.label(widgets::faint(&c.detail));
                            }
                        });
                        if issue(c) {
                            let b = widgets::button(ui, if c.resolved { "Undo" } else { "Resolved" }).on_hover_text(if c.resolved { "Show this as an issue again" } else { "Hide this issue, e.g. you already have the adapter" });
                            if b.clicked() {
                                toggle = Some(c.key());
                            }
                        }
                    });
                }
            }
            if let Some(k) = toggle {
                let mut res: Vec<String> = kit["resolved"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                if let Some(i) = res.iter().position(|x| *x == k) {
                    res.remove(i);
                } else {
                    res.push(k);
                }
                if let Some(p) = self.g.kit_mut(gid, kid) {
                    p["resolved"] = json!(res);
                }
                self.g.save();
            }
        });
        ui.add_space(12.0);
        boxed(ui, |ui| {
            ui.label(RichText::new("Editing apps checked").font(semibold(14.0)).color(TEXT));
            let mut apps = self.g.apps();
            let mut changed = false;
            for (id, name, _) in compat::EDITING_APPS {
                let mut on = apps.iter().any(|a| a == id);
                if crate::widgets::check(ui, &mut on, name).changed() {
                    changed = true;
                    if on {
                        apps.push(id.into());
                    } else {
                        apps.retain(|a| a != id);
                    }
                }
            }
            if changed {
                self.g.set_apps(apps);
            }
        });
    }

    fn picker_ui(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.picker else { return };
        let mut open = true;
        let mut add = None;
        let already: Vec<String> = self.g.groups().iter().find(|g| g["id"] == p.gid.as_str()).and_then(|g| g["presets"].as_array()?.iter().find(|k| k["id"] == p.kid.as_str()).cloned()).map(|k| ["bodyIds", "lensIds", "accessoryIds"].iter().flat_map(|x| k[*x].as_array().cloned().unwrap_or_default()).filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        let pool: Vec<&Value> = self.g.all.iter().filter(|g| !p.mine_only || self.g.is_owned(s(g, "id"))).collect();
        egui::Window::new("Add gear to the kit").open(&mut open).collapsible(false).resizable(true).default_size([620.0, 560.0]).default_pos(ctx.content_rect().center() - egui::vec2(310.0, 280.0)).show(ctx, |ui| {
            p.f.bar(ui, &pool, "picker");
            crate::widgets::check(ui, &mut p.mine_only, "Only show My Gear");
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                let list: Vec<&&Value> = pool.iter().filter(|g| p.f.keep(g)).collect();
                if list.is_empty() {
                    ui.label(widgets::dim(if p.mine_only { "Nothing matches. Try turning off \"Only show My Gear\"." } else { "Nothing matches." }));
                }
                for g in list {
                    ui.horizontal(|ui| {
                        let id = s(g, "id");
                        let added = already.iter().any(|x| x == id);
                        ui.vertical(|ui| {
                            ui.set_width(460.0);
                            ui.label(RichText::new(format!("{} {}", s(g, "brand"), s(g, "model"))).color(TEXT));
                            ui.label(widgets::faint(format!("{} · {}", type_label(g), key_specs(g).join(" · "))));
                        });
                        if ui.add_enabled_ui(!added, |ui| widgets::button(ui, if added { "Added" } else { "Add" })).inner.clicked() {
                            add = Some((*g).clone());
                        }
                    });
                    ui.add_space(2.0);
                }
            });
        });
        let (gid, kid) = (p.gid.clone(), p.kid.clone());
        if let Some(g) = add {
            let k = list_key(&g);
            if let Some(kit) = self.g.kit_mut(&gid, &kid) {
                let mut v = kit[k].as_array().cloned().unwrap_or_default();
                if !v.contains(&g["id"]) {
                    v.push(g["id"].clone());
                }
                kit[k] = Value::Array(v);
            }
            self.g.save();
        }
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.picker = None;
        }
    }

    fn form_ui(&mut self, ctx: &egui::Context) {
        let Some((g, new)) = &mut self.form else { return };
        let mut save = false;
        let mut close = false;
        let title = if *new { "Add custom gear".to_string() } else { format!("Edit {}", s(g, "model")) };
        egui::Window::new(title).collapsible(false).resizable(false).default_width(520.0).default_pos(ctx.content_rect().center() - egui::vec2(260.0, 260.0)).show(ctx, |ui| {
            egui::Grid::new("gear-form").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                if *new {
                    ui.label(widgets::dim("Type"));
                    let mut t = s(g, "type").to_string();
                    crate::widgets::Dd::from_id_salt("gf-type").selected_text(match t.as_str() { "lens" => "Lens", "accessory" => "Accessory", _ => "Camera body" }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut t, "body".into(), "Camera body");
                        ui.selectable_value(&mut t, "lens".into(), "Lens");
                        ui.selectable_value(&mut t, "accessory".into(), "Accessory");
                    });
                    if t != s(g, "type") {
                        g["type"] = json!(t);
                        g["category"] = if t == "accessory" { json!("Adapter") } else { Value::Null };
                    }
                    ui.end_row();
                }
                text(ui, g, "brand", "Brand", "Sony");
                text(ui, g, "model", "Model", "α7 IV");
                match s(g, "type") {
                    "body" => {
                        pick(ui, g, "mount", "Lens mount", &gear::MOUNTS);
                        pick(ui, g, "sensor", "Sensor", &gear::SENSORS);
                        number(ui, g, "megapixels", "Megapixels");
                        text(ui, g, "maxVideo", "Max video", "4K 60p");
                        text(ui, g, "rawFormat", "RAW format", "ARW");
                        text(ui, g, "battery", "Battery model", "NP-FZ100");
                        list(ui, g, "cardSlots", "Card slots (comma separated)", "CFexpress B, SD");
                        text(ui, g, "shoe", "Hot shoe", "Sony MI");
                        number(ui, g, "weight", "Weight (g)");
                        text(ui, g, "firmware", "Your firmware", "1.00");
                        flag(ui, g, "ibis", "In-body stabilization");
                        ui.label(widgets::dim("Video formats"));
                        ui.horizontal_wrapped(|ui| {
                            ui.set_max_width(320.0);
                            let mut have: Vec<String> = g["videoFormats"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                            for f in compat::VIDEO_FORMATS {
                                let on = have.iter().any(|x| x == f);
                                if ui.selectable_label(on, f).clicked() {
                                    if on {
                                        have.retain(|x| x != f);
                                    } else {
                                        have.push(f.into());
                                    }
                                    g["videoFormats"] = json!(have);
                                }
                            }
                        });
                        ui.end_row();
                    }
                    "lens" => {
                        pick(ui, g, "mount", "Mount", &gear::MOUNTS);
                        pick(ui, g, "coverage", "Image circle", &gear::SENSORS);
                        if s(g, "mount") == "Nikon F" {
                            pick(ui, g, "fType", "Nikon F type", &gear::F_TYPES);
                        }
                        text(ui, g, "focal", "Focal length", "24-70mm");
                        text(ui, g, "aperture", "Max aperture", "f/2.8");
                        number(ui, g, "filterThread", "Filter thread (mm)");
                        number(ui, g, "weight", "Weight (g)");
                        flag(ui, g, "stabilized", "Optical stabilization");
                    }
                    _ => {
                        pick(ui, g, "category", "Category", &gear::ACCESSORY_CATEGORIES);
                        match s(g, "category") {
                            "Adapter" => {
                                pick(ui, g, "fromMount", "Lens side (from)", &gear::MOUNTS);
                                pick(ui, g, "toMount", "Camera side (to)", &gear::MOUNTS);
                                ui.label(widgets::dim("Autofocus"));
                                let mut af = if s(g, "af").is_empty() { "good".to_string() } else { s(g, "af").to_string() };
                                let afs = [("full", "Full autofocus"), ("good", "Autofocus works"), ("limited", "Limited / unreliable"), ("mf", "Manual focus only")];
                                crate::widgets::Dd::from_id_salt("gf-af").selected_text(afs.iter().find(|x| x.0 == af).map_or("", |x| x.1)).show_ui(ui, |ui| {
                                    for (k, l) in afs {
                                        ui.selectable_value(&mut af, k.to_string(), l);
                                    }
                                });
                                g["af"] = json!(af);
                                ui.end_row();
                            }
                            "Battery" => text(ui, g, "batteryModel", "Battery model", "NP-FZ100"),
                            "Memory card" => pick(ui, g, "cardType", "Card type", &gear::CARD_TYPES),
                            "Filter" => number(ui, g, "threadSize", "Thread size (mm)"),
                            "Flash" => text(ui, g, "shoe", "Shoe system", "Sony MI"),
                            "Microphone" => pick(ui, g, "connection", "Connection", &["3.5mm", "Sony MI"]),
                            "Gimbal" | "Tripod" => number(ui, g, "maxPayload", "Max payload (g)"),
                            _ => {}
                        }
                        number(ui, g, "weight", "Weight (g)");
                    }
                }
                text(ui, g, "notes", "Notes", "");
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let ok = !s(g, "brand").trim().is_empty() && !s(g, "model").trim().is_empty();
                if ui.add_enabled_ui(ok, |ui| widgets::primary(ui, "Save")).inner.clicked() {
                    save = true;
                }
                if widgets::button(ui, "Cancel").clicked() {
                    close = true;
                }
            });
        });
        if save {
            let (mut g, _) = self.form.take().unwrap();
            if s(&g, "id").is_empty() {
                g["id"] = json!(gear::uid("custom"));
            }
            if g["type"] == "body" && !g["firmwareFeatures"].is_array() {
                g["firmwareFeatures"] = json!([]);
            }
            let id = s(&g, "id").to_string();
            self.g.save_item(g);
            self.open_detail(&id);
        } else if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.form = None;
        }
    }

    fn dlg_ui(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.dlg else { return };
        let mut done = false;
        let mut close = false;
        let (title, ok) = match d {
            Dlg::NewGroup(_) => ("New group", "Create"),
            Dlg::RenameGroup(..) => ("Rename group", "Save"),
            Dlg::NewKit(..) => ("New kit", "Create"),
            Dlg::DeleteKit(..) => ("Delete kit?", "Delete"),
            Dlg::DeleteGroup(_) => ("Delete group?", "Delete"),
        };
        egui::Window::new(title).collapsible(false).resizable(false).default_width(380.0).default_pos(ctx.content_rect().center() - egui::vec2(190.0, 80.0)).show(ctx, |ui| {
            let kit = matches!(d, Dlg::NewKit(..));
            match d {
                Dlg::NewGroup(n) | Dlg::RenameGroup(_, n) | Dlg::NewKit(_, n) => {
                    let r = ui.add(egui::TextEdit::singleline(n).hint_text(if kit { "e.g. Night match kit" } else { "Weddings, Travel, Astro…" }).desired_width(340.0));
                    r.request_focus();
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        done = true;
                    }
                }
                Dlg::DeleteKit(..) => {
                    ui.label(widgets::dim("The kit is deleted. The gear in it stays in My Gear."));
                }
                Dlg::DeleteGroup(_) => {
                    ui.label(widgets::dim("The group and its kits are deleted. Your gear stays in My Gear."));
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if widgets::primary(ui, ok).clicked() {
                    done = true;
                }
                if widgets::button(ui, "Cancel").clicked() {
                    close = true;
                }
            });
        });
        if done {
            match self.dlg.take().unwrap() {
                Dlg::NewGroup(n) if !n.trim().is_empty() => {
                    let id = self.g.add_group(n.trim(), "#4dabf7");
                    self.go(Page::Group(id));
                }
                Dlg::RenameGroup(gid, n) if !n.trim().is_empty() => {
                    if let Some(g) = self.g.group_mut(&gid) {
                        g["name"] = json!(n.trim());
                    }
                    self.g.save();
                }
                Dlg::NewKit(gid, n) if !n.trim().is_empty() => {
                    if let Some(kid) = self.g.add_kit(&gid, n.trim()) {
                        self.go(Page::Kit(gid, kid));
                    }
                }
                Dlg::DeleteKit(gid, kid) => {
                    self.g.delete_kit(&gid, &kid);
                    self.go(Page::Group(gid));
                }
                Dlg::DeleteGroup(gid) => {
                    self.g.delete_group(&gid);
                    self.go(Page::Mine);
                }
                d => self.dlg = Some(d),
            }
        } else if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.dlg = None;
        }
    }
}

/// A group's colour ("#8b7bff").
pub fn hex(c: &str) -> Color32 {
    let c = c.trim_start_matches('#');
    let v = u32::from_str_radix(c, 16).unwrap_or(0x9a9a9a);
    if c.len() == 3 {
        let (r, g, b) = (((v >> 8) & 15) as u8 * 17, ((v >> 4) & 15) as u8 * 17, (v & 15) as u8 * 17);
        return Color32::from_rgb(r, g, b);
    }
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn s<'a>(g: &'a Value, k: &str) -> &'a str {
    g.get(k).and_then(Value::as_str).unwrap_or("")
}

fn pl(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 {
        one
    } else {
        many
    }
}


fn new_item() -> Value {
    json!({ "type": "body", "brand": "", "model": "", "mount": "Sony E", "sensor": "Full Frame", "videoFormats": [], "cardSlots": [], "firmwareFeatures": [] })
}

fn list_key(g: &Value) -> &'static str {
    match s(g, "type") {
        "body" => "bodyIds",
        "lens" => "lensIds",
        _ => "accessoryIds",
    }
}

fn type_label(g: &Value) -> &str {
    match s(g, "type") {
        "body" => "Camera body",
        "lens" => "Lens",
        _ => s(g, "category"),
    }
}

fn type_icon(g: &Value) -> &'static str {
    match s(g, "type") {
        "body" => "body",
        "lens" => "lens",
        _ => "accessory",
    }
}

fn num_text(v: &Value) -> String {
    match v.as_f64() {
        Some(x) if x.fract() == 0.0 => format!("{}", x as i64),
        Some(x) => format!("{x}"),
        None => s_val(v),
    }
}

fn s_val(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// One line of the most useful specs for a card (3.x keySpecs).
fn key_specs(g: &Value) -> Vec<String> {
    let f = |ks: &[&str]| ks.iter().map(|k| s(g, k).to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>();
    match s(g, "type") {
        "body" => {
            let mut v = f(&["mount", "sensor"]);
            if g["megapixels"].as_f64().is_some_and(|m| m != 0.0) {
                v.push(format!("{} MP", num_text(&g["megapixels"])));
            }
            v.extend(f(&["maxVideo"]));
            v
        }
        "lens" => f(&["mount", "focal", "aperture", "coverage"]),
        _ => match s(g, "category") {
            "Adapter" => vec![format!("{} → {}", s(g, "fromMount"), s(g, "toMount"))],
            "Battery" => f(&["batteryModel"]),
            "Memory card" => f(&["cardType"]),
            "Filter" => vec![format!("{}mm thread", num_text(&g["threadSize"]))],
            "Flash" => f(&["shoe"]),
            "Microphone" => vec![if s(g, "connection") == "3.5mm" { "3.5mm input".into() } else { format!("{} shoe", s(g, "connection")) }],
            "Gimbal" | "Tripod" => vec![format!("Max {:.1} kg", g["maxPayload"].as_f64().unwrap_or(0.0) / 1000.0)],
            _ => Vec::new(),
        },
    }
}

fn fields(t: &str) -> &'static [(&'static str, &'static str)] {
    match t {
        "body" => &[("mount", "Lens mount"), ("sensor", "Sensor"), ("megapixels", "Resolution"), ("ibis", "In-body stabilization"), ("maxVideo", "Max video"), ("videoFormats", "Video formats"), ("rawFormat", "RAW photo format"), ("cardSlots", "Card slots"), ("battery", "Battery"), ("shoe", "Hot shoe"), ("weight", "Weight"), ("year", "Released")],
        "lens" => &[("mount", "Mount"), ("fType", "Nikon F type"), ("coverage", "Image circle"), ("focal", "Focal length"), ("aperture", "Max aperture"), ("stabilized", "Stabilization"), ("filterThread", "Filter thread"), ("weight", "Weight")],
        _ => &[("category", "Type"), ("fromMount", "Lens side"), ("toMount", "Camera side"), ("batteryModel", "Battery model"), ("cardType", "Card type"), ("speedNote", "Speed"), ("threadSize", "Thread size"), ("shoe", "Shoe system"), ("connection", "Connection"), ("maxPayload", "Max payload"), ("weight", "Weight")],
    }
}

fn spec_text(k: &str, v: &Value) -> String {
    if v.is_null() || v == "" {
        return String::new();
    }
    match k {
        "megapixels" => format!("{} MP", num_text(v)),
        "ibis" | "stabilized" => if v.as_bool().unwrap_or(false) { "Yes" } else { "No" }.into(),
        "videoFormats" => v.as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default(),
        "cardSlots" => v.as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" + ")).unwrap_or_default(),
        "rawFormat" => format!(".{}", s_val(v)),
        "weight" => format!("{} g", num_text(v)),
        "filterThread" | "threadSize" => format!("{} mm", num_text(v)),
        "maxPayload" => format!("{:.1} kg", v.as_f64().unwrap_or(0.0) / 1000.0),
        _ => num_text(v),
    }
}

fn short_date(d: &str) -> String {
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let p: Vec<&str> = d.split('-').collect();
    match (p.get(1).and_then(|m| m.parse::<usize>().ok()), p.get(2).and_then(|x| x.parse::<u32>().ok())) {
        (Some(m), Some(day)) if (1..=12).contains(&m) => format!("{} {day}", M[m - 1]),
        _ => d.into(),
    }
}

fn level_colour(l: Level) -> Color32 {
    match l {
        Level::Ok => OK,
        Level::Info => INFO,
        Level::Warn => WARN,
        Level::Bad => BAD,
    }
}

fn sym(l: Level) -> &'static str {
    match l {
        Level::Ok => "✓",
        Level::Info => "i",
        Level::Warn => "!",
        Level::Bad => "✕",
    }
}

fn short(l: Level) -> &'static str {
    match l {
        Level::Ok => "Works",
        Level::Info => "Notes",
        Level::Warn => "Caution",
        Level::Bad => "Problem",
    }
}

fn status(ui: &mut Ui, l: Level, text: &str) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(format!("{} {text}", sym(l))).color(level_colour(l))).extend())
}

fn counts(ui: &mut Ui, r: &Report) {
    ui.horizontal(|ui| {
        for (l, n) in [(Level::Bad, r.counts.bad), (Level::Warn, r.counts.warn), (Level::Ok, r.counts.ok)] {
            if n > 0 {
                ui.label(RichText::new(format!("{} {n}", sym(l))).size(12.0).color(level_colour(l)));
            }
        }
    });
}

fn boxed(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)).corner_radius(egui::CornerRadius::same(R3)).inner_margin(16).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
}

fn text(ui: &mut Ui, g: &mut Value, k: &str, label: &str, hint: &str) {
    ui.label(widgets::dim(label));
    let mut t = s(g, k).to_string();
    if ui.add(egui::TextEdit::singleline(&mut t).hint_text(hint).desired_width(300.0)).changed() {
        g[k] = json!(t);
    }
    ui.end_row();
}

fn number(ui: &mut Ui, g: &mut Value, k: &str, label: &str) {
    ui.label(widgets::dim(label));
    let mut t = if g[k].is_null() { String::new() } else { num_text(&g[k]) };
    if ui.add(egui::TextEdit::singleline(&mut t).desired_width(120.0)).changed() {
        g[k] = t.trim().parse::<f64>().map_or(Value::Null, |v| json!(v));
    }
    ui.end_row();
}

fn list(ui: &mut Ui, g: &mut Value, k: &str, label: &str, hint: &str) {
    ui.label(widgets::dim(label));
    let mut t = g[k].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_else(|| s(g, k).to_string());
    if ui.add(egui::TextEdit::singleline(&mut t).hint_text(hint).desired_width(300.0)).changed() {
        g[k] = json!(t.split(',').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>());
    }
    ui.end_row();
}

fn pick(ui: &mut Ui, g: &mut Value, k: &str, label: &str, opts: &[&str]) {
    ui.label(widgets::dim(label));
    let mut v = s(g, k).to_string();
    crate::widgets::Dd::from_id_salt(("gf", k)).width(200.0).selected_text(v.clone()).show_ui(ui, |ui| {
        for o in opts {
            ui.selectable_value(&mut v, o.to_string(), *o);
        }
    });
    if v != s(g, k) {
        g[k] = json!(v);
    }
    ui.end_row();
}

fn flag(ui: &mut Ui, g: &mut Value, k: &str, label: &str) {
    ui.label("");
    let mut on = g[k].as_bool().unwrap_or(false);
    if crate::widgets::check(ui, &mut on, label).changed() {
        g[k] = json!(on);
    }
    ui.end_row();
}
