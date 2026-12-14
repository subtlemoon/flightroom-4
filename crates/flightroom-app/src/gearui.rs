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

impl Page {
    /// As kept in settings.json ("mine", "catalog", "news", "group:<id>", "kit:<group>:<kit>").
    pub fn key(&self) -> String {
        match self {
            Page::Mine => "mine".into(),
            Page::Catalog => "catalog".into(),
            Page::News => "news".into(),
            Page::Group(g) => format!("group:{g}"),
            Page::Kit(g, k) => format!("kit:{g}:{k}"),
        }
    }

    pub fn from_key(s: &str) -> Option<Page> {
        Some(match s {
            "mine" => Page::Mine,
            "catalog" => Page::Catalog,
            "news" => Page::News,
            _ => {
                if let Some(g) = s.strip_prefix("group:") {
                    Page::Group(g.into())
                } else {
                    let (g, k) = s.strip_prefix("kit:")?.split_once(':')?;
                    Page::Kit(g.into(), k.into())
                }
            }
        })
    }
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

    /// 3.x useGearFilter's bar: the search box (filling the row), the type switch, the brand menu.
    fn bar(&mut self, ui: &mut Ui, items: &[&Value], id: &str) {
        let mut brands: Vec<&str> = items.iter().filter_map(|g| g["brand"].as_str()).collect();
        brands.sort_unstable_by_key(|b| b.to_lowercase());
        brands.dedup();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                crate::widgets::Dd::from_id_salt(("gear-brand", id.to_string()))
                    .selected_text(if self.brand.is_empty() { "All brands" } else { &self.brand })
                    .height(420.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.brand, String::new(), "All brands");
                        for b in brands {
                            ui.selectable_value(&mut self.brand, b.to_string(), b);
                        }
                    });
                widgets::segmented(ui, &mut self.typ, &[("all", "All"), ("body", "Bodies"), ("lens", "Lenses"), ("accessory", "Accessories")]);
                let w = ui.available_width();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    widgets::search(ui, &mut self.q, "Search gear, mounts, focal lengths…", w);
                });
            });
        });
        ui.add_space(16.0 - ui.spacing().item_spacing.y);
    }
}

struct Picker {
    gid: String,
    kid: String,
    f: Filter,
    mine_only: bool,
}

