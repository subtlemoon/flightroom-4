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
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Flightroom 4.0")
            .with_app_id(config::ID)
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            // Flightroom draws its own title bar (as 3.x).
            .with_decorations(false),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native("Flightroom 4.0", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
