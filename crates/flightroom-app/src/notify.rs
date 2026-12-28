//! "AI job done" notifications (3.x src/notify.js): when Denoise, an AI mask, an
//! AI grade, a model download or auto-rate finishes while Flightroom isn't the
//! window in front, Windows shows a notification and the taskbar button
//! flashes. Settings can turn it off.

/// The id Windows knows Flightroom 4.0 by: the installer gives the Start menu shortcut the same one.
#[cfg_attr(not(windows), allow(dead_code))]
pub const APP_ID: &str = "Jaewon.Flightroom4";

/// Taskbar grouping and notifications go under APP_ID (call before the window opens).
pub fn init() {
    #[cfg(windows)]
    unsafe {
        let id: Vec<u16> = APP_ID.encode_utf16().chain(Some(0)).collect();
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::PCWSTR(id.as_ptr()));
    }
}

/// Shows the jobs that finished, when the window is in the background or minimized.
pub fn show(ctx: &egui::Context, on: bool, done: Vec<(String, String)>) {
    if done.is_empty() || !on {
        return;
    }
    let (focused, minimized) = ctx.input(|i| (i.viewport().focused.unwrap_or(true), i.viewport().minimized.unwrap_or(false)));
    if focused && !minimized {
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
    for (title, body) in done {
        toast(title, body);
    }
}

#[cfg(windows)]
fn toast(title: String, body: String) {
    // Off the window's thread: Windows can take a moment.
    std::thread::spawn(move || {
        use tauri_winrt_notification::Toast;
        let make = |id: &str| {
            let t = Toast::new(id).title(&title);
            if body.is_empty() {
                t
            } else {
                t.text1(&body)
            }
        };
        // Run without the installer's shortcut (no app id registered): under PowerShell's, as Tauri does.
        if make(APP_ID).show().is_err() {
            let _ = make(Toast::POWERSHELL_APP_ID).show();
        }
    });
}

#[cfg(target_os = "macos")]
use crate::native::notify as toast;

#[cfg(not(any(windows, target_os = "macos")))]
fn toast(title: String, body: String) {
    eprintln!("[notify] {title}: {body}");
}
