//! Kit compatibility checks (3.x engine/compat.js + data/software.js): lens
//! mounts and adapters, firmware, batteries, cards, filters, hot shoe, audio,
//! gimbal/tripod payload and editing apps. Gear items are 3.x's JSON objects.

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Info,
    Warn,
    Bad,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Bad => "bad",
        }
    }
}

fn worst(levels: impl IntoIterator<Item = Level>) -> Level {
    levels.into_iter().fold(Level::Ok, |a, b| a.max(b))
}

/// Compares dotted version strings: "2.20" vs "3.00".
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let p = |s: &str| -> Vec<i64> { s.split('.').map(js_parse_int).collect() };
    let (pa, pb) = (p(a), p(b));
    for i in 0..pa.len().max(pb.len()) {
        let d = pa.get(i).copied().unwrap_or(0) - pb.get(i).copied().unwrap_or(0);
        if d != 0 {
            return d.cmp(&0);
        }
    }
    std::cmp::Ordering::Equal
}

/// parseInt(n, 10) || 0
fn js_parse_int(s: &str) -> i64 {
    let t = s.trim_start();
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    let v = digits.parse::<i64>().unwrap_or(0);
    if neg {
        -v
    } else {
        v
    }
}

// Field access on 3.x's gear objects.
fn s<'a>(g: &'a Value, k: &str) -> &'a str {
    g.get(k).and_then(Value::as_str).unwrap_or("")
}
fn n(g: &Value, k: &str) -> f64 {
    g.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}
fn has(g: &Value, k: &str) -> bool {
    match g.get(k) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(t)) => !t.is_empty(),
        Some(Value::Number(x)) => x.as_f64().is_some_and(|v| v != 0.0),
        _ => true,
    }
}
fn strs<'a>(g: &'a Value, k: &str) -> Vec<&'a str> {
    g.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
}
fn model(g: &Value) -> &str {
    s(g, "model")
}
/// A number as JavaScript prints it in a template string.
fn js_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}
/// Number.prototype.toFixed: rounds the exact binary value (as Rust's format
/// does; only exact ties differ, and grams / 1000 never makes one).
fn to_fixed(v: f64, d: usize) -> String {
    format!("{v:.d$}")
}

const CROP_SENSORS: [&str; 3] = ["APS-C", "Super 35", "Micro Four Thirds"];

fn af_level(af: &str) -> Level {
    match af {
        "full" | "good" => Level::Ok,
        "none" => Level::Bad,
        _ => Level::Warn,
    }
}
fn af_text(af: &str) -> &'static str {
    match af {
        "full" => "Full autofocus",
        "good" => "Autofocus works",
        "limited" => "Autofocus may be slow or unreliable",
        "mf" => "Manual focus only",
        _ => "Does not work",
    }
}

pub fn adapter_af<'a>(adapter: &'a Value, lens: &Value) -> &'a str {
    if let (Some(by), true) = (adapter.get("afByFType").filter(|v| v.is_object()), has(lens, "fType")) {
        let af = by.get(s(lens, "fType")).and_then(Value::as_str).filter(|t| !t.is_empty()).unwrap_or("mf");
        if af == "full" && has(adapter, "thirdParty") && s(lens, "brand") != s(adapter, "brand") {
            return s(adapter, "thirdParty");
        }
        return af;
    }
    if let Some(af) = adapter.get("afByBrand").and_then(|b| b.get(s(lens, "brand"))).and_then(Value::as_str).filter(|t| !t.is_empty()) {
        return af;
    }
    if has(adapter, "af") {
        return s(adapter, "af");
    }
    "limited"
}

fn coverage_check(body: &Value, lens: &Value) -> (Level, String) {
    let crop_lens = CROP_SENSORS.contains(&s(lens, "coverage"));
    if s(body, "sensor") == "Full Frame" && crop_lens {
        return (Level::Warn, format!("{} lens on a full-frame body: the camera shoots in crop mode (fewer megapixels).", s(lens, "coverage")));
    }
    if CROP_SENSORS.contains(&s(body, "sensor")) && s(lens, "coverage") == "Full Frame" {
        return (Level::Ok, format!("Full-frame lens on a {} body: field of view is cropped (about 1.5×).", s(body, "sensor")));
    }
    (Level::Ok, String::new())
}

