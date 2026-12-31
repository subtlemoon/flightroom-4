//! Flightroom 4.0: the Library, Culling and Develop in a native window, no WebView.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod astro;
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
mod native;
mod notify;
mod startup;
mod theme;
mod updater;
mod widgets;

fn main() {
    startup::panic_hook();
    // The first copy only watches: it opens the window in a second copy, one
    // graphics setup at a time, so a driver that crashes can't stop 4.0 opening.
    let mode = match startup::child_mode() {
        Some(m) => m,
        // A Mac has one graphics driver, Apple's: nothing to watch for.
        None if native::MAC => startup::direct_mode(),
        None if (cfg!(debug_assertions) && std::env::var_os("FR4_GUARD").is_none()) || std::env::var_os("FR4_NO_GUARD").is_some() => startup::direct_mode(),
        None => return startup::guard(),
    };
    if let Err(e) = run(mode) {
        eprintln!("window failed ({}): {e}", mode.key);
        if native::MAC {
            startup::message(&format!("Flightroom 4.0 couldn't open its window.\n\n{e}"));
        }
        std::process::exit(3);
    }
}

fn run(mode: startup::Mode) -> eframe::Result {
    notify::init();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Flightroom 4.0")
        .with_app_id(config::ID)
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([960.0, 600.0])
        // Flightroom draws its own title bar (as 3.x); on a Mac, under the
        // window's own red, yellow and green buttons.
        .with_decorations(native::MAC)
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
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
        wgpu_options: startup::wgpu_options(mode),
        ..Default::default()
    };
    eframe::run_native("Flightroom 4.0", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