enum Dlg {
    /// Name, colour.
    NewGroup(String, String),
    /// Group, name, colour.
    EditGroup(String, String, String),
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
                    self.dlg = Some(Dlg::NewGroup(String::new(), GROUP_COLORS[1].into()));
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
        self.dlg = Some(Dlg::NewGroup(String::new(), GROUP_COLORS[1].into()));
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
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 0.0, BG);
        // 3.x .view: 32 px in, 64 px under, at most 1440 wide, centred.
        ui.scope_builder(egui::UiBuilder::new().max_rect(full), |ui| {
            egui::ScrollArea::vertical().id_salt("gear-page").auto_shrink([false, false]).show(ui, |ui| {
                let w = (ui.available_width() - 64.0).min(1440.0);
                let x0 = (ui.available_width() - w) / 2.0;
                ui.horizontal(|ui| {
                    ui.add_space(x0);
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        ui.add_space(32.0);
                        match self.page.clone() {
                            Page::Mine => self.mine(ui),
                            Page::Catalog => self.catalog(ui),
                            Page::News => self.news(ui),
                            Page::Group(gid) => self.group(ui, &gid),
                            Page::Kit(gid, kid) => self.kit(ui, &gid, &kid),
                        }
                        ui.add_space(64.0);
                    });
                });
            });
        });
        if let Page::Group(gid) = self.page.clone() {
            self.floating_delete(ui, full, &gid);
        }
        self.detail_drawer(&ctx);
        self.picker_ui(&ctx);
        self.form_ui(&ctx);
        self.dlg_ui(&ctx);
    }

    /// 3.x .view-head: the eyebrow (with a group's dot), the title, a grey line, and the buttons at the right.
    fn head(ui: &mut Ui, dot: Option<Color32>, eyebrow: &str, title: &str, sub: &str, buttons: impl FnOnce(&mut Ui)) {
        // Text column first; the buttons are then centred on its height (3.x: align-items center).
        let top = ui.cursor().min;
        let full_w = ui.available_width();
        let col = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let (r, _) = ui.allocate_exact_size(egui::vec2(full_w * 0.6, 18.0), Sense::hover());
            let mut x = r.left();
            if let Some(c) = dot {
                ui.painter().circle_filled(egui::pos2(x + 4.0, r.center().y), 4.0, c);
                x += 16.0;
            }
            ui.painter().text(egui::pos2(x, r.center().y), egui::Align2::LEFT_CENTER, eyebrow, egui::FontId::proportional(13.0), MUTED);
            let (r, _) = ui.allocate_exact_size(egui::vec2(full_w * 0.6, 30.0), Sense::hover());
            ui.painter().text(egui::pos2(r.left(), r.center().y), egui::Align2::LEFT_CENTER, title, semibold(24.0), TEXT);
            if !sub.is_empty() {
                let (r, _) = ui.allocate_exact_size(egui::vec2(full_w * 0.6, 20.0), Sense::hover());
                ui.painter().text(egui::pos2(r.left(), r.center().y), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(14.0), MUTED);
            }
        });
        let bottom = col.response.rect.bottom();
        let rect = egui::Rect::from_min_max(egui::pos2(top.x + full_w * 0.4, top.y), egui::pos2(top.x + full_w, bottom));
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            buttons(ui);
        });
        ui.set_min_height(0.0);
        ui.advance_cursor_after_rect(egui::Rect::from_min_max(top, egui::pos2(top.x + full_w, bottom)));
        ui.add_space(24.0 - ui.spacing().item_spacing.y);
    }

    fn mine(&mut self, ui: &mut Ui) {
        let mine: Vec<Value> = self.g.all.iter().filter(|g| self.g.is_owned(s(g, "id"))).cloned().collect();
        let c = |t: &str| mine.iter().filter(|g| g["type"] == t).count();
        let (b, l, a) = (c("body"), c("lens"), c("accessory"));
        let mut go_cat = false;
        let mut custom = false;
        Self::head(ui, None, "Gear", "My Gear", &format!("{b} {} · {l} {} · {a} {}", pl(b, "body", "bodies"), pl(l, "lens", "lenses"), pl(a, "accessory", "accessories")), |ui| {
            go_cat = widgets::btn(ui, Some("plus"), "Add from catalog", widgets::Kind::Primary, false).clicked();
            custom = widgets::btn(ui, Some("edit"), "Add custom gear", widgets::Kind::Normal, false).clicked();
        });
        if mine.is_empty() {
            Self::hero(ui, "bag", "Your bag is empty", "Add the cameras, lenses and accessories you own. Each one shows its full specs, and presets check how they work together.", |ui| {
                ui.horizontal(|ui| {
                    let w = 160.0 + 190.0 + 8.0;
                    ui.add_space((ui.available_width() - w).max(0.0) / 2.0);
                    if widgets::btn(ui, None, "Browse the catalog", widgets::Kind::Primary, false).clicked() {
                        go_cat = true;
                    }
                    if widgets::button(ui, "Add something not listed").clicked() {
                        custom = true;
                    }
                });
            });
        } else {
            let refs: Vec<&Value> = mine.iter().collect();
            self.f.bar(ui, &refs, "mine");
            let shown: Vec<Value> = mine.iter().filter(|g| self.f.keep(g)).cloned().collect();
            self.grid(ui, &shown, false);
        }
        if go_cat {
            self.go(Page::Catalog);
        }
        if custom {
            self.form = Some((new_item(), true));
        }
    }

    /// 3.x .hero-empty: a big icon in a tile, a title, a grey line, then the buttons.
    fn hero(ui: &mut Ui, icon: &str, title: &str, text: &str, buttons: impl FnOnce(&mut Ui)) {
        ui.add_space(84.0);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            let (r, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), Sense::hover());
            widgets::icon_tile(ui, r, icon, 40.0, 16);
            ui.add_space(4.0);
            ui.label(RichText::new(title).font(semibold(18.0)).color(TEXT));
            ui.scope(|ui| {
                ui.set_max_width(480.0);
                ui.label(RichText::new(text).color(MUTED));
            });
            buttons(ui);
        });
    }

    fn catalog(&mut self, ui: &mut Ui) {
        let mut custom = false;
        Self::head(ui, None, "Gear", "Gear catalog", &format!("{} items. Click one for full specs, or add it to My Gear.", self.g.all.len()), |ui| {
            custom = widgets::btn(ui, Some("plus"), "Add custom gear", widgets::Kind::Primary, false).clicked();
        });
        if custom {
            self.form = Some((new_item(), true));
        }
        let all = self.g.all.clone();
        let refs: Vec<&Value> = all.iter().collect();
        self.f.bar(ui, &refs, "cat");
        let shown: Vec<Value> = all.into_iter().filter(|g| self.f.keep(g)).collect();
        self.grid(ui, &shown, true);
    }

    /// 3.x .gear-grid: as many 288 px (or wider) columns as fit, 12 px apart.
    fn grid(&mut self, ui: &mut Ui, items: &[Value], own_button: bool) {
        let gap = 12.0;
        let full = ui.available_width();
        let cols = ((full + gap) / (288.0 + gap)).floor().max(1.0) as usize;
        let w = (full - gap * (cols - 1) as f32) / cols as f32;
        for row in items.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for g in row {
                    self.card(ui, g, w, own_button, false, None);
                }
            });
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
        if items.is_empty() {
            ui.label(RichText::new("Nothing matches.").color(MUTED));
        }
    }

    /// A gear card (3.x GearCard). `own_button`: the catalog's + / ✓; `compact`: a kit's
    /// smaller card; `remove`: a kit's × (answers true in the second value when pressed).
    fn card(&mut self, ui: &mut Ui, g: &Value, w: f32, own_button: bool, compact: bool, remove: Option<&str>) -> (egui::Response, bool) {
        let id = s(g, "id").to_string();
        let owned = self.g.is_owned(&id);
        let h = if compact { 50.0 } else { 78.0 };
        let (rect, r) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
        let hot = r.hovered();
        ui.painter().rect(rect, egui::CornerRadius::same(R3), if hot { widgets::PANEL2 } else { widgets::PANEL }, Stroke::new(1.0, if hot { LINE2 } else { LINE }), egui::StrokeKind::Inside);
        let (pad, isz) = if compact { (12.0, 32.0) } else { (16.0, 40.0) };
        let tile = egui::Rect::from_min_size(egui::pos2(rect.left() + pad, rect.center().y - isz / 2.0), egui::vec2(isz, isz));
        widgets::icon_tile(ui, tile, type_icon(g), if compact { 16.0 } else { 20.0 }, if compact { R } else { R2 });
        let x = tile.right() + 12.0;
        let action = own_button || remove.is_some();
        let tw = rect.right() - x - pad - if action { 44.0 } else { 0.0 };
        let brand = format!("{} · {}", s(g, "brand"), type_label(g));
        let custom = g["builtIn"] == false;
        let lines_h = if compact { 16.0 + 20.0 } else { 16.0 + 20.0 + 4.0 + 16.0 };
        let mut y = rect.center().y - lines_h / 2.0;
        let bg = widgets::ellipsize(ui, &brand, egui::FontId::proportional(12.0), MUTED, tw);
        let bw = bg.size().x;
        ui.painter().galley(egui::pos2(x, y), bg, MUTED);
        if custom {
            ui.painter().text(egui::pos2(x + bw + 8.0, y), egui::Align2::LEFT_TOP, "Custom", egui::FontId::proportional(12.0), TEXT2);
        }
        y += 16.0;
        let mg = widgets::ellipsize(ui, s(g, "model"), semibold(14.0), TEXT, tw);
        ui.painter().galley(egui::pos2(x, y), mg, TEXT);
        y += 24.0;
        if !compact {
            let sg = widgets::ellipsize(ui, &key_specs(g).join("  ·  "), egui::FontId::proportional(12.0), MUTED, tw);
            ui.painter().galley(egui::pos2(x, y), sg, MUTED);
        }
        let mut acted = false;
        let mut removed = false;
        if action {
            let b = egui::Rect::from_center_size(egui::pos2(rect.right() - pad - 16.0, rect.center().y), egui::vec2(32.0, 32.0));
            let (icon, tip) = if let Some(t) = remove {
                ("x", t.to_string())
            } else if owned {
                ("check", "In My Gear (click to remove)".to_string())
            } else {
                ("plus", "Add to My Gear".to_string())
            };
            let br = ui.interact(b, ui.scope_id().with(("act", &id, compact)), Sense::click()).on_hover_text(tip);
            let p = ui.painter();
            if br.hovered() || (remove.is_none() && owned) {
                p.rect_filled(b, egui::CornerRadius::same(R2), widgets::PANEL2);
            }
            if remove.is_none() {
                p.rect_stroke(b, egui::CornerRadius::same(R2), Stroke::new(1.0, LINE2), egui::StrokeKind::Inside);
            }
            let c = if remove.is_none() && owned { OK } else if br.hovered() { TEXT } else { MUTED };
            crate::theme::icon(icon, 16.0, c).paint_at(ui, egui::Rect::from_center_size(b.center(), egui::vec2(16.0, 16.0)));
            if br.clicked() {
                acted = true;
                if remove.is_some() {
                    removed = true;
                } else {
                    self.g.toggle_owned(&id);
                }
            }
        }
        if r.clicked() && !acted {
            self.open_detail(&id);
        }
        let name = format!("{} {}", s(g, "brand"), s(g, "model"));
        widgets::context_menu(&r, |ui| {
            widgets::menu_head(ui, &name);
            if widgets::Item::new("Show details").icon("search").show(ui) {
                self.open_detail(&id);
            }
            if widgets::Item::new(if owned { "Remove from My Gear" } else { "Add to My Gear" }).icon(if owned { "x" } else { "plus" }).show(ui) {
                self.g.toggle_owned(&id);
            }
            widgets::menu_sep(ui);
            if widgets::Item::new("Copy name").icon("copy").show(ui) {
                ui.ctx().copy_text(name.clone());
            }
        });
        (r, removed)
    }

    pub fn open_detail(&mut self, id: &str) {
        self.detail = Some(id.to_string());
        self.fw = self.g.item(id).map(|g| s(g, "firmware").to_string()).unwrap_or_default();
    }

    /// 3.x GearDetail: a 460 px drawer from the right over a dimmed window.
    fn detail_drawer(&mut self, ctx: &egui::Context) {
        if self.detail.is_none() {
            return;
        }
        let screen = ctx.content_rect();
        let area = egui::Rect::from_min_max(egui::pos2(screen.left(), screen.top() + 32.0), screen.max);
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.form.is_none() && self.dlg.is_none();
        egui::Area::new(egui::Id::new("gear-drawer"))
            .order(egui::Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                let (r, back) = ui.allocate_exact_size(area.size(), Sense::click());
                ui.painter().rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(12, 12, 12, 168));
                let w = 460.0f32.min(r.width());
                let d = egui::Rect::from_min_max(egui::pos2(r.right() - w, r.top()), r.max);
                ui.painter().rect_filled(d, 0.0, BG2);
                ui.painter().vline(d.left(), d.y_range(), Stroke::new(1.0, LINE2));
                let inside = ui.interact(d, egui::Id::new("gear-drawer-body"), Sense::click());
                if back.clicked() && !inside.hovered() && back.interact_pointer_pos().is_some_and(|p| !d.contains(p)) {
                    close = true;
                }
                ui.scope_builder(egui::UiBuilder::new().max_rect(d), |ui| {
                    egui::ScrollArea::vertical().id_salt("gear-detail").auto_shrink([false, false]).show(ui, |ui| {
                        egui::Frame::new().inner_margin(24).show(ui, |ui| {
                            ui.set_width(w - 48.0);
                            ui.spacing_mut().item_spacing.y = 16.0;
                            if self.detail_ui(ui) {
                                close = true;
                            }
                        });
                    });
                });
            });
        if close {
            self.detail = None;
        }
    }

    /// The drawer's contents; true when its × was pressed.
    fn detail_ui(&mut self, ui: &mut Ui) -> bool {
        let Some(id) = self.detail.clone() else { return false };
        let Some(g) = self.g.item(&id).cloned() else {
            return true;
        };
        let owned = self.g.is_owned(&id);
        let mut close = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let (t, _) = ui.allocate_exact_size(egui::vec2(56.0, 56.0), Sense::hover());
            widgets::icon_tile(ui, t, type_icon(&g), 24.0, R3);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(8.0);
                ui.label(RichText::new(format!("{} · {}", s(&g, "brand"), type_label(&g))).size(12.0).color(MUTED));
                ui.add(egui::Label::new(RichText::new(s(&g, "model")).font(semibold(18.0)).color(TEXT)).wrap());
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::icon_btn(ui, "x", "Close", false, 32.0, 18.0).clicked() {
                    close = true;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            let r = if owned { widgets::btn(ui, Some("check"), "In My Gear", widgets::Kind::Normal, false) } else { widgets::btn(ui, Some("plus"), "Add to My Gear", widgets::Kind::Primary, false) };
            if r.clicked() {
                self.g.toggle_owned(&id);
            }
            if widgets::btn(ui, Some("edit"), "Edit", widgets::Kind::Normal, false).clicked() {
                self.form = Some((g.clone(), false));
            }
            if self.g.has_override(&id) && widgets::btn(ui, None, "Reset specs", widgets::Kind::Ghost, false).clicked() {
                self.g.reset_item(&id);
            }
            if g["builtIn"] == false && widgets::btn(ui, Some("trash"), "Delete", widgets::Kind::Danger, false).clicked() {
                self.g.delete_item(&id);
                close = true;
            }
        });
        if g["type"] == "body" {
            egui::Frame::new().fill(widgets::PANEL).stroke(Stroke::new(1.0, LINE)).corner_radius(egui::CornerRadius::same(R3)).inner_margin(16).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(RichText::new("Your firmware version").font(semibold(14.0)).color(TEXT));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let changed = self.fw.trim() != s(&g, "firmware");
                    let save_w = 62.0;
                    let iw = ui.available_width() - save_w - 8.0;
                    widgets::input(ui, &mut self.fw, "e.g. 3.10", iw);
                    if widgets::button(ui, "Save").clicked() && changed {
                        self.g.set_firmware(&id, self.fw.trim());
                    }
                });
                for f in g["firmwareFeatures"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(RichText::new("  •  ").size(13.0).color(TEXT2));
                        ui.label(RichText::new(s(f, "feature")).font(semibold(13.0)).color(TEXT2));
                        ui.label(RichText::new(format!(" needs firmware {}+", s(f, "minFirmware"))).size(13.0).color(TEXT2));
                    });
                }
                ui.label(widgets::small("Used to check firmware-dependent features. Find it in the camera's setup menu."));
            });
        }
        // .spec-table: a label column (42%), the value, a rule under each row.
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let w = ui.available_width();
            let mut rows: Vec<(String, String)> = fields(s(&g, "type")).iter().filter_map(|(k, label)| {
                let t = spec_text(k, &g[*k]);
                (!t.is_empty()).then(|| (label.to_string(), t))
            }).collect();
            for b in g["batteryAlso"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                rows.push(("Also takes".into(), format!("{}: {}", s(b, "model"), s(b, "note"))));
            }
            for (label, value) in rows {
                let lw = w * 0.42;
                let vg = ui.painter().layout(value, egui::FontId::proportional(14.0), TEXT, w - lw);
                let h = vg.size().y + 16.0;
                let (r, _) = ui.allocate_exact_size(egui::vec2(w, h), Sense::hover());
                ui.painter().text(egui::pos2(r.left(), r.top() + 8.0), egui::Align2::LEFT_TOP, label, egui::FontId::proportional(14.0), MUTED);
                ui.painter().galley(egui::pos2(r.left() + lw, r.top() + 8.0), vg, TEXT);
                ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, LINE));
            }
        });
        if !s(&g, "notes").is_empty() {
            egui::Frame::new().fill(widgets::PANEL2).corner_radius(egui::CornerRadius::same(R2)).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(s(&g, "notes")).color(TEXT2));
            });
        }
        let used = self.g.used_in(&id);
        if !used.is_empty() {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(RichText::new("Used in presets").size(13.0).color(TEXT2));
                ui.add_space(6.0);
                for u in used {
                    ui.label(RichText::new(format!("  •  {}", u.replacen(": ", " › ", 1))).color(TEXT));
                }
            });
        }
        if g["builtIn"] == true {
            ui.label(widgets::small("Specs are approximate starter data. Edit them if anything differs from your gear."));
        }
        close
    }

    fn news(&mut self, ui: &mut Ui) {
        self.g.mark_news_seen();
        let mut months: Vec<Value> = self.g.news["months"].as_array().cloned().unwrap_or_default();
        months.sort_by(|a, b| s(b, "id").cmp(s(a, "id")));
        let Some(first) = months.first() else {
            Self::hero(ui, "news", "No news yet", "The first monthly summary will appear here.", |_| {});
            return;
        };
        let mid = self.month.clone().unwrap_or_else(|| s(first, "id").to_string());
        let month = months.iter().find(|m| s(m, "id") == mid).unwrap_or(first).clone();
        let items: Vec<Value> = month["items"].as_array().cloned().unwrap_or_default();
        let mut pick = None;
        Self::head(ui, None, "Monthly news", s(&month, "title"), &format!("{} announcements", items.len()), |ui| {
            if months.len() > 1 {
                let opts: Vec<(String, String)> = months.iter().take(6).map(|m| {
                    let t = s(m, "title").split(' ').next().unwrap_or("");
                    (s(m, "id").to_string(), format!("{} {}", t.chars().take(3).collect::<String>(), s(m, "id").get(2..4).unwrap_or("")))
                }).collect();
                let mut cur = s(&month, "id").to_string();
                let o: Vec<(String, &str)> = opts.iter().map(|(k, l)| (k.clone(), l.as_str())).collect();
                if widgets::segmented(ui, &mut cur, &o) {
                    pick = Some(cur);
                }
            }
        });
        if let Some(m) = pick {
            self.month = Some(m);
        }
        widgets::card(ui, |ui| {
            ui.label(RichText::new("Month in review").size(13.0).color(TEXT2));
            ui.add_space(12.0);
            ui.scope(|ui| {
                ui.set_max_width(680.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut job = egui::text::LayoutJob::single_section(s(&month, "summary").to_string(), egui::TextFormat { font_id: egui::FontId::proportional(15.0), color: TEXT2, line_height: Some(24.75), ..Default::default() });
                job.wrap.max_width = 680.0f32.min(ui.available_width());
                ui.label(job);
            });
            if !s(&month, "forYou").is_empty() {
                ui.add_space(16.0);
                egui::Frame::new().fill(widgets::PANEL2).stroke(Stroke::new(1.0, LINE)).corner_radius(egui::CornerRadius::same(R2)).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(RichText::new("For your kit").size(12.0).color(MUTED));
                    ui.label(RichText::new(s(&month, "forYou")).color(TEXT));
                });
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
            ui.add_space(8.0);
            ui.label(RichText::new(label).size(13.0).color(TEXT2));
            ui.add_space(4.0);
            let gap = 16.0;
            let full = ui.available_width();
            let cols = ((full + gap) / (320.0 + gap)).floor().max(1.0) as usize;
            let w = (full - gap * (cols - 1) as f32) / cols as f32;
            for row in list.chunks(cols) {
                // Cards in a row share the tallest one's height (CSS grid rows).
                let hid = ui.make_persistent_id(("news-row", s(row[0], "name")));
                let prev: f32 = ui.data(|d| d.get_temp(hid)).unwrap_or(0.0);
                let mut tallest: f32 = 0.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for it in row {
                        // Measured by its content alone, so the shared height can't feed itself.
                        egui::Frame::new().fill(widgets::PANEL).stroke(Stroke::new(1.0, LINE)).corner_radius(egui::CornerRadius::same(R3)).inner_margin(egui::Margin::symmetric(20, 16)).show(ui, |ui| {
                            ui.set_width(w - 40.0);
                            ui.set_min_height(prev);
                            let inner = ui.vertical(|ui| {
                                ui.set_width(w - 40.0);
                                self.news_card(ui, it);
                            });
                            tallest = tallest.max(inner.response.rect.height());
                        });
                    }
                });
                if (tallest - prev).abs() > 0.5 {
                    ui.data_mut(|d| d.insert_temp(hid, tallest));
                    ui.ctx().request_repaint();
                }
                ui.add_space(gap);
            }
        }
        ui.add_space(8.0);
        ui.label(widgets::small("Summaries are written from manufacturer announcements and photo news sites. Check the source before buying."));
    }

    fn news_card(&mut self, ui: &mut Ui, it: &Value) {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(s(it, "brand")).size(12.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(short_date(s(it, "date"))).size(12.0).color(MUTED)));
        });
        ui.add(egui::Label::new(RichText::new(s(it, "name")).font(semibold(16.0)).color(TEXT)).wrap());
        let hl = it["highlights"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        if !hl.is_empty() {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for h in hl {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_sized([20.0, 18.0], egui::Label::new(RichText::new("•").size(13.0).color(TEXT2)));
                        ui.add(egui::Label::new(RichText::new(h.as_str().unwrap_or("")).size(13.0).color(TEXT2)).wrap());
                    });
                }
            });
        }
        let meta: Vec<(&str, &str)> = [("Price", s(it, "price")), ("Available", s(it, "availability"))].into_iter().filter(|(_, v)| !v.is_empty()).collect();
        if !meta.is_empty() {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (k, v) in meta {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let (r, _) = ui.allocate_exact_size(egui::vec2(68.0, 18.0), Sense::hover());
                        ui.painter().text(egui::pos2(r.left(), r.center().y), egui::Align2::LEFT_CENTER, k, egui::FontId::proportional(13.0), MUTED);
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(RichText::new(v).size(13.0).color(TEXT)).wrap());
                        });
                    });
                }
            });
        }
        if !s(it, "note").is_empty() {
            ui.label(widgets::small(s(it, "note")));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let gid = s(it, "catalogId");
            if !gid.is_empty() && self.g.item(gid).is_some() {
                if widgets::button_sm(ui, "View specs").clicked() {
                    self.open_detail(gid);
                }
                let owned = self.g.is_owned(gid);
                if widgets::btn(ui, Some(if owned { "check" } else { "plus" }), if owned { "Owned" } else { "Add to My Gear" }, widgets::Kind::Normal, true).clicked() {
                    self.g.toggle_owned(gid);
                }
            }
            let src = s(it, "source");
            if src.starts_with("https://") && widgets::btn(ui, None, "Source ↗", widgets::Kind::Ghost, true).clicked() {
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
        let mut new_kit = false;
        let mut edit = false;
        Self::head(ui, Some(hex(s(&group, "color"))), "Group", s(&group, "name"), &format!("{} preset{}", kits.len(), if kits.len() == 1 { "" } else { "s" }), |ui| {
            new_kit = widgets::btn(ui, Some("plus"), "New preset", widgets::Kind::Primary, false).clicked();
            edit = widgets::btn(ui, Some("edit"), "Edit group", widgets::Kind::Normal, false).clicked();
        });
        if new_kit {
            self.dlg = Some(Dlg::NewKit(gid.into(), String::new()));
        }
        if edit {
            self.dlg = Some(Dlg::EditGroup(gid.into(), s(&group, "name").into(), s(&group, "color").into()));
        }
        // 3.x .preset-grid: 300 px (or wider) columns, 16 px apart; the last card adds one.
        let apps = self.g.apps();
        let gap = 16.0;
        let full = ui.available_width();
        let cols = ((full + gap) / (300.0 + gap)).floor().max(1.0) as usize;
        let w = (full - gap * (cols - 1) as f32) / cols as f32;
        let n = kits.len() + 1;
        let hid = ui.make_persistent_id(("kit-rows", gid));
        let heights: Vec<f32> = ui.data(|d| d.get_temp(hid)).unwrap_or_default();
        let mut new_heights = Vec::new();
        for (ri, start) in (0..n).step_by(cols).enumerate() {
            let row_h = heights.get(ri).copied().unwrap_or(168.0).max(168.0);
            let mut tallest: f32 = 0.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for i in start..(start + cols).min(n) {
                    if i == kits.len() {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(w, row_h), Sense::click());
                        let c = if resp.hovered() { TEXT } else { MUTED };
                        ui.painter().extend(egui::Shape::dashed_line(&rect_path(r.shrink(0.5)), Stroke::new(1.0, LINE), 4.0, 3.0));
                        crate::theme::icon("plus", 28.0, c).paint_at(ui, egui::Rect::from_center_size(r.center() - egui::vec2(0.0, 14.0), egui::vec2(28.0, 28.0)));
                        ui.painter().text(r.center() + egui::vec2(0.0, 20.0), egui::Align2::CENTER_CENTER, "New preset", egui::FontId::proportional(14.0), c);
                        if resp.clicked() {
                            self.dlg = Some(Dlg::NewKit(gid.into(), String::new()));
                        }
                        tallest = tallest.max(168.0);
                        continue;
                    }
                    let k = &kits[i];
                    let (r, h) = self.kit_card(ui, k, w, row_h, &apps);
                    tallest = tallest.max(h);
                    let kid = s(k, "id").to_string();
                    if r.clicked() {
                        self.go(Page::Kit(gid.into(), kid.clone()));
                    }
                    let name = s(k, "name").to_string();
                    widgets::context_menu(&r, |ui| {
                        widgets::menu_head(ui, &name);
                        if widgets::Item::new("Open").icon("grid").show(ui) {
                            self.go(Page::Kit(gid.into(), kid.clone()));
                        }
                        if widgets::Item::new("Duplicate").icon("copy").show(ui) {
                            self.g.duplicate_kit(gid, &kid);
                        }
                        widgets::menu_sep(ui);
                        if widgets::Item::new("Delete preset…").icon("trash").danger().show(ui) {
                            self.dlg = Some(Dlg::DeleteKit(gid.into(), kid.clone()));
                        }
                    });
                }
            });
            new_heights.push(tallest);
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
        if new_heights != heights {
            ui.data_mut(|d| d.insert_temp(hid, new_heights));
            ui.ctx().request_repaint();
        }
    }

    /// 3.x .floating-delete: "Delete group" at the bottom right of the page.
    fn floating_delete(&mut self, ui: &mut Ui, page: egui::Rect, gid: &str) {
        let label = "Delete group";
        let g = ui.painter().layout_no_wrap(label.into(), egui::FontId::proportional(13.0), MUTED);
        let size = egui::vec2(12.0 + 14.0 + 8.0 + g.size().x + 12.0, 36.0);
        let r = egui::Rect::from_min_size(page.max - egui::vec2(24.0, 20.0) - size, size);
        let resp = ui.interact(r, ui.scope_id().with("floating-delete"), Sense::click());
        let c = if resp.hovered() { Color32::from_rgb(0xf0, 0xa3, 0xab) } else { MUTED };
        let p = ui.painter();
        p.rect(r, egui::CornerRadius::same(R2), RAISED, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
        crate::theme::icon("trash", 14.0, c).paint_at(ui, egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 7.0), egui::vec2(14.0, 14.0)));
        p.text(egui::pos2(r.left() + 34.0, r.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), c);
        if resp.clicked() {
            self.dlg = Some(Dlg::DeleteGroup(gid.into()));
        }
    }

    fn report_for(&self, kit: &Value, apps: &[String]) -> Report {
        let resolved: Vec<String> = kit["resolved"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        compat::apply_resolved(compat::check_kit(kit, &self.g.all, Some(apps)), &resolved)
    }

    /// 3.x PresetCard: name and its status, the note, the gear as pills, the counts. Answers its height.
    fn kit_card(&mut self, ui: &mut Ui, kit: &Value, w: f32, min_h: f32, apps: &[String]) -> (egui::Response, f32) {
        let r = self.report_for(kit, apps);
        let items: Vec<String> = ["bodyIds", "lensIds"].iter().flat_map(|k| kit[*k].as_array().cloned().unwrap_or_default()).filter_map(|id| self.g.item(id.as_str()?).map(|g| s(g, "model").to_string())).collect();
        let accs = kit["accessoryIds"].as_array().map_or(0, Vec::len);
        let id = ui.make_persistent_id(("kit-card", s(kit, "id")));
        let hot = ui.ctx().read_response(id).is_some_and(|r| r.hovered());
        let mut natural = 0.0;
        let resp = egui::Frame::new()
            .fill(if hot { widgets::PANEL2 } else { widgets::PANEL })
            .stroke(Stroke::new(1.0, if hot { LINE2 } else { LINE }))
            .corner_radius(egui::CornerRadius::same(R3))
            .inner_margin(20)
            .show(ui, |ui| {
                ui.set_width(w - 40.0);
                ui.vertical(|ui| {
                    ui.set_width(w - 40.0);
                    ui.set_min_height(min_h - 40.0);
                    // Measured by its content alone, so the row's shared height can't feed itself.
                    natural = ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 12.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(s(kit, "name")).font(semibold(16.0)).color(TEXT));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| status(ui, r.overall, short(r.overall), true));
                    });
                    if !s(kit, "notes").is_empty() {
                        ui.add(egui::Label::new(RichText::new(s(kit, "notes")).color(MUTED)).wrap());
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                        ui.spacing_mut().interact_size.y = 19.0;
                        for m in items.iter().take(5) {
                            pill(ui, m, TEXT2);
                        }
                        if items.len() > 5 {
                            pill(ui, &format!("+{}", items.len() - 5), MUTED);
                        }
                        if accs > 0 {
                            pill(ui, &format!("{accs} accessories"), MUTED);
                        }
                    });
                    counts(ui, &r);
                    }).response.rect.height();
                });
            });
        let rect = resp.response.rect;
        (ui.interact(rect, id, Sense::click()), natural + 40.0)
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
        // The head: back, the group, the name and note (edited in place), Duplicate and Delete.
        let mut name = s(&kit, "name").to_string();
        let mut notes = s(&kit, "notes").to_string();
        let mut edited = false;
        let mut done = false;
        let top = ui.cursor().min;
        let full_w = ui.available_width();
        let btns = 120.0 + 100.0 + 12.0;
        let mut col_rect = egui::Rect::NOTHING;
        ui.horizontal_top(|ui| {
            ui.add_space(48.0);
            let col = ui.vertical(|ui| {
                ui.set_width(full_w - 48.0 - btns - 24.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), Sense::hover());
                ui.painter().circle_filled(egui::pos2(r.left() + 4.0, r.center().y), 4.0, hex(s(&group, "color")));
                ui.painter().text(egui::pos2(r.left() + 16.0, r.center().y), egui::Align2::LEFT_CENTER, s(&group, "name"), egui::FontId::proportional(13.0), MUTED);
                let w = ui.available_width();
                let a = ui.add(egui::TextEdit::singleline(&mut name).font(semibold(24.0)).text_color(TEXT).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).desired_width(w));
                if a.hovered() || a.has_focus() {
                    let y = a.rect.bottom() + 1.0;
                    ui.painter().extend(egui::Shape::dashed_line(&[egui::pos2(a.rect.left(), y), egui::pos2(a.rect.right(), y)], Stroke::new(1.0, LINE2), 3.0, 3.0));
                }
                ui.add_space(2.0);
                let b = ui.add(egui::TextEdit::singleline(&mut notes).hint_text(RichText::new("Add a note about this kit…").color(FAINT)).text_color(MUTED).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).desired_width(w));
                edited = a.changed() || b.changed();
                done = a.lost_focus() || b.lost_focus();
            });
            col_rect = col.response.rect;
        });
        let bottom = col_rect.bottom();
        let back = egui::Rect::from_center_size(egui::pos2(top.x + 16.0, (top.y + bottom) / 2.0), egui::vec2(32.0, 32.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(back), |ui| {
            if widgets::icon_btn(ui, "back", "Back to group", false, 32.0, 18.0).clicked() {
                self.go(Page::Group(gid.into()));
            }
        });
        let rr = egui::Rect::from_min_max(egui::pos2(top.x + full_w - btns - 12.0, top.y), egui::pos2(top.x + full_w, bottom));
        ui.scope_builder(egui::UiBuilder::new().max_rect(rr).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if widgets::btn(ui, Some("trash"), "Delete", widgets::Kind::Danger, false).clicked() {
                self.dlg = Some(Dlg::DeleteKit(gid.into(), kid.into()));
            }
            if widgets::btn(ui, Some("copy"), "Duplicate", widgets::Kind::Normal, false).clicked() {
                self.g.duplicate_kit(gid, kid);
            }
        });
        ui.advance_cursor_after_rect(egui::Rect::from_min_max(top, egui::pos2(top.x + full_w, bottom)));
        if edited {
            if let Some(k) = self.g.kit_mut(gid, kid) {
                k["name"] = json!(name);
                k["notes"] = json!(notes);
            }
        }
        if done {
            self.g.save();
        }
        ui.add_space(24.0 - ui.spacing().item_spacing.y);

        // The verdict (.verdict): tinted in the kit's level.
        let weight: f64 = bodies.iter().chain(&lenses).chain(&accs).filter_map(|id| self.g.item(id)).map(|g| g["weight"].as_f64().unwrap_or(0.0)).sum();
        let lc = level_colour(r.overall);
        egui::Frame::new()
            .fill(mix(lc, BG, 0.06))
            .stroke(Stroke::new(1.0, lc.gamma_multiply(0.2)))
            .corner_radius(egui::CornerRadius::same(R3))
            .inner_margin(egui::Margin::symmetric(20, 16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    let (b, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), Sense::hover());
                    ui.painter().rect_filled(b, egui::CornerRadius::same(R2), lc);
                    ui.painter().text(b.center(), egui::Align2::CENTER_CENTER, sym(r.overall), semibold(20.0), ACCENT_INK);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(compat::verdict(&r)).font(semibold(17.0)).color(TEXT));
                        let mut sub = format!("{} {} · {} {} · {} {}", bodies.len(), pl(bodies.len(), "body", "bodies"), lenses.len(), pl(lenses.len(), "lens", "lenses"), accs.len(), pl(accs.len(), "accessory", "accessories"));
                        if weight > 0.0 {
                            sub += &format!(" · {:.2} kg total", weight / 1000.0);
                        }
                        ui.label(RichText::new(sub).color(MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| counts(ui, &r));
                });
            });
        ui.add_space(24.0);

        // .preset-layout: the kit (up to 380 px) beside the report.
        let full = ui.available_width();
        let left = 380.0f32.min((full - 20.0) * 0.4).max(300.0f32.min(full));
        let right = (full - left - 20.0).max(0.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            ui.vertical(|ui| {
                ui.set_width(left);
                ui.spacing_mut().item_spacing.y = 16.0;
                for (title, list, typ) in [("Camera bodies", &bodies, "body"), ("Lenses", &lenses, "lens"), ("Accessories", &accs, "accessory")] {
                    egui::Frame::new().fill(widgets::PANEL).stroke(Stroke::new(1.0, LINE)).corner_radius(egui::CornerRadius::same(R3)).inner_margin(16).show(ui, |ui| {
                        ui.set_width(left - 32.0);
                        ui.spacing_mut().item_spacing.y = 8.0;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(title).size(14.0).color(TEXT));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if widgets::btn(ui, Some("plus"), "Add", widgets::Kind::Normal, true).clicked() {
                                    let mine = !self.g.owned().is_empty();
                                    self.picker = Some(Picker { gid: gid.into(), kid: kid.into(), f: Filter::new(typ), mine_only: mine });
                                }
                            });
                        });
                        ui.add_space(4.0);
                        if list.is_empty() {
                            ui.label(RichText::new("None yet.").size(12.0).color(MUTED));
                        }
                        for id in list {
                            let Some(g) = self.g.item(id).cloned() else { continue };
                            let (_, removed) = self.card(ui, &g, left - 32.0, false, true, Some(&format!("Remove {}", s(&g, "model"))));
                            if removed {
                                let k = list_key(&g);
                                if let Some(p) = self.g.kit_mut(gid, kid) {
                                    let v: Vec<Value> = p[k].as_array().cloned().unwrap_or_default().into_iter().filter(|x| x != id.as_str()).collect();
                                    p[k] = Value::Array(v);
                                }
                                self.g.save();
                            }
                        }
                    });
                }
            });
            ui.vertical(|ui| {
                ui.set_width(right);
                self.report_ui(ui, &r, &bodies, &lenses, gid, kid, &kit);
            });
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn report_ui(&mut self, ui: &mut Ui, r: &Report, bodies: &[String], lenses: &[String], gid: &str, kid: &str, kit: &Value) {
        if !bodies.is_empty() && !lenses.is_empty() {
            widgets::card(ui, |ui| {
                ui.label(RichText::new("Lens × body").size(13.0).color(TEXT));
                ui.add_space(12.0);
                // .matrix: a header row of bodies, then a row per lens; 12 px cells, rules between rows.
                let w = ui.available_width();
                let first = (w / (bodies.len() + 1) as f32).clamp(140.0, 260.0);
                let cw = ((w - first) / bodies.len() as f32).max(120.0);
                let cell = |ui: &mut Ui, cw: f32, h: f32, f: &mut dyn FnMut(&mut Ui)| {
                    ui.allocate_ui_with_layout(egui::vec2(cw, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_size(egui::vec2(cw, h));
                        ui.add_space(12.0);
                        f(ui);
                    });
                };
                egui::ScrollArea::horizontal().id_salt("matrix").show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let two = |ui: &mut Ui, a: &str, b: &str| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(a).size(13.0).color(TEXT));
                            ui.label(RichText::new(b).size(12.0).color(MUTED));
                        });
                    };
                    let row_top = ui.cursor().top();
                    ui.horizontal(|ui| {
                        cell(ui, first, 68.0, &mut |_| {});
                        for b in bodies {
                            let g = self.g.item(b).cloned().unwrap_or_default();
                            cell(ui, cw, 68.0, &mut |ui| two(ui, s(&g, "model"), s(&g, "mount")));
                        }
                    });
                    let _ = row_top;
                    for (i, l) in lenses.iter().enumerate() {
                        let Some(lg) = self.g.item(l).cloned() else { continue };
                        let top = ui.cursor().top();
                        if i > 0 {
                            ui.painter().hline(ui.min_rect().left()..=ui.min_rect().left() + first + cw * bodies.len() as f32, top, Stroke::new(1.0, LINE));
                        }
                        ui.horizontal(|ui| {
                            cell(ui, first, 68.0, &mut |ui| two(ui, s(&lg, "model"), s(&lg, "mount")));
                            for b in bodies {
                                let c = r.matrix.get(b).and_then(|row| row.get(l)).cloned();
                                cell(ui, cw, 68.0, &mut |ui| {
                                    if let Some(c) = &c {
                                        status(ui, c.level, &c.label, true).on_hover_text(c.notes.join(" "));
                                    }
                                });
                            }
                        });
                    }
                });
            });
        }
        let mut toggle = None;
        widgets::card(ui, |ui| {
            let issues = r.counts.warn + r.counts.bad;
            let mut opts: Vec<(&'static str, String)> = vec![("problems", format!("Issues ({issues})"))];
            if r.resolved_count > 0 {
                opts.push(("resolved", format!("Resolved ({})", r.resolved_count)));
            }
            opts.push(("all", format!("All checks ({})", r.checks.len())));
            let o: Vec<(&'static str, &str)> = opts.iter().map(|(k, l)| (*k, l.as_str())).collect();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Compatibility report").size(13.0).color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    widgets::seg_small(ui, &mut self.report, &o);
                });
            });
            let issue = |c: &compat::Check| c.level >= Level::Warn;
            let shown: Vec<&compat::Check> = r.checks.iter().filter(|c| match self.report {
                "all" => true,
                "resolved" => c.resolved,
                _ => issue(c) && !c.resolved,
            }).collect();
            if shown.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new(if r.checks.is_empty() {
                    "Add a camera body to start checking compatibility.".to_string()
                } else if self.report == "resolved" {
                    "Nothing marked as resolved.".into()
                } else if r.resolved_count > 0 {
                    format!("No open issues. {} marked as resolved.", r.resolved_count)
                } else {
                    "No issues. Everything in this kit works together.".into()
                }).color(MUTED));
            }
            for cat in ["Lens mount", "Firmware", "Editing apps", "Power", "Storage", "Filters", "Hot shoe", "Audio", "Support"] {
                let mut list: Vec<&&compat::Check> = shown.iter().filter(|c| c.category == cat).collect();
                if list.is_empty() {
                    continue;
                }
                list.sort_by(|a, b| b.level.cmp(&a.level));
                ui.add_space(16.0);
                ui.label(RichText::new(cat).font(semibold(12.0)).color(MUTED));
                ui.add_space(8.0);
                for c in list {
                    let lv = if c.resolved { Level::Ok } else { c.level };
                    let a = if c.resolved { 0.6 } else { 1.0 };
                    egui::Frame::new().fill(widgets::PANEL).stroke(Stroke::new(1.0, LINE)).corner_radius(egui::CornerRadius::same(R2)).inner_margin(12).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            ui.vertical(|ui| {
                                ui.add_space(2.0);
                                status(ui, lv, "", true);
                            });
                            let bw = if issue(c) { 110.0 } else { 0.0 };
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width() - bw);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.add(egui::Label::new(RichText::new(&c.title).font(semibold(14.0)).color(TEXT.gamma_multiply(a))).wrap());
                                if !c.detail.is_empty() {
                                    ui.add(egui::Label::new(RichText::new(&c.detail).size(13.0).color(MUTED.gamma_multiply(a))).wrap());
                                }
                            });
                            if issue(c) {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let b = if c.resolved {
                                        widgets::btn(ui, None, "Undo", widgets::Kind::Ghost, true).on_hover_text("Show this as an issue again")
                                    } else {
                                        widgets::btn(ui, Some("check"), "Resolved", widgets::Kind::Normal, true).on_hover_text("Hide this issue, e.g. you already have the adapter")
                                    };
                                    if b.clicked() {
                                        toggle = Some(c.key());
                                    }
                                });
                            }
                        });
                    });
                    ui.add_space(8.0 - ui.spacing().item_spacing.y);
                }
            }
        });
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
        // The editing apps the report checks against (3.x keeps this in Settings).
        widgets::card(ui, |ui| {
            ui.label(RichText::new("Editing apps checked").font(semibold(13.0)).color(TEXT2));
            ui.add_space(8.0);
            let mut apps = self.g.apps();
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(16.0, 8.0);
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
            });
            if changed {
                self.g.set_apps(apps);
            }
        });
    }

    /// 3.x GearPicker: "Add gear to preset", the filter bar, "Only show My Gear", compact cards with Add.
    fn picker_ui(&mut self, ctx: &egui::Context) {
        let Some(mut p) = self.picker.take() else { return };
        let mut add = None;
        let already: Vec<String> = self.g.groups().iter().find(|g| g["id"] == p.gid.as_str()).and_then(|g| g["presets"].as_array()?.iter().find(|k| k["id"] == p.kid.as_str()).cloned()).map(|k| ["bodyIds", "lensIds", "accessoryIds"].iter().flat_map(|x| k[*x].as_array().cloned().unwrap_or_default()).filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        let pool: Vec<Value> = self.g.all.iter().filter(|g| !p.mine_only || self.g.is_owned(s(g, "id"))).cloned().collect();
        let max_h = ctx.content_rect().height() * 0.52;
        let (open, _) = widgets::modal(ctx, "gear-picker", "Add gear to preset", 740.0, |ui| {
            widgets::modal_body(ui, |ui| {
                let refs: Vec<&Value> = pool.iter().collect();
                p.f.bar(ui, &refs, "picker");
                ui.add_space(-12.0);
                ui.scope(|ui| {
                    ui.visuals_mut().override_text_color = Some(MUTED);
                    crate::widgets::check(ui, &mut p.mine_only, "Only show My Gear");
                });
                egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let list: Vec<&Value> = pool.iter().filter(|g| p.f.keep(g)).collect();
                    if list.is_empty() {
                        ui.label(RichText::new(if p.mine_only { "Nothing matches. Try turning off “Only show My Gear”." } else { "Nothing matches." }).color(MUTED));
                    }
                    let w = ui.available_width() - 4.0;
                    for g in list {
                        let id = s(g, "id").to_string();
                        let added = already.iter().any(|x| *x == id);
                        let top = ui.cursor().min;
                        self.card(ui, g, w, false, true, None);
                        let b = egui::Rect::from_min_size(egui::pos2(top.x + w - 12.0 - 64.0, top.y + 11.0), egui::vec2(64.0, 28.0));
                        let r = ui.put(b, |ui: &mut Ui| ui.add_enabled_ui(!added, |ui| widgets::btn(ui, None, if added { "Added" } else { "Add" }, widgets::Kind::Normal, true)).inner);
                        if r.clicked() {
                            add = Some(g.clone());
                        }
                    }
                });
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
        if open {
            self.picker = Some(p);
        }
    }

    /// 3.x GearForm: two columns of labelled fields, Notes across, Cancel / Save.
    fn form_ui(&mut self, ctx: &egui::Context) {
        let Some((mut g, new)) = self.form.take() else { return };
        let mut save = false;
        let mut cancel = false;
        let title = if new { "Add custom gear".to_string() } else { format!("Edit {}", if s(&g, "model").is_empty() { "gear" } else { s(&g, "model") }) };
        let (open, _) = widgets::modal(ctx, "gear-form", &title, 740.0, |ui| {
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.7).show(ui, |ui| {
                widgets::modal_body(ui, |ui| {
                    let cw = (ui.available_width() - 16.0) / 2.0;
                    let mut fg = FormGrid { cells: Vec::new() };
                    if new {
                        fg.cells.push(Box::new(|ui: &mut Ui, g: &mut Value| {
                            let mut t = s(g, "type").to_string();
                            widgets::field_label(ui, "Type");
                            crate::widgets::Dd::from_id_salt("gf-type").width(ui.available_width()).selected_text(match t.as_str() { "lens" => "Lens", "accessory" => "Accessory", _ => "Camera body" }).show_ui(ui, |ui| {
                                ui.selectable_value(&mut t, "body".into(), "Camera body");
                                ui.selectable_value(&mut t, "lens".into(), "Lens");
                                ui.selectable_value(&mut t, "accessory".into(), "Accessory");
                            });
                            if t != s(g, "type") {
                                g["type"] = json!(t);
                                g["category"] = if t == "accessory" { json!("Adapter") } else { Value::Null };
                            }
                        }));
                    }
                    fg.text("brand", "Brand", "Sony");
                    fg.text("model", "Model", "α7 IV");
                    match s(&g, "type") {
                        "body" => {
                            fg.pick("mount", "Lens mount", &gear::MOUNTS);
                            fg.pick("sensor", "Sensor", &gear::SENSORS);
                            fg.number("megapixels", "Megapixels");
                            fg.text("maxVideo", "Max video", "4K 60p");
                            fg.text("rawFormat", "RAW format", "ARW");
                            fg.text("battery", "Battery model", "NP-FZ100");
                            fg.list("cardSlots", "Card slots (comma separated)", "CFexpress B, SD");
                            fg.text("shoe", "Hot shoe", "Sony MI");
                            fg.number("weight", "Weight (g)");
                            fg.text("firmware", "Your firmware", "1.00");
                            fg.flag("ibis", "In-body stabilization");
                        }
                        "lens" => {
                            fg.pick("mount", "Mount", &gear::MOUNTS);
                            fg.pick("coverage", "Image circle", &gear::SENSORS);
                            if s(&g, "mount") == "Nikon F" {
                                fg.pick("fType", "Nikon F type", &gear::F_TYPES);
                            }
                            fg.text("focal", "Focal length", "24-70mm");
                            fg.text("aperture", "Max aperture", "f/2.8");
                            fg.number("filterThread", "Filter thread (mm)");
                            fg.number("weight", "Weight (g)");
                            fg.flag("stabilized", "Optical stabilization");
                        }
                        _ => {
                            fg.pick("category", "Category", &gear::ACCESSORY_CATEGORIES);
                            match s(&g, "category") {
                                "Adapter" => {
                                    fg.pick("fromMount", "Lens side (from)", &gear::MOUNTS);
                                    fg.pick("toMount", "Camera side (to)", &gear::MOUNTS);
                                    fg.cells.push(Box::new(|ui: &mut Ui, g: &mut Value| {
                                        widgets::field_label(ui, "Autofocus");
                                        let mut af = if s(g, "af").is_empty() { "good".to_string() } else { s(g, "af").to_string() };
                                        let afs = [("full", "Full autofocus"), ("good", "Autofocus works"), ("limited", "Limited / unreliable"), ("mf", "Manual focus only")];
                                        crate::widgets::Dd::from_id_salt("gf-af").width(ui.available_width()).selected_text(afs.iter().find(|x| x.0 == af).map_or("", |x| x.1)).show_ui(ui, |ui| {
                                            for (k, l) in afs {
                                                ui.selectable_value(&mut af, k.to_string(), l);
                                            }
                                        });
                                        g["af"] = json!(af);
                                    }));
                                }
                                "Battery" => fg.text("batteryModel", "Battery model", "NP-FZ100"),
                                "Memory card" => fg.pick("cardType", "Card type", &gear::CARD_TYPES),
                                "Filter" => fg.number("threadSize", "Thread size (mm)"),
                                "Flash" => fg.text("shoe", "Shoe system", "Sony MI"),
                                "Microphone" => fg.pick("connection", "Connection", &["3.5mm", "Sony MI"]),
                                "Gimbal" | "Tripod" => fg.number("maxPayload", "Max payload (g)"),
                                _ => {}
                            }
                            fg.number("weight", "Weight (g)");
                        }
                    }
                    let cells = std::mem::take(&mut fg.cells);
                    for pair in cells.into_iter().collect::<Vec<_>>().chunks_mut(2) {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            for c in pair.iter_mut() {
                                ui.vertical(|ui| {
                                    ui.set_width(cw);
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    c(ui, &mut g);
                                });
                            }
                        });
                    }
                    if g["type"] == "body" {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            widgets::field_label(ui, "Video formats");
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                                let mut have: Vec<String> = g["videoFormats"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                                for f in compat::VIDEO_FORMATS {
                                    let on = have.iter().any(|x| x == f);
                                    if chip(ui, f, on).clicked() {
                                        if on {
                                            have.retain(|x| x != f);
                                        } else {
                                            have.push(f.into());
                                        }
                                        g["videoFormats"] = json!(have);
                                    }
                                }
                            });
                        });
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        widgets::field_label(ui, "Notes");
                        let mut t = s(&g, "notes").to_string();
                        let r = egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE2)).corner_radius(egui::CornerRadius::same(R2)).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                            ui.add(egui::TextEdit::multiline(&mut t).frame(egui::Frame::NONE).desired_rows(2).desired_width(ui.available_width()))
                        });
                        if r.inner.changed() {
                            g["notes"] = json!(t);
                        }
                    });
                });
            });
            widgets::modal_foot(ui, |ui| {
                let ok = !s(&g, "brand").trim().is_empty() && !s(&g, "model").trim().is_empty();
                if ui.add_enabled_ui(ok, |ui| widgets::btn(ui, None, "Save", widgets::Kind::Primary, false)).inner.clicked() {
                    save = true;
                }
                if widgets::btn(ui, None, "Cancel", widgets::Kind::Ghost, false).clicked() {
                    cancel = true;
                }
            });
        });
        if save {
            if s(&g, "id").is_empty() {
                g["id"] = json!(gear::uid("custom"));
            }
            if g["type"] == "body" && !g["firmwareFeatures"].is_array() {
                g["firmwareFeatures"] = json!([]);
            }
            let id = s(&g, "id").to_string();
            self.g.save_item(g);
            self.open_detail(&id);
        } else if open && !cancel {
            self.form = Some((g, new));
        }
    }

    /// The small dialogs: a group (name and colour), a new preset's name, and the deletes.
    fn dlg_ui(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dlg.take() else { return };
        let mut done = false;
        let mut cancel = false;
        let (title, ok, danger) = match &d {
            Dlg::NewGroup(..) => ("New group".to_string(), "Save", false),
            Dlg::EditGroup(..) => ("Edit group".into(), "Save", false),
            Dlg::NewKit(gid, _) => (format!("New preset in {}", self.g.groups().iter().find(|g| s(g, "id") == gid).map_or("", |g| s(g, "name"))), "Create", false),
            Dlg::DeleteKit(gid, kid) => (format!("Delete {}?", self.g.groups().iter().find(|g| s(g, "id") == gid).and_then(|g| g["presets"].as_array()?.iter().find(|k| s(k, "id") == kid)).map_or("preset", |k| s(k, "name"))), "Delete", true),
            Dlg::DeleteGroup(gid) => (format!("Delete {}?", self.g.groups().iter().find(|g| s(g, "id") == gid).map_or("group", |g| s(g, "name"))), "Delete", true),
        };
        let (open, _) = widgets::modal(ctx, "gear-dlg", &title, 420.0, |ui| {
            widgets::modal_body(ui, |ui| {
                let w = ui.available_width();
                match &mut d {
                    Dlg::NewGroup(n, color) | Dlg::EditGroup(_, n, color) => {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            widgets::field_label(ui, "Name");
                            let r = widgets::input(ui, n, "Weddings, Travel, Astro…", w);
                            if !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                                r.request_focus();
                            }
                            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                done = true;
                            }
                        });
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            widgets::field_label(ui, "Color");
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for c in GROUP_COLORS {
                                    let (r, resp) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), Sense::click());
                                    let on = color.eq_ignore_ascii_case(c);
                                    if on {
                                        ui.painter().circle_stroke(r.center(), 13.0, Stroke::new(2.0, TEXT));
                                        ui.painter().circle_filled(r.center(), 11.0, hex(c));
                                    } else {
                                        ui.painter().circle_filled(r.center(), 14.0, hex(c));
                                    }
                                    if resp.clicked() {
                                        *color = c.to_string();
                                    }
                                }
                            });
                        });
                    }
                    Dlg::NewKit(_, n) => {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            widgets::field_label(ui, "Preset name");
                            let r = widgets::input(ui, n, "e.g. Night match kit", w);
                            if !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                                r.request_focus();
                            }
                            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                done = true;
                            }
                        });
                    }
                    Dlg::DeleteKit(..) => {
                        ui.label(RichText::new("The preset is deleted. The gear in it stays in My Gear.").color(TEXT2));
                    }
                    Dlg::DeleteGroup(_) => {
                        ui.label(RichText::new("The group and its presets are deleted. Your gear stays in My Gear.").color(TEXT2));
                    }
                }
            });
            widgets::modal_foot(ui, |ui| {
                let can = match &d {
                    Dlg::NewGroup(n, _) | Dlg::EditGroup(_, n, _) | Dlg::NewKit(_, n) => !n.trim().is_empty(),
                    _ => true,
                };
                let kind = if danger { widgets::Kind::Danger } else { widgets::Kind::Primary };
                if ui.add_enabled_ui(can, |ui| widgets::btn(ui, None, ok, kind, false)).inner.clicked() {
                    done = true;
                }
                if widgets::btn(ui, None, "Cancel", widgets::Kind::Ghost, false).clicked() {
                    cancel = true;
                }
            });
        });
        if done {
            match d {
                Dlg::NewGroup(n, c) if !n.trim().is_empty() => {
                    let id = self.g.add_group(n.trim(), &c);
                    self.go(Page::Group(id));
                }
                Dlg::EditGroup(gid, n, c) if !n.trim().is_empty() => {
                    if let Some(g) = self.g.group_mut(&gid) {
                        g["name"] = json!(n.trim());
                        g["color"] = json!(c);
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
        } else if open && !cancel {
            self.dlg = Some(d);
        }
    }
}

const GROUP_COLORS: [&str; 8] = ["#ff6b6b", "#4dabf7", "#51cf66", "#fcc419", "#9775fa", "#f783ac", "#20c997", "#ff922b"];

type Cell<'a> = Box<dyn FnMut(&mut Ui, &mut Value) + 'a>;

/// The custom gear form's fields, laid out two to a row.
struct FormGrid<'a> {
    cells: Vec<Cell<'a>>,
}