#[derive(Clone, Debug, Serialize)]
pub struct LensFit {
    pub level: Level,
    pub label: String,
    pub notes: Vec<String>,
    #[serde(rename = "adapterId", skip_serializing_if = "Option::is_none")]
    pub adapter_id: Option<String>,
}

/// How one lens works on one body, given the adapters in the kit and in the catalog.
pub fn lens_on_body(body: &Value, lens: &Value, kit_adapters: &[&Value], catalog_adapters: &[&Value]) -> LensFit {
    let fit = |level, label: &str, notes: Vec<String>| LensFit { level, label: label.into(), notes, adapter_id: None };
    if has(body, "fixedLens") {
        return fit(Level::Bad, "Built-in lens", vec![format!("{} has a built-in lens and can't take interchangeable lenses.", model(body))]);
    }
    let (cl, cn) = coverage_check(body, lens);
    if s(lens, "mount") == s(body, "mount") {
        let notes = ["Same mount.".to_string(), cn].into_iter().filter(|t| !t.is_empty()).collect();
        return fit(cl, if cl == Level::Ok { "Native fit" } else { "Crop mode" }, notes);
    }
    let fits = |a: &&Value| s(a, "fromMount") == s(lens, "mount") && s(a, "toMount") == s(body, "mount");
    if let Some(adapter) = kit_adapters.iter().find(|a| fits(a)) {
        let af = adapter_af(adapter, lens);
        let level = worst([af_level(af), cl]);
        let mut notes = vec![format!("Via {} {}: {}.", s(adapter, "brand"), model(adapter), af_text(af).to_lowercase())];
        if has(lens, "fType") {
            notes.push(format!("{} lens.", s(lens, "fType")));
        }
        if has(adapter, "thirdParty") && s(lens, "brand") != s(adapter, "brand") {
            notes.push(format!("{} doesn't officially guarantee {} lenses. Keep the lens firmware up to date.", s(adapter, "brand"), s(lens, "brand")));
        }
        if !cn.is_empty() {
            notes.push(cn);
        }
        return LensFit { level, label: af_text(af).into(), notes, adapter_id: Some(s(adapter, "id").into()) };
    }
    let options: Vec<_> = catalog_adapters.iter().filter(|a| fits(a)).collect();
    if !options.is_empty() {
        let names: Vec<String> = options.iter().map(|a| format!("{} {}", s(a, "brand"), model(a))).collect();
        return fit(Level::Warn, "Needs adapter", vec![format!("{} lens on {} body. Add an adapter such as {}.", s(lens, "mount"), s(body, "mount"), names.join(" or "))]);
    }
    fit(Level::Bad, "Incompatible mount", vec![format!("No known adapter from {} to {}.", s(lens, "mount"), s(body, "mount"))])
}

fn slot_accepts(slot: &str, card_type: &str) -> bool {
    slot.split(" / ").any(|x| x == card_type)
}

fn features(body: &Value) -> Vec<&Value> {
    body.get("firmwareFeatures").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default()
}

/// Card check for one body; firmware may unlock a card type.
pub fn card_on_body(body: &Value, card: &Value) -> (Level, String) {
    let ct = s(card, "cardType");
    let slots = strs(body, "cardSlots");
    if slots.iter().any(|sl| slot_accepts(sl, ct)) {
        return (Level::Ok, String::new());
    }
    if ct == "microSD" && slots.iter().any(|sl| slot_accepts(sl, "SD")) {
        return (Level::Warn, "Fits the SD slot with a microSD-to-SD adapter. microSD is usually slower than a full-size SD card.".into());
    }
    if let Some(f) = features(body).into_iter().find(|f| strs(f, "cards").contains(&ct)) {
        return firmware_gate(body, f, Level::Bad);
    }
    (Level::Bad, format!("{} has no {} slot.", model(body), ct))
}

