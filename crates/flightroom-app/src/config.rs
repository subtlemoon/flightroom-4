//! 4.0's own settings file (3.x keeps its settings in the window's storage,
//! which 4.0 can't read) and where 4.0 keeps its files: a folder of its own,
//! next to 3.x's, so the two never write over each other.

use flightroom_core::catalog::View;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// 3.x's app id: its data folder is read (never written) to start the Library with 3.x's folders.
const OLD_ID: &str = "com.jaewon.flightroom";
pub const ID: &str = "com.jaewon.flightroom4";

pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("FR4_HOME") {
        return PathBuf::from(d);
    }
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(ID)
}

/// Where the AI models are: 3.x's models folder when 3.x has one (the same
/// files, checked against their hashes, so they download once for both), else
/// 4.0's own. FR4_AI overrides.
pub fn models_dir() -> PathBuf {
    if let Ok(d) = std::env::var("FR4_AI") {
        return PathBuf::from(d);
    }
    if std::env::var("FR4_HOME").is_err() {
        if let Some(old) = dirs::data_local_dir().map(|d| d.join(OLD_ID).join("ai")) {
            if old.is_dir() {
                return old;
            }
        }
    }
    data_dir().join("ai")
}

/// Your looks (.cube files): 3.x's looks folder when it has one (shared), else 4.0's own.
pub fn looks_dir() -> PathBuf {
    if std::env::var("FR4_HOME").is_err() {
        if let Some(old) = dirs::data_local_dir().map(|d| d.join(OLD_ID).join("looks")) {
            if old.is_dir() {
                return old;
            }
        }
    }
    data_dir().join("looks")
}

/// AI Denoise results: 4.0 writes its own, and finds 3.x's too.
pub fn denoise_dirs() -> (PathBuf, Vec<PathBuf>) {
    let mine = data_dir().join("denoise");
    let mut read = vec![mine.clone()];
    if std::env::var("FR4_HOME").is_err() {
        if let Some(old) = dirs::data_local_dir().map(|d| d.join(OLD_ID).join("denoise")) {
            read.push(old);
        }
    }
    (mine, read)
}