impl<'a> FormGrid<'a> {
    fn text(&mut self, k: &'a str, label: &'a str, hint: &'a str) {
        self.cells.push(Box::new(move |ui, g| {
            widgets::field_label(ui, label);
            let mut t = s(g, k).to_string();
            if widgets::input(ui, &mut t, hint, ui.available_width()).changed() {
                g[k] = json!(t);
            }
        }));
    }
    fn number(&mut self, k: &'a str, label: &'a str) {
        self.cells.push(Box::new(move |ui, g| {
            widgets::field_label(ui, label);
            let mut t = if g[k].is_null() { String::new() } else { num_text(&g[k]) };
            if widgets::input(ui, &mut t, "", ui.available_width()).changed() {
                g[k] = t.trim().parse::<f64>().map_or(Value::Null, |v| json!(v));
            }
        }));
    }
    fn list(&mut self, k: &'a str, label: &'a str, hint: &'a str) {
        self.cells.push(Box::new(move |ui, g| {
            widgets::field_label(ui, label);
            let mut t = g[k].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_else(|| s(g, k).to_string());
            if widgets::input(ui, &mut t, hint, ui.available_width()).changed() {
                g[k] = json!(t.split(',').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>());
            }
        }));
    }
    fn pick(&mut self, k: &'a str, label: &'a str, opts: &'a [&'a str]) {
        self.cells.push(Box::new(move |ui, g| {
            widgets::field_label(ui, label);
            let mut v = s(g, k).to_string();
            crate::widgets::Dd::from_id_salt(("gf", k)).width(ui.available_width()).selected_text(v.clone()).show_ui(ui, |ui| {
                for o in opts {
                    ui.selectable_value(&mut v, o.to_string(), *o);
                }
            });
            if v != s(g, k) {
                g[k] = json!(v);
            }
        }));
    }
    fn flag(&mut self, k: &'a str, label: &'a str) {
        self.cells.push(Box::new(move |ui, g| {
            ui.add_space(26.0);
            let mut on = g[k].as_bool().unwrap_or(false);
            if crate::widgets::check(ui, &mut on, label).changed() {
                g[k] = json!(on);
            }
        }));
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

/// 3.x Status: the level's dot with its mark, and its text, on a tint of its colour.
fn status(ui: &mut Ui, l: Level, text: &str, small: bool) -> egui::Response {
    widgets::status_pill(ui, level_colour(l), sym(l), text, small)
}

/// 3.x Counts: works, warnings, problems, each a dot and a number.
fn counts(ui: &mut Ui, r: &Report) {
    // Painted in one allocation so it reads ok, warn, bad in any parent layout.
    let items = [(Level::Ok, r.counts.ok), (Level::Warn, r.counts.warn), (Level::Bad, r.counts.bad)];
    let gs: Vec<_> = items.iter().map(|(_, n)| ui.painter().layout_no_wrap(n.to_string(), egui::FontId::monospace(12.0), MUTED)).collect();
    let w: f32 = gs.iter().map(|g| 16.0 + 6.0 + g.size().x).sum::<f32>() + 12.0 * 2.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 18.0), Sense::hover());
    let mut x = rect.left();
    for ((l, _), g) in items.iter().zip(gs) {
        let c = egui::pos2(x + 8.0, rect.center().y);
        ui.painter().circle_filled(c, 8.0, level_colour(*l));
        ui.painter().text(c, egui::Align2::CENTER_CENTER, sym(*l), semibold(10.0), ACCENT_INK);
        x += 22.0;
        let gw = g.size().x;
        ui.painter().galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, MUTED);
        x += gw + 12.0;
    }
}

