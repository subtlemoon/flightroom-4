//! Flightroom's look (3.x src/styles.css): a grey ramp, an off-white accent,
//! amber only for stars, Segoe UI Variable at 14 px, radii 6/8/12/16 on a 4 px grid.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle, Visuals};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
pub const BG2: Color32 = Color32::from_rgb(0x2c, 0x2c, 0x2c);
pub const STAGE: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
pub const RAISED: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
pub const WELL: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x1f);
pub const TEXT: Color32 = Color32::from_rgb(0xec, 0xec, 0xec);
pub const TEXT2: Color32 = Color32::from_rgb(0xc8, 0xc8, 0xc8);
pub const MUTED: Color32 = Color32::from_rgb(0x9a, 0x9a, 0x9a);
pub const FAINT: Color32 = Color32::from_rgb(0x6a, 0x6a, 0x6a);
pub const ACCENT: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xe8);
pub const ACCENT_INK: Color32 = Color32::from_rgb(0x1c, 0x1c, 0x1c);
pub const STAR: Color32 = Color32::from_rgb(0xff, 0xc2, 0x47);
pub const OK: Color32 = Color32::from_rgb(0x4c, 0xc3, 0x8a);
#[allow(dead_code)]
pub const INFO: Color32 = Color32::from_rgb(0x7f, 0xa6, 0xe6);
pub const WARN: Color32 = Color32::from_rgb(0xe8, 0xb0, 0x4a);
#[allow(dead_code)]
pub const BAD: Color32 = Color32::from_rgb(0xe5, 0x60, 0x6e);

/// rgba(255,255,255,a) as egui keeps it (premultiplied).
pub const fn white(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}
pub const SEL: Color32 = white(26);
pub const LINE: Color32 = white(20);
pub const LINE2: Color32 = white(36);
pub const HOVER: Color32 = white(14);

pub const R: u8 = 6;
pub const R2: u8 = 8;
pub const R3: u8 = 12;

/// San Francisco, a Mac's own font. One file holds every weight, so it's read
/// once and both of ours come from it.
#[cfg(target_os = "macos")]
fn mac_fonts() -> Option<[FontData; 2]> {
    let all: &'static [u8] = Box::leak(std::fs::read("/System/Library/Fonts/SFNS.ttf").ok()?.into_boxed_slice());
    Some([400.0, 600.0].map(|w| {
        let mut d = FontData::from_static(all);
        // Its small-text shapes: the window's text is 12 to 24 px.
        d.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", w), (b"opsz", 17.0)]);
        d
    }))
}

#[cfg(not(target_os = "macos"))]
fn mac_fonts() -> Option<[FontData; 2]> {
    None
}

/// The fonts: Segoe UI Variable on Windows (as 3.x), else Segoe UI; San Francisco on a Mac; else egui's own.
pub fn fonts(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let try_load = |paths: &[&str]| paths.iter().find_map(|p| std::fs::read(p).ok());
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let at = |n: &str| format!("{windir}\\Fonts\\{n}");
    let regular = try_load(&[&at("SegUIVar.ttf"), &at("segoeui.ttf"), "/usr/share/fonts/opentype/inter/Inter-Regular.otf"]);
    let semibold = try_load(&[&at("seguisb.ttf"), "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf"]);
    let (regular, semibold) = match mac_fonts() {
        Some([r, s]) => (Some(r), Some(s)),
        None => (regular.map(FontData::from_owned), semibold.map(FontData::from_owned)),
    };
    if let Some(b) = regular {
        f.font_data.insert("ui".into(), Arc::new(b));
        f.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "ui".into());
    }
    if let Some(b) = semibold {
        f.font_data.insert("ui-semibold".into(), Arc::new(b));
        let mut fam = vec!["ui-semibold".to_string()];
        fam.extend(f.families[&FontFamily::Proportional].iter().cloned());
        f.families.insert(FontFamily::Name("semibold".into()), fam);
    } else {
        let fam = f.families[&FontFamily::Proportional].clone();
        f.families.insert(FontFamily::Name("semibold".into()), fam);
    }
    // Stars (★) and the like, from Segoe UI Symbol when there.
    if let Some(b) = try_load(&[&at("seguisym.ttf"), "/System/Library/Fonts/Apple Symbols.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]) {
        f.font_data.insert("symbols".into(), Arc::new(FontData::from_owned(b)));
        for fam in f.families.values_mut() {
            fam.push("symbols".into());
        }
    }
    ctx.set_fonts(f);
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    // A wheel notch scrolls about 100 px, as WebView2 (3.x) does; egui's own is 40.
    ctx.options_mut(|o| o.input_options.line_scroll_speed = 100.0);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Heading, semibold(20.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(8.0, 4.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = 32.0;
        s.spacing.menu_margin = Margin::same(4);
        s.spacing.window_margin = Margin::same(16);
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.bar_inner_margin = 2.0;
        s.spacing.scroll.floating_allocated_width = 0.0;
        s.spacing.tooltip_width = 320.0;
        s.spacing.scroll.floating = true;
        s.interaction.selectable_labels = false;
        s.visuals = visuals();
    });
}

fn visuals() -> Visuals {
    let mut v = Visuals::dark();
    v.dark_mode = true;
    v.override_text_color = None;
    v.panel_fill = BG;
    v.window_fill = RAISED;
    v.extreme_bg_color = WELL;
    v.faint_bg_color = BG2;
    v.code_bg_color = WELL;
    v.hyperlink_color = TEXT;
    v.window_stroke = Stroke::new(1.0, LINE2);
    v.window_corner_radius = CornerRadius::same(R3);
    v.menu_corner_radius = CornerRadius::same(R2);
    v.window_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(110) };
    v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(100) };
    v.selection.bg_fill = Color32::from_rgb(0x4a, 0x4a, 0x4a);
    v.selection.stroke = Stroke::new(1.0, TEXT);
    v.text_cursor.stroke = Stroke::new(1.5, TEXT);
    let w = &mut v.widgets;
    let r = CornerRadius::same(R2);
    w.noninteractive.bg_fill = BG2;
    w.noninteractive.weak_bg_fill = BG2;
    w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT2);
    w.noninteractive.corner_radius = r;
    // Buttons as 3.x's .btn: --panel-2 with a light edge, --sel on hover.
    w.inactive.bg_fill = white(15);
    w.inactive.weak_bg_fill = white(15);
    w.inactive.bg_stroke = Stroke::new(1.0, LINE2);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT2);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = SEL;
    w.hovered.weak_bg_fill = SEL;
    w.hovered.bg_stroke = Stroke::new(1.0, LINE2);
    w.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = white(31);
    w.active.weak_bg_fill = white(31);
    w.active.bg_stroke = Stroke::new(1.0, LINE2);
    w.active.fg_stroke = Stroke::new(1.0, TEXT);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;
    w.open = w.active;
    v
}

/// An icon from 3.x's set, tinted.
pub fn icon(name: &str, size: f32, tint: Color32) -> egui::Image<'static> {
    let svg = crate::icons::svg(name).unwrap_or_else(|| crate::icons::svg("x").unwrap());
    egui::Image::from_bytes(format!("bytes://icon-{name}.svg"), svg.as_bytes()).fit_to_exact_size(egui::vec2(size, size)).tint(tint)
}
