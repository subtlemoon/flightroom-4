//! What differs between Windows and a Mac: shortcut names and wording, the
//! Delete key, trackpad gestures, the window's zoom button and notifications.
//! Shortcuts themselves need nothing here: egui's `command` is Ctrl on Windows
//! and ⌘ on a Mac.

use std::borrow::Cow;

pub const MAC: bool = cfg!(target_os = "macos");

/// The menu entry that shows a file where it is.
pub const SHOW_IN: &str = if cfg!(windows) {
    "Show in Explorer"
} else if MAC {
    "Show in Finder"
} else {
    "Show in Files"
};

/// Wording and shortcuts as the system names them. The app's own text is written
/// for Windows; on a Mac "Ctrl+Shift+E" reads "⇧⌘E", the Recycle Bin the Trash.
pub fn t(s: &str) -> Cow<'_, str> {
    if MAC {
        mac_text(s)
    } else {
        Cow::Borrowed(s)
    }
}

/// In this order: a pair of modifiers before either alone, "click" before keys.
const WORDS: &[(&str, &str)] = &[
    ("Ctrl+Shift+", "⇧⌘"),
    ("Shift+Ctrl+", "⇧⌘"),
    ("Ctrl+click", "⌘-click"),
    ("Shift+click", "Shift-click"),
    ("Alt+click", "Option-click"),
    ("Ctrl+Enter", "⌘Return"),
    ("Ctrl+", "⌘"),
    ("Alt+", "⌥"),
    ("Backspace", "Delete"),
    ("the Recycle Bin", "the Trash"),
    ("Explorer", "Finder"),
    ("this PC", "this Mac"),
];

fn mac_text(s: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(s);
    for (from, to) in WORDS {
        if out.contains(from) {
            out = Cow::Owned(out.replace(from, to));
        }
    }
    out
}

/// Delete, or on a Mac the key named "delete" (Backspace elsewhere): a MacBook has no other.
pub fn is_delete(k: egui::Key) -> bool {
    k == egui::Key::Delete || (MAC && k == egui::Key::Backspace)
}

/// Two fingers on a Mac's trackpad, this frame: how far they moved (a zoomed-in
/// photo follows them) and how much they pinched (1 = not at all). A mouse
/// wheel comes in lines instead, and keeps zooming as on Windows.
pub fn trackpad(ui: &egui::Ui) -> (egui::Vec2, f32) {
    let (mut pan, mut pinch) = (egui::Vec2::ZERO, 1.0);
    if MAC {
        ui.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, modifiers, .. } if !modifiers.command => pan += *delta,
                    egui::Event::Zoom(z) => pinch *= z,
                    _ => {}
                }
            }
        });
    }
    (pan, pinch)
}

/// Control-click is a right click on a Mac: turned into one before the window sees it.
#[derive(Default)]
pub struct ControlClick {
    down: bool,
}

impl ControlClick {
    pub fn apply(&mut self, events: &mut [egui::Event]) {
        for e in events {
            if let egui::Event::PointerButton { button, pressed, modifiers, .. } = e {
                if *button != egui::PointerButton::Primary {
                    continue;
                }
                if *pressed {
                    self.down = modifiers.ctrl && !modifiers.mac_cmd;
                }
                if self.down {
                    *button = egui::PointerButton::Secondary;
                    self.down = *pressed;
                }
            }
        }
    }
}

/// A double-click on the title bar: the window's own zoom, as its green button's.
#[cfg(target_os = "macos")]
pub fn zoom_window() {
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    if let Some(w) = objc2_app_kit::NSApplication::sharedApplication(mtm).keyWindow() {
        w.performZoom(None);
    }
}

/// A notification under Flightroom's own name. macOS asks once whether
/// Flightroom may show them; a "no" is left alone.
#[cfg(target_os = "macos")]
pub fn notify(title: String, body: String) {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter};
    // Run outside its .app (development), there is no name to show one under.
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        eprintln!("[notify] {title}: {body}");
        return;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let done = RcBlock::new(move |ok: Bool, err: *mut NSError| {
        if !ok.as_bool() {
            if let Some(e) = unsafe { err.as_ref() } {
                eprintln!("[notify] not allowed: {e}");
            }
            return;
        }
        let c = UNMutableNotificationContent::new();
        c.setTitle(&NSString::from_str(&title));
        c.setBody(&NSString::from_str(&body));
        let id = NSString::from_str(&format!("fr4-{:?}", std::time::SystemTime::now()));
        let r = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &c, None);
        UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&r, None);
    });
    center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &done);
}

/// What Activity Monitor shows as this program's memory, graphics memory included.
#[cfg(all(test, target_os = "macos"))]
pub fn memory_mb() -> u64 {
    extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    // rusage_info_v2: a 16-byte id, then 64-bit counters; the eighth is the footprint.
    let mut info = [0u64; 64];
    let ok = unsafe { proc_pid_rusage(std::process::id() as i32, 2, info.as_mut_ptr()) } == 0;
    if ok { info[9] >> 20 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_wording() {
        for (win, mac) in [
            ("Export JPEG (Ctrl+Shift+E)", "Export JPEG (⇧⌘E)"),
            ("Reselect    Shift+Ctrl+D", "Reselect    ⇧⌘D"),
            ("Undo    Ctrl+Z", "Undo    ⌘Z"),
            ("Fill with Foreground    Alt+Backspace", "Fill with Foreground    ⌥Delete"),
            ("(Ctrl+click, Shift+click, Ctrl+A)", "(⌘-click, Shift-click, ⌘A)"),
            ("3 files moved to the Recycle Bin", "3 files moved to the Trash"),
        ] {
            assert_eq!(mac_text(win), mac);
        }
        assert!(matches!(mac_text("Library"), Cow::Borrowed(_)));
    }

    #[test]
    fn control_click_is_a_right_click() {
        let ev = |pressed, ctrl| egui::Event::PointerButton { pos: egui::Pos2::ZERO, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers { ctrl, ..Default::default() } };
        let right = |e: &egui::Event| matches!(e, egui::Event::PointerButton { button: egui::PointerButton::Secondary, .. });
        let mut c = ControlClick::default();
        // Control let go before the button: still the same right click.
        let mut e = [ev(true, true), ev(false, false), ev(true, false), ev(false, false)];
        c.apply(&mut e);
        assert_eq!(e.iter().map(right).collect::<Vec<_>>(), [true, true, false, false]);
    }
}