/// 3.x .item-pill.
fn pill(ui: &mut Ui, text: &str, color: Color32) {
    let g = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), color);
    let (r, _) = ui.allocate_exact_size(g.size() + egui::vec2(16.0, 4.0), Sense::hover());
    ui.painter().rect_filled(r, egui::CornerRadius::same(R), widgets::PANEL2);
    ui.painter().galley(r.min + egui::vec2(8.0, 2.0), g, color);
}

/// 3.x .chip (the form's video formats): a rounded toggle, lit when on.
fn chip(ui: &mut Ui, text: &str, on: bool) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(13.0), if on { TEXT } else { MUTED });
    let (r, resp) = ui.allocate_exact_size(egui::vec2(g.size().x + 24.0, 28.0), Sense::click());
    ui.painter().rect(r, egui::CornerRadius::same(14), if on { SEL } else { Color32::TRANSPARENT }, Stroke::new(1.0, if on { white(77) } else { LINE2 }), egui::StrokeKind::Inside);
    ui.painter().galley(egui::pos2(r.left() + 12.0, r.center().y - g.size().y / 2.0), g, TEXT);
    resp
}

/// `a` over `b` at `t` (CSS color-mix).
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 * t + y as f32 * (1.0 - t)).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// A rectangle's edge as a closed path (for a dashed outline), corners rounded by 12.
fn rect_path(r: egui::Rect) -> Vec<egui::Pos2> {
    let rad = 12.0;
    let mut pts = Vec::new();
    let corners = [(r.right_top() + egui::vec2(-rad, rad), -90.0f32), (r.right_bottom() + egui::vec2(-rad, -rad), 0.0), (r.left_bottom() + egui::vec2(rad, -rad), 90.0), (r.left_top() + egui::vec2(rad, rad), 180.0)];
    for (c, start) in corners {
        for i in 0..=6 {
            let a = (start + 15.0 * i as f32).to_radians();
            pts.push(c + egui::vec2(a.cos(), a.sin()) * rad);
        }
    }
    pts.push(pts[0]);
    pts
}