fn firmware_gate(body: &Value, f: &Value, below: Level) -> (Level, String) {
    let (feature, min) = (s(f, "feature"), s(f, "minFirmware"));
    let fw = s(body, "firmware");
    if fw.is_empty() {
        return (Level::Warn, format!("{feature} needs firmware {min} or later. Set your {} firmware version to confirm.", model(body)));
    }
    if compare_versions(fw, min) == std::cmp::Ordering::Less {
        return (below, format!("{feature} needs firmware {min}+, your {} is on {fw}. Update the camera firmware.", model(body)));
    }
    (Level::Ok, format!("{feature}: firmware {fw} meets {min}+."))
}

pub const EDITING_APPS: [(&str, &str, &str); 4] = [
    ("lightroom", "Lightroom Classic", "photo"),
    ("premiere", "Premiere Pro", "video"),
    ("resolve", "DaVinci Resolve (free)", "video"),
    ("resolveStudio", "DaVinci Resolve Studio", "video"),
];

const HEVC_NOTE: &str = "10-bit 4:2:2 H.265 plays far smoother with hardware decoding, which needs Resolve Studio.";
const PRORES_RAW_NOTE: &str = "Resolve has not supported ProRes RAW. Check the latest release notes.";

/// The video formats Flightroom knows, as listed in 3.x's VIDEO_SUPPORT.
pub const VIDEO_FORMATS: [&str; 11] = ["XAVC S", "XAVC HS", "XAVC S-I", "XF-AVC", "H.264", "H.265 (HEVC)", "ProRes 422 HQ", "ProRes RAW", "N-RAW", "Cinema RAW Light", "Blackmagic RAW"];

/// How an editing app handles a camera file format: (status, note).
fn support_for(format: &str, app: &str, photo: bool) -> (&'static str, &'static str) {
    if photo {
        return match (format, app) {
            ("ARW" | "CR3" | "NEF" | "RAF" | "RW2" | "DNG", "lightroom") => ("native", ""),
            _ => ("unknown", ""),
        };
    }
    let all_native = ["premiere", "resolve", "resolveStudio"].contains(&app);
    match format {
        "XAVC S" | "XAVC S-I" | "XF-AVC" | "H.264" | "ProRes 422 HQ" if all_native => ("native", ""),
        "XAVC HS" | "H.265 (HEVC)" => match app {
            "premiere" | "resolveStudio" => ("native", ""),
            "resolve" => ("limited", HEVC_NOTE),
            _ => ("unknown", ""),
        },
        "ProRes RAW" => match app {
            "premiere" => ("native", ""),
            "resolve" | "resolveStudio" => ("none", PRORES_RAW_NOTE),
            _ => ("unknown", ""),
        },
        "N-RAW" => match app {
            "premiere" => ("limited", "Check that your Premiere Pro version lists Nikon N-RAW support."),
            "resolve" | "resolveStudio" => ("native", ""),
            _ => ("unknown", ""),
        },
        "Cinema RAW Light" => match app {
            "premiere" => ("plugin", "Install Canon RAW Plugin for Premiere Pro."),
            "resolve" | "resolveStudio" => ("native", ""),
            _ => ("unknown", ""),
        },
        "Blackmagic RAW" => match app {
            "premiere" => ("plugin", "Install the Blackmagic RAW plugin (part of Blackmagic RAW installer)."),
            "resolve" | "resolveStudio" => ("native", ""),
            _ => ("unknown", ""),
        },
        _ => ("unknown", ""),
    }
}