/// What the folder list on Culling's home page shows about a folder.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct FolderStats {
    pub photos: usize,
    pub rated: usize,
    pub at: u64,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub tab: String,
    /// Culling's recent folders, newest first.
    pub recent: Vec<String>,
    pub stats: HashMap<String, FolderStats>,
    pub auto_advance: bool,
    pub subfolders: bool,
    /// Culling's order: "name" | "oldest" | "newest" | "largest" | "smallest".
    pub order: String,
    /// Culling's filter: "all" | "rated" | "unrated" | "stars:N+" | "stars:N" | "rejects" (auto-rate's likely rejects).
    pub filter: String,
    /// Percent: 100 = one photo pixel per screen pixel.
    pub zoom: u32,
    pub library: View,
    pub filmstrip: bool,
    /// The left panel (F7): the sidebar, or Develop's masks panel.
    pub sidebar: bool,
    /// Develop's right panel (F8).
    pub panel: bool,
    /// The page Flightroom opens on (3.x Settings > Start page): "last" (where it was left) | "home" | "cull" | "develop" | "library" | "mygear" | "catalog" | "news" | "group:<id>".
    pub start_page: String,
    /// Where it was left, for "last": the photo open in Culling or Develop, and the gear page.
    pub last_photo: String,
    pub last_gear: String,
    /// The window as it was left: size and place (points), maximized, full screen.
    pub window: Option<Window>,
    /// Rating keys (3.x cull/keys.js): stars 1-5, then clear, then zoom.
    pub keys: Vec<String>,
    /// AI grade's options: Subtle 0.6, Normal 1, Strong 1.4; grade the subject; look at the photo first.
    pub mood_strength: f64,
    pub mood_subject: bool,
    pub mood_look: bool,
    /// A Windows notification when an AI job finishes in the background.
    pub ai_notify: bool,
    /// Export: long edge (0 = full size), JPEG quality, folder ("" = "Exported" beside the photos), replace same-named files.
    pub export_edge: u32,
    pub export_quality: u8,
    pub export_dest: String,
    pub export_replace: bool,
    /// Develop: open sections (3.x flightroom-develop-panels), solo mode, and the Vectorscope (open, space, zoom).
    pub dev_open: Vec<String>,
    pub dev_solo: bool,
    pub scope_open: bool,
    pub scope_space: String,
    pub scope_zoom: u32,
    /// Astro's open sections.
    pub astro_open: Vec<String>,
    /// Develop's left panel: Presets and Overlay open.
    pub presets_open: bool,
    /// The profile new photos start with (3.x flightroom-last-profile): the one last picked; "" = not set yet.
    pub start_profile_dev: String,
    pub overlay_open: bool,
    /// Tone curve's Adjust tab (3.x flightroom-curve-mode): parametric, curve, curveR, curveG, curveB.
    pub curve_mode: String,
    /// The crop tool's thirds grid (3.x flightroom-crop-overlay): "always" | "auto" | "never".
    pub crop_overlay: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            tab: "library".into(),
            recent: Vec::new(),
            stats: HashMap::new(),
            auto_advance: false,
            subfolders: false,
            order: "name".into(),
            filter: "all".into(),
            zoom: 100,
            library: View::default(),
            filmstrip: true,
            sidebar: true,
            panel: true,
            start_page: "home".into(),
            last_photo: String::new(),
            last_gear: String::new(),
            window: None,
            keys: default_keys(),
            mood_strength: 1.0,
            mood_subject: true,
            mood_look: true,
            ai_notify: true,
            export_edge: 0,
            export_quality: 92,
            export_dest: String::new(),
            export_replace: false,
            dev_open: vec!["basic".into()],
            dev_solo: false,
            astro_open: vec!["stretch".into(), "nebula".into()],
            scope_open: true,
            scope_space: "srgb".into(),
            scope_zoom: 1,
            presets_open: true,
            start_profile_dev: String::new(),
            overlay_open: false,
            curve_mode: String::new(),
            crop_overlay: "always".into(),
        }
    }
}

/// 3.x's default keys: 1-5 set stars, 0 clears, Space zooms.
pub fn default_keys() -> Vec<String> {
    ["1", "2", "3", "4", "5", "0", "Space"].iter().map(|s| s.to_string()).collect()
}

pub const ZOOM_LEVELS: [u32; 5] = [50, 100, 200, 300, 400];

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Window {
    pub w: f32,
    pub h: f32,
    pub x: f32,
    pub y: f32,
    pub maximized: bool,
    pub fullscreen: bool,
}

impl Config {
    fn file() -> PathBuf {
        data_dir().join("settings.json")
    }

    pub fn load() -> Config {
        std::fs::read(Self::file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(data_dir());
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = flightroom_core::library::atomic_write(&Self::file(), &b);
        }
    }

    pub fn add_recent(&mut self, folder: &str) {
        self.recent.retain(|f| !f.eq_ignore_ascii_case(folder));
        self.recent.insert(0, folder.to_string());
        self.recent.truncate(30);
    }
}

/// The Library's catalog file. On the first start it begins as a copy of 3.x's,
/// so the Library opens with the same folders (3.x's file is only read).
pub fn catalog_file() -> PathBuf {
    let mine = data_dir().join("catalog.json");
    if !mine.exists() && std::env::var("FR4_HOME").is_err() {
        if let Some(old) = dirs::data_local_dir().map(|d| d.join(OLD_ID).join("catalog.json")) {
            if let Ok(b) = std::fs::read(old) {
                let _ = std::fs::create_dir_all(data_dir());
                let _ = flightroom_core::library::atomic_write(&mine, &b);
            }
        }
    }
    mine
}
