//! Flightroom 4.0: the Library, Culling and Develop in a native window, no WebView.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autorate;
mod config;
mod cull;
mod develop;
mod export_dialog;
mod exported;
mod gearui;
mod icons;
mod images;
mod library_view;
mod notify;
mod theme;
mod updater;
mod widgets;

fn main() -> eframe::Result {
    notify::init();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Flightroom 4.0")
        .with_app_id(config::ID)
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([960.0, 600.0])
        // Flightroom draws its own title bar (as 3.x).
        .with_decorations(false);
    // The window as it was left: its size and place, maximized or full screen.
    if let Some(w) = config::Config::load().window {
        if w.w >= 960.0 && w.h >= 600.0 {
            viewport = viewport.with_inner_size([w.w, w.h]);
        }
        // A place far off every screen (a monitor since unplugged) is left to Windows.
        if w.x > -200.0 && w.y > -50.0 && w.x < 10000.0 && w.y < 6000.0 {
            viewport = viewport.with_position([w.x, w.y]);
        }
        viewport = viewport.with_maximized(w.maximized).with_fullscreen(w.fullscreen);
    }
    let opts = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native("Flightroom 4.0", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