fn status_text(st: &str) -> &'static str {
    match st {
        "native" => "supported",
        "plugin" => "needs a plugin",
        "limited" => "limited support",
        "none" => "not supported",
        _ => "unknown",
    }
}
fn status_level(st: &str) -> Level {
    match st {
        "native" => Level::Ok,
        "plugin" | "limited" => Level::Warn,
        "none" => Level::Bad,
        _ => Level::Info,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub level: Level,
    pub category: String,
    pub title: String,
    pub detail: String,
    pub resolved: bool,
}

impl Check {
    /// The key a resolved check is remembered by.
    pub fn key(&self) -> String {
        format!("{}|{}", self.category, self.title)
    }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Counts {
    pub ok: usize,
    pub info: usize,
    pub warn: usize,
    pub bad: usize,
}

fn count(checks: &[&Check]) -> Counts {
    let mut c = Counts::default();
    for x in checks {
        match x.level {
            Level::Ok => c.ok += 1,
            Level::Info => c.info += 1,
            Level::Warn => c.warn += 1,
            Level::Bad => c.bad += 1,
        }
    }
    c
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub overall: Level,
    pub checks: Vec<Check>,
    /// body id -> lens id -> fit
    pub matrix: BTreeMap<String, BTreeMap<String, LensFit>>,
    pub counts: Counts,
    /// The heaviest body + lens (+ adapter): (label, grams).
    pub heaviest: Option<(String, f64)>,
    pub resolved_count: usize,
}

/// Checks a kit (3.x checkPreset): `all` is every gear item (catalog order,
/// then your own), `apps` the editing apps to check (None = all).
pub fn check_kit(kit: &Value, all: &[Value], apps: Option<&[String]>) -> Report {
    let gear: HashMap<&str, &Value> = all.iter().map(|g| (s(g, "id"), g)).collect();
    let get = |k: &str| -> Vec<&Value> { strs(kit, k).into_iter().filter_map(|id| gear.get(id).copied()).collect() };
    let (bodies, lenses, accs) = (get("bodyIds"), get("lensIds"), get("accessoryIds"));
    let by_cat = |c: &str| -> Vec<&Value> { accs.iter().copied().filter(|a| s(a, "category") == c).collect() };
    let adapters = by_cat("Adapter");
    let catalog_adapters: Vec<&Value> = all.iter().filter(|g| s(g, "category") == "Adapter").collect();
    let all_apps: Vec<String> = EDITING_APPS.iter().map(|a| a.0.to_string()).collect();
    let apps = apps.unwrap_or(&all_apps);
    let mut checks: Vec<Check> = Vec::new();
    let mut add = |level: Level, category: &str, title: String, detail: String| {
        checks.push(Check { level, category: category.into(), title, detail, resolved: false });
    };

    // Lens mount and adapter firmware
    let mut matrix: BTreeMap<String, BTreeMap<String, LensFit>> = BTreeMap::new();
    for b in &bodies {
        let row = matrix.entry(s(b, "id").into()).or_default();
        for l in &lenses {
            let r = lens_on_body(b, l, &adapters, &catalog_adapters);
            add(r.level, "Lens mount", format!("{} on {}: {}", model(l), model(b), r.label), r.notes.join(" "));
            row.insert(s(l, "id").into(), r);
        }
    }
    if !bodies.is_empty() && lenses.is_empty() && !bodies.iter().all(|b| has(b, "fixedLens")) {
        add(Level::Info, "Lens mount", "No lenses in this preset yet".into(), String::new());
    }
    for a in &adapters {
        let used = bodies.iter().any(|b| s(b, "mount") == s(a, "toMount")) && lenses.iter().any(|l| s(l, "mount") == s(a, "fromMount"));
        if !used {
            add(Level::Info, "Lens mount", format!("{} is not needed by this kit", model(a)), format!("It adapts {} lenses to {} bodies.", s(a, "fromMount"), s(a, "toMount")));
        }
    }

    // Firmware-gated video formats
    for b in &bodies {
        for f in features(b).into_iter().filter(|f| has(f, "formats")) {
            let (lv, note) = firmware_gate(b, f, Level::Warn);
            add(lv, "Firmware", format!("{}: {}", model(b), s(f, "feature")), note);
        }
    }

    // Batteries
    let batteries = by_cat("Battery");
    let also = |b: &Value| -> Vec<(String, String)> {
        b.get("batteryAlso").and_then(Value::as_array).map(|a| a.iter().map(|x| (s(x, "model").to_string(), s(x, "note").to_string())).collect()).unwrap_or_default()
    };
    for bat in &batteries {
        let bm = s(bat, "batteryModel");
        let mut fits = Vec::new();
        for b in &bodies {
            if s(b, "battery") == bm {
                fits.push((b, Level::Ok, String::new()));
            } else if strs(bat, "alsoFits").contains(&s(b, "battery")) {
                fits.push((b, Level::Ok, format!("{bm} also works in place of {}.", s(b, "battery"))));
            } else if let Some((_, note)) = also(b).into_iter().find(|x| x.0 == bm) {
                fits.push((b, Level::Warn, note));
            }
        }
        if fits.is_empty() {
            let detail = bodies.iter().map(|b| format!("{} uses {}.", model(b), s(b, "battery"))).collect::<Vec<_>>().join(" ");
            add(if bodies.is_empty() { Level::Info } else { Level::Bad }, "Power", format!("{} fits no body in this kit", model(bat)), detail);
        }
        for (b, lv, note) in fits {
            add(lv, "Power", format!("{} fits {}", model(bat), model(b)), note);
        }
    }
    for b in &bodies {
        let ok = batteries.iter().any(|bat| {
            let bm = s(bat, "batteryModel");
            bm == s(b, "battery") || strs(bat, "alsoFits").contains(&s(b, "battery")) || also(b).iter().any(|x| x.0 == bm)
        });
        if !ok {
            add(Level::Info, "Power", format!("No spare battery for {}", model(b)), format!("It takes {}.", s(b, "battery")));
        }
    }

    // Memory cards
    let cards = by_cat("Memory card");
    for card in &cards {
        for b in &bodies {
            let (lv, note) = card_on_body(b, card);
            let detail = [note, s(card, "speedNote").to_string()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
            add(lv, "Storage", format!("{} in {}", model(card), model(b)), detail);
        }
    }
    for b in &bodies {
        if !cards.iter().any(|c| card_on_body(b, c).0 != Level::Bad) {
            add(Level::Info, "Storage", format!("No memory card for {}", model(b)), format!("Slots: {}.", strs(b, "cardSlots").join(", ")));
        }
    }

    // Filters: a filter only needs to fit the lenses it is meant for.
    for f in by_cat("Filter") {
        let threaded: Vec<&&Value> = lenses.iter().filter(|l| has(l, "filterThread")).collect();
        if threaded.is_empty() {
            continue;
        }
        let ts = n(f, "threadSize");
        let exact: Vec<_> = threaded.iter().filter(|l| n(l, "filterThread") == ts).collect();
        let step_up: Vec<_> = threaded.iter().filter(|l| n(l, "filterThread") < ts).collect();
        let too_big: Vec<_> = threaded.iter().filter(|l| n(l, "filterThread") > ts).collect();
        let names = |ls: &Vec<&&&Value>| ls.iter().map(|l| format!("{} ({}mm)", model(l), js_num(n(l, "filterThread")))).collect::<Vec<_>>().join(", ");
        let models = |ls: &Vec<&&&Value>| ls.iter().map(|l| model(l).to_string()).collect::<Vec<_>>().join(", ");
        if !exact.is_empty() {
            add(Level::Ok, "Filters", format!("{} fits {}", model(f), models(&exact)), String::new());
        } else if !step_up.is_empty() {
            add(Level::Warn, "Filters", format!("{} needs a step-up ring", model(f)), format!("No lens in this kit has a {}mm thread. Step-up ring needed for {}.", js_num(ts), names(&step_up)));
        } else {
            add(Level::Bad, "Filters", format!("{} fits no lens in this kit", model(f)), format!("It's {}mm; every lens here is larger: {}.", js_num(ts), names(&too_big)));
        }
        if !exact.is_empty() && !step_up.is_empty() {
            add(Level::Info, "Filters", format!("{} on other lenses: step-up ring needed", model(f)), names(&step_up));
        }
        if !exact.is_empty() && !too_big.is_empty() {
            add(Level::Info, "Filters", format!("{} is too small for some lenses", model(f)), names(&too_big));
        }
    }

    // Flash and audio on the hot shoe
    for fl in by_cat("Flash") {
        for b in &bodies {
            if fl.get("shoe") == b.get("shoe") {
                add(Level::Ok, "Hot shoe", format!("{} on {}: full TTL", model(fl), model(b)), String::new());
            } else {
                add(Level::Warn, "Hot shoe", format!("{} on {}: manual flash only", model(fl), model(b)), format!("Flash is built for {}; the body uses {}.", js_str(fl, "shoe"), js_str(b, "shoe")));
            }
        }
    }
    for m in by_cat("Microphone") {
        for b in &bodies {
            if s(m, "connection") == "3.5mm" {
                add(Level::Ok, "Audio", format!("{} on {}", model(m), model(b)), "Connects through the 3.5mm mic input.".into());
            } else if m.get("connection") == b.get("shoe") && b.get("digitalAudio") != Some(&Value::Bool(false)) {
                add(Level::Ok, "Audio", format!("{} on {}", model(m), model(b)), "Digital audio through the shoe, no cable needed.".into());
            } else {
                add(Level::Bad, "Audio", format!("{} does not work with {}", model(m), model(b)), format!("Needs a {} digital audio shoe.", js_str(m, "connection")));
            }
        }
    }

    // Gimbal and tripod payload: heaviest body + lens (+ adapter) in the kit.
    let mut heaviest: Option<(String, f64)> = None;
    for b in &bodies {
        let ls: Vec<Option<&Value>> = if lenses.is_empty() { vec![None] } else { lenses.iter().map(|l| Some(*l)).collect() };
        for l in ls {
            let ad = l.and_then(|l| matrix[s(b, "id")][s(l, "id")].adapter_id.as_deref()).and_then(|id| gear.get(id).copied());
            let label = [Some(model(b)), l.map(model), ad.map(model)].into_iter().flatten().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" + ");
            let w = n(b, "weight") + l.map_or(0.0, |l| n(l, "weight")) + ad.map_or(0.0, |a| n(a, "weight"));
            if heaviest.as_ref().is_none_or(|h| w > h.1) {
                heaviest = Some((label, w));
            }
        }
    }
    for sp in by_cat("Gimbal").into_iter().chain(by_cat("Tripod")) {
        let Some((label, w)) = &heaviest else { continue };
        let max = n(sp, "maxPayload");
        if max == 0.0 {
            continue;
        }
        let pct = w / max;
        let detail = format!("Heaviest setup: {label} ≈ {} kg of {} kg max.", to_fixed(w / 1000.0, 2), to_fixed(max / 1000.0, 1));
        if pct > 1.0 {
            add(Level::Bad, "Support", format!("{} is overloaded", model(sp)), detail);
        } else if pct > 0.85 && s(sp, "category") == "Gimbal" {
            add(Level::Warn, "Support", format!("{} is near its limit", model(sp)), detail);
        } else {
            add(Level::Ok, "Support", format!("{} handles this kit", model(sp)), detail);
        }
    }

    // Editing apps
    for b in &bodies {
        for (id, name, kind) in EDITING_APPS.iter().filter(|a| apps.iter().any(|x| x == a.0)) {
            if *kind == "photo" {
                if !has(b, "rawFormat") {
                    continue;
                }
                let (st, note) = support_for(s(b, "rawFormat"), id, true);
                add(status_level(st), "Editing apps", format!("{name}: {} RAW (.{}) {}", model(b), s(b, "rawFormat"), status_text(st)), note.into());
                continue;
            }
            let formats = strs(b, "videoFormats");
            let results: Vec<(&str, &str, &str)> = formats.iter().map(|f| {
                let (st, note) = support_for(f, id, false);
                (*f, st, note)
            }).collect();
            let native: Vec<_> = results.iter().filter(|r| r.1 == "native").collect();
            let problems: Vec<_> = results.iter().filter(|r| r.1 != "native").collect();
            let mut level = worst(results.iter().map(|r| status_level(r.1)));
            if !native.is_empty() && level == Level::Bad {
                level = Level::Warn;
            }
            let mut detail = if !problems.is_empty() {
                problems.iter().map(|r| format!("{}: {}{}", r.0, status_text(r.1), if r.2.is_empty() { String::new() } else { format!(". {}", r.2) })).collect::<Vec<_>>().join(" ")
            } else {
                format!("Opens {} natively.", formats.join(", "))
            };
            if !problems.is_empty() && !native.is_empty() {
                detail += &format!(" Opens natively: {}.", native.iter().map(|r| r.0).collect::<Vec<_>>().join(", "));
            }
            let title = if !problems.is_empty() {
                format!("{name}: some {} video formats need attention", model(b))
            } else {
                format!("{name}: all {} video formats supported", model(b))
            };
            add(level, "Editing apps", title, detail);
            let mv = s(b, "maxVideo");
            if *id == "resolve" && (mv.starts_with("8K") || mv.starts_with('6')) {
                add(Level::Warn, "Editing apps", format!("DaVinci Resolve (free): {} {} footage", model(b), mv.split(' ').next().unwrap_or("")), "The free version edits and exports up to UHD 4K. Use Resolve Studio for full-resolution timelines.".into());
            }
        }
    }

    let overall = if checks.is_empty() { Level::Info } else { worst(checks.iter().map(|c| c.level)) };
    let counts = count(&checks.iter().collect::<Vec<_>>());
    Report { overall, checks, matrix, counts, heaviest, resolved_count: 0 }
}

/// A missing value prints as "undefined" in 3.x's text.
fn js_str(g: &Value, k: &str) -> String {
    match g.get(k) {
        None => "undefined".into(),
        Some(Value::String(t)) => t.clone(),
        Some(v) => v.to_string(),
    }
}

/// Marks checks resolved by hand ("I have a microSD adapter"): they no longer
/// count as issues or affect the verdict.
pub fn apply_resolved(mut r: Report, keys: &[String]) -> Report {
    if keys.is_empty() {
        return r;
    }
    for c in &mut r.checks {
        if c.level >= Level::Warn && keys.contains(&c.key()) {
            c.resolved = true;
        }
    }
    let active: Vec<&Check> = r.checks.iter().filter(|c| !c.resolved).collect();
    r.overall = if active.is_empty() { Level::Ok } else { worst(active.iter().map(|c| c.level)) };
    r.counts = count(&active);
    r.resolved_count = r.checks.len() - active.len();
    r
}

/// The verdict line of a kit.
pub fn verdict(r: &Report) -> String {
    if r.checks.is_empty() {
        return "Empty kit".into();
    }
    let note = if r.resolved_count > 0 { format!(" ({} resolved)", r.resolved_count) } else { String::new() };
    let pl = |k: usize, one: &str, many: &str| if k == 1 { one.to_string() } else { many.to_string() };
    match r.overall {
        Level::Bad => format!("{} compatibility {} found{note}", r.counts.bad, pl(r.counts.bad, "problem", "problems")),
        Level::Warn => format!("Works, with {} {} to watch{note}", r.counts.warn, pl(r.counts.warn, "thing", "things")),
        _ => format!("Everything works together{note}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        use std::cmp::Ordering::*;
        assert_eq!(compare_versions("2.20", "3.00"), Less);
        assert_eq!(compare_versions("3.10", "3.1"), Greater);
        assert_eq!(compare_versions("1.0", "1"), Equal);
        assert_eq!(compare_versions("1.x", "1.0"), Equal);
    }

    #[test]
    fn to_fixed_rounds_like_javascript() {
        assert_eq!(to_fixed(2.715, 2), "2.71");
        assert_eq!(to_fixed(2.0, 1), "2.0");
        assert_eq!(js_num(77.0), "77");
        assert_eq!(js_num(72.5), "72.5");
    }
}
