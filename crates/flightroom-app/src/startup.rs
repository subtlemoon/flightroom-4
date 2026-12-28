//! Opening on any PC. Some graphics drivers crash the moment a window asks for
//! them (DirectX 12 on some RTX 50 laptops, AMD + NVIDIA hybrid laptops), and a
//! crash there used to close 4.0 before anything showed. So the program first
//! starts as a small watcher that opens the real window in a second copy of
//! itself, one graphics setup at a time (DirectX 12 on the fast card, DirectX 12
//! on the built-in one, Vulkan, OpenGL, then Windows' software renderer). The
//! first one that draws a frame wins and is remembered for next time. Each try
//! writes a log under <data>\logs, and if nothing works a message says where.

use std::io::{BufRead, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui_wgpu::{self, wgpu};

/// One way of reaching the graphics card.
#[derive(Clone, Copy, Debug)]
pub struct Mode {
    pub key: &'static str,
    pub label: &'static str,
    backends: wgpu::Backends,
    prefer: Prefer,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Prefer {
    /// The separate (gaming) card first.
    Fast,
    /// The built-in chip first: the one the screen is wired to on most laptops.
    Saving,
    /// No graphics card: Windows' software renderer (WARP) or lavapipe.
    Software,
}

#[cfg(windows)]
pub const MODES: &[Mode] = &[
    Mode { key: "dx12", label: "DirectX 12, fast card", backends: wgpu::Backends::DX12, prefer: Prefer::Fast },
    Mode { key: "dx12-builtin", label: "DirectX 12, built-in graphics", backends: wgpu::Backends::DX12, prefer: Prefer::Saving },
    Mode { key: "vulkan", label: "Vulkan, fast card", backends: wgpu::Backends::VULKAN, prefer: Prefer::Fast },
    Mode { key: "vulkan-builtin", label: "Vulkan, built-in graphics", backends: wgpu::Backends::VULKAN, prefer: Prefer::Saving },
    Mode { key: "gl", label: "OpenGL", backends: wgpu::Backends::GL, prefer: Prefer::Fast },
    Mode { key: "software", label: "Software (no graphics card)", backends: wgpu::Backends::DX12, prefer: Prefer::Software },
];

#[cfg(target_os = "macos")]
pub const MODES: &[Mode] = &[Mode { key: "metal", label: "Metal", backends: wgpu::Backends::METAL, prefer: Prefer::Fast }];

#[cfg(not(any(windows, target_os = "macos")))]
pub const MODES: &[Mode] = &[
    Mode { key: "vulkan", label: "Vulkan, fast card", backends: wgpu::Backends::VULKAN, prefer: Prefer::Fast },
    Mode { key: "vulkan-builtin", label: "Vulkan, built-in graphics", backends: wgpu::Backends::VULKAN, prefer: Prefer::Saving },
    Mode { key: "gl", label: "OpenGL", backends: wgpu::Backends::GL, prefer: Prefer::Fast },
    Mode { key: "software", label: "Software (no graphics card)", backends: wgpu::Backends::VULKAN, prefer: Prefer::Software },
];

/// Set by the watcher on the copy that opens the window.
const CHILD: &str = "FR4_CHILD_GPU";
/// How long a try may take to draw its first frame (a first start that imports 3.x's catalog is slow).
const WAIT: Duration = Duration::from_secs(90);

fn mode(key: &str) -> Option<Mode> {
    MODES.iter().copied().find(|m| m.key == key)
}

pub fn logs_dir() -> PathBuf {
    crate::config::data_dir().join("logs")
}

fn saved_path() -> PathBuf {
    crate::config::data_dir().join("graphics.txt")
}

/// The graphics setup that worked last time.
pub fn saved() -> Option<Mode> {
    std::fs::read_to_string(saved_path()).ok().and_then(|s| mode(s.trim()))
}

fn note(line: &str) {
    let _ = std::fs::create_dir_all(logs_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(logs_dir().join("startup.log")) {
        let _ = writeln!(f, "{} {line}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

/// Whether this copy is the one that opens the window (and with which setup).
pub fn child_mode() -> Option<Mode> {
    std::env::var(CHILD).ok().and_then(|k| mode(&k))
}

/// The setup to use without a watcher (debug builds, FR4_NO_GUARD): FR4_GPU, the saved one, or the first.
pub fn direct_mode() -> Mode {
    std::env::var("FR4_GPU").ok().and_then(|k| mode(&k)).or_else(saved).unwrap_or(MODES[0])
}

/// Panics are written to <data>\logs\crash.log; one on the window's thread after
/// it opened also shows a message (before that, the watcher handles it).
pub fn panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let text = format!(
            "Flightroom {} ({}) thread '{thread}' {info}\n{}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::var(CHILD).unwrap_or_else(|_| "-".into()),
            std::backtrace::Backtrace::force_capture()
        );
        let _ = std::fs::create_dir_all(logs_dir());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(logs_dir().join("crash.log")) {
            let _ = writeln!(f, "---- {}\n{text}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
        }
        default(info);
        if thread == "main" && READY.load(Ordering::Relaxed) {
            message(&format!(
                "Flightroom 4.0 ran into a problem and has to close.\n\n{info}\n\nThe details are saved in\n{}",
                logs_dir().join("crash.log").display()
            ));
        }
    }));
}

/// The watcher: opens the window in a second copy of the program, trying each
/// graphics setup until one draws. Returns once the window is up (or nothing worked).
pub fn guard() {
    let mut order: Vec<Mode> = Vec::new();
    if let Some(m) = std::env::var("FR4_GPU").ok().and_then(|k| mode(&k)) {
        order.push(m);
    }
    if let Some(m) = saved() {
        order.push(m);
    }
    for m in MODES {
        if !order.iter().any(|o| o.key == m.key) {
            order.push(*m);
        }
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            message(&format!("Flightroom 4.0 couldn't find its own program file: {e}"));
            return;
        }
    };
    let _ = std::fs::create_dir_all(logs_dir());
    note(&format!("start {} on {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS));
    let mut tried = Vec::new();
    for m in order {
        let log = logs_dir().join(format!("start-{}.log", m.key));
        let err = std::fs::File::create(&log).map(Stdio::from).unwrap_or_else(|_| Stdio::null());
        let mut child = match Command::new(&exe)
            .args(std::env::args_os().skip(1))
            .env(CHILD, m.key)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(err)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                note(&format!("{}: couldn't start: {e}", m.key));
                tried.push(format!("{}: couldn't start ({e})", m.label));
                continue;
            }
        };
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines() {
                    match line {
                        Ok(l) if l.trim() == "ready" => {
                            let _ = tx.send(());
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            });
        }
        let t0 = Instant::now();
        let outcome = loop {
            if rx.recv_timeout(Duration::from_millis(100)).is_ok() {
                break Ok(());
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    // Closed quickly but cleanly (a second copy that handed over, or the user): not a failure.
                    if status.success() {
                        note(&format!("{}: closed before its first frame, exit 0", m.key));
                        return;
                    }
                    break Err(format!("closed with {status}"));
                }
                Ok(None) => {}
                Err(e) => break Err(format!("lost: {e}")),
            }
            if t0.elapsed() > WAIT {
                let _ = child.kill();
                break Err(format!("no picture after {} s", WAIT.as_secs()));
            }
        };
        match outcome {
            Ok(()) => {
                note(&format!("{}: ready in {} ms", m.key, t0.elapsed().as_millis()));
                if saved().map(|s| s.key) != Some(m.key) {
                    let _ = std::fs::write(saved_path(), m.key);
                }
                return;
            }
            Err(why) => {
                note(&format!("{}: {why}; log {}", m.key, log.display()));
                tried.push(format!("{}: {why}", m.label));
            }
        }
    }
    let last = std::fs::read_to_string(logs_dir().join("crash.log"))
        .ok()
        .and_then(|s| s.rsplit("---- ").next().map(|t| t.lines().take(3).collect::<Vec<_>>().join("\n")))
        .unwrap_or_default();
    message(&format!(
        "Flightroom 4.0 couldn't open a window on this PC.\n\nTried:\n{}\n\n{}\n\nPlease send the files in this folder to Jaewon:\n{}",
        tried.join("\n"),
        last,
        logs_dir().display()
    ));
}

static READY: AtomicBool = AtomicBool::new(false);
static FRAMES: AtomicU32 = AtomicU32::new(0);

/// Called every frame: after a few drawn frames, tells the watcher the window works.
pub fn frame(ctx: &egui::Context) {
    if READY.load(Ordering::Relaxed) {
        return;
    }
    if FRAMES.fetch_add(1, Ordering::Relaxed) < 3 {
        ctx.request_repaint();
        return;
    }
    READY.store(true, Ordering::Relaxed);
    if std::env::var_os(CHILD).is_some() {
        let mut out = std::io::stdout();
        let _ = writeln!(out, "ready");
        let _ = out.flush();
    }
}

/// eframe's graphics setup for a mode; the Develop engine is pointed at the same one.
pub fn wgpu_options(m: Mode) -> egui_wgpu::WgpuConfiguration {
    // The engine (its own device) reads these: same API, same card.
    // SAFETY: called on the main thread before any other thread starts.
    unsafe {
        std::env::set_var("WGPU_BACKEND", match m.key {
            k if k.starts_with("dx12") => "dx12",
            k if k.starts_with("vulkan") => "vulkan",
            "gl" => "gl",
            "metal" => "metal",
            _ => if cfg!(windows) { "dx12" } else { "vulkan" },
        });
        std::env::set_var("WGPU_POWER_PREF", if m.prefer == Prefer::Saving { "low" } else { "high" });
        if m.prefer == Prefer::Software {
            std::env::set_var("FR4_GPU_SOFTWARE", "1");
        }
    }
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = m.backends;
    setup.power_preference = if m.prefer == Prefer::Saving { wgpu::PowerPreference::LowPower } else { wgpu::PowerPreference::HighPerformance };
    setup.native_adapter_selector = Some(Arc::new(move |adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>| pick(m, adapters, surface)));
    egui_wgpu::WgpuConfiguration { wgpu_setup: setup.into(), ..Default::default() }
}

fn pick(m: Mode, adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>) -> Result<wgpu::Adapter, String> {
    use wgpu::DeviceType as D;
    let rank = |a: &wgpu::Adapter| -> Option<u8> {
        let i = a.get_info();
        if !m.backends.contains(wgpu::Backends::from(i.backend)) {
            return None;
        }
        if let Some(s) = surface {
            if !a.is_surface_supported(s) {
                return None;
            }
        }
        match (m.prefer, i.device_type) {
            (Prefer::Software, D::Cpu) => Some(0),
            (Prefer::Software, _) | (_, D::Cpu) => None,
            (Prefer::Fast, D::DiscreteGpu) | (Prefer::Saving, D::IntegratedGpu) => Some(0),
            (Prefer::Fast, D::IntegratedGpu) | (Prefer::Saving, D::DiscreteGpu) => Some(1),
            _ => Some(2),
        }
    };
    eprintln!("Flightroom {} graphics setup '{}':", env!("CARGO_PKG_VERSION"), m.key);
    for a in adapters {
        let i = a.get_info();
        eprintln!(
            "  {} | {:?} {:?} | driver {} {} | usable here: {}",
            i.name,
            i.backend,
            i.device_type,
            i.driver,
            i.driver_info,
            rank(a).is_some()
        );
    }
    let best = adapters.iter().filter_map(|a| rank(a).map(|r| (r, a))).min_by_key(|(r, _)| *r).map(|(_, a)| a.clone());
    match best {
        Some(a) => {
            eprintln!("  -> {}", a.get_info().name);
            Ok(a)
        }
        None => Err(format!("no graphics adapter for '{}'", m.key)),
    }
}

/// A plain message box from the system (works with no window and no graphics).
pub fn message(text: &str) {
    note(&text.replace('\n', " | "));
    #[cfg(windows)]
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (t, c) = (w(text), w("Flightroom 4.0"));
        MessageBoxW(None, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), MB_OK | MB_ICONERROR);
    }
    // Its own small program, so it still shows while this one is going down.
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("osascript")
        .args(["-e", "on run a", "-e", "display dialog (item 1 of a) with title \"Flightroom 4.0\" buttons {\"OK\"} default button 1 with icon stop", "-e", "end run", text])
        .stdout(Stdio::null())
        .spawn();
    #[cfg(not(windows))]
    eprintln!("{text}");
}
