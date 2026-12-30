//! The Library's catalog (3.x src-tauri/src/catalog.rs and src/cull/library.js):
//! every photo in the folders you add, with its shooting details, stars and
//! keywords, in one JSON file in the same shape as 3.x's. The photos and their
//! sidecars stay the source of truth: stars and keywords are read again on every refresh.

use crate::library::{self, clean, photo_file, Photo, Photos};
use crate::photolib as lib;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Shot {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub lens: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub taken_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub focal_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub f_number: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exposure: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub iso: Option<f64>,
    #[serde(default)]
    pub orientation: u32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file_rating: Option<i32>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    #[serde(flatten)]
    pub photo: Photo,
    pub folder: String,
    #[serde(flatten)]
    pub shot: Shot,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub cloud: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub path: String,
    #[serde(default)]
    pub subfolders: bool,
    #[serde(default)]
    pub at: u64,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Data {
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub photos: Vec<Entry>,
}

pub fn read(file: &Path) -> Result<Data, String> {
    match fs::read(file) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("The library file can't be read: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Data::default()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn write(file: &Path, d: &Data) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let b = serde_json::to_vec(d).map_err(|e| e.to_string())?;
    library::atomic_write(file, &b).map_err(|e| e.to_string())
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Files Windows keeps only in the cloud (OneDrive "online-only"): reading one downloads it,
/// and the read waits until it has. Cheap to ask: it never downloads anything.
#[cfg(windows)]
pub fn cloud_only(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x40000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
    fs::metadata(p).is_ok_and(|m| m.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0)
}
/// The same on a Mac: files OneDrive or iCloud Drive keeps only online ("dataless").
#[cfg(target_os = "macos")]
pub fn cloud_only(p: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    fs::metadata(p).is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
}
/// Elsewhere (development): a file with a ".online-only" marker beside it stands in for one.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn cloud_only(p: &Path) -> bool {
    let mut m = p.as_os_str().to_owned();
    m.push(".online-only");
    Path::new(&m).exists()
}

pub fn shot_of(info: &lib::PhotoInfo) -> Shot {
    Shot {
        make: info.make.clone(),
        model: info.model.clone(),
        lens: info.lens.clone(),
        taken_at: info.taken_at.clone(),
        focal_length: info.focal_length,
        f_number: info.f_number,
        exposure: info.exposure,
        iso: info.iso,
        orientation: info.orientation,
        file_rating: info.file_rating,
    }
}

/// Reads one folder into entries, keeping the shooting details of files that haven't changed.
fn index_folder(photos: &Photos, folder: &Path, subfolders: bool, old: &HashMap<String, &Entry>) -> Result<Vec<Entry>, String> {
    use rayon::prelude::*;
    let found = library::scan_photos(folder, subfolders)?;
    let root = folder.to_string_lossy().to_string();
    // On the file threads: a slow drive must not hold up the threads photos are developed on.
    Ok(library::file_pool().install(|| found
        .into_par_iter()
        .map(|p| {
            let file = clean(photo_file(&p.id));
            let same = old.get(&p.id).filter(|e| e.photo.size == p.size && e.photo.modified == p.modified && !e.cloud);
            let (shot, cloud) = match same {
                Some(e) => (e.shot.clone(), false),
                None if cloud_only(&file) => (Shot::default(), true),
                None => (photos.info(&file).map(|(_, i)| shot_of(&i)).unwrap_or_default(), false),
            };
            Entry { photo: p, folder: root.clone(), shot, cloud }
        })
        .collect()))
}

/// Adds folders (or reads them again; none: every folder). `progress(folder, done, total)`.
pub fn index(photos: &Photos, d: &mut Data, folders: &[String], subfolders: Option<bool>, mut progress: impl FnMut(&str, usize, usize)) -> Result<(), String> {
    let mut list: Vec<Folder> = if folders.is_empty() {
        d.folders.clone()
    } else {
        folders
            .iter()
            .map(|f| {
                let path = clean(f).to_string_lossy().to_string();
                let had = d.folders.iter().find(|x| x.path.eq_ignore_ascii_case(&path));
                Folder { subfolders: subfolders.unwrap_or(had.is_some_and(|h| h.subfolders)), path, at: 0 }
            })
            .collect()
    };
    list.dedup_by(|a, b| a.path.eq_ignore_ascii_case(&b.path));
    let total = list.len();
    let mut errors = Vec::new();
    for (i, f) in list.iter_mut().enumerate() {
        progress(&f.path, i, total);
        let old: HashMap<String, &Entry> = d.photos.iter().filter(|e| e.folder.eq_ignore_ascii_case(&f.path)).map(|e| (e.photo.id.clone(), e)).collect();
        match index_folder(photos, Path::new(&f.path), f.subfolders, &old) {
            Ok(fresh) => {
                drop(old);
                d.photos.retain(|e| !e.folder.eq_ignore_ascii_case(&f.path));
                d.photos.extend(fresh);
                f.at = now();
            }
            Err(e) => errors.push(format!("{}: {e}", f.path)),
        }
        match d.folders.iter_mut().find(|x| x.path.eq_ignore_ascii_case(&f.path)) {
            Some(x) => *x = f.clone(),
            None => d.folders.push(f.clone()),
        }
    }
    progress("", total, total);
    d.folders.sort_by(|a, b| lib::natural_cmp(&a.path, &b.path));
    if !errors.is_empty() && errors.len() == total {
        return Err(errors.join("; "));
    }
    Ok(())
}

/// Takes a folder (and its photos) out of the catalog. The photos stay where they are.
pub fn remove_folder(d: &mut Data, folder: &str) {
    let path = clean(folder).to_string_lossy().to_string();
    d.folders.retain(|f| !f.path.eq_ignore_ascii_case(&path));
    d.photos.retain(|e| !e.folder.eq_ignore_ascii_case(&path));
}

// --- search, filters and sorting (3.x src/cull/library.js, filter.js) ----------

/// Whether stars `r` show under `filter`: "all" | "rated" | "unrated" | "stars:N+" | "stars:N".
pub fn in_filter(filter: &str, r: i32) -> bool {
    match filter {
        "rated" => r > 0,
        "unrated" => r <= 0,
        _ => match filter.strip_prefix("stars:") {
            Some(s) => {
                let (n, up) = s.strip_suffix('+').map_or((s, false), |n| (n, true));
                match n.parse::<i32>() {
                    Ok(n) if up => r >= n,
                    Ok(n) => r == n,
                    Err(_) => true,
                }
            }
            None => true,
        },
    }
}

/// The star filters the menus offer, as 3.x's STAR_FILTERS.
pub fn star_filters() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = [2, 3, 4].iter().map(|&n| (format!("stars:{n}+"), format!("{} and up", "★".repeat(n)))).collect();
    v.extend((1..=5).map(|n| (format!("stars:{n}"), format!("Only {}", "★".repeat(n)))));
    v
}

pub fn entry_rating(e: &Entry) -> i32 {
    e.photo.rating.or(e.shot.file_rating).unwrap_or(0)
}

pub fn camera_of(s: &Shot) -> String {
    match (&s.make, &s.model) {
        (_, None) => String::new(),
        (Some(make), Some(model)) if !model.to_lowercase().starts_with(&make.split(' ').next().unwrap_or("").to_lowercase()) => format!("{make} {model}"),
        (_, Some(model)) => model.clone(),
    }
}

fn digits(s: &str, at: usize, n: usize) -> Option<i64> {
    let t = s.get(at..at + n)?;
    t.bytes().all(|b| b.is_ascii_digit()).then(|| t.parse().ok()).flatten()
}

/// Days since 1970 to (year, month, day), in UTC.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The date a photo was taken ("YYYY-MM-DD"), else the file's date.
pub fn day_of(e: &Entry) -> String {
    if let Some(t) = &e.shot.taken_at {
        if let (Some(y), Some(m), Some(d)) = (digits(t, 0, 4), digits(t, 5, 2), digits(t, 8, 2)) {
            return format!("{y:04}-{m:02}-{d:02}");
        }
    }
    if e.photo.modified == 0 {
        return String::new();
    }
    let (y, m, d) = civil((e.photo.modified / 86_400_000) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A camera time ("2026:10:17 14:03:22") in ms since 1970 (as if UTC).
pub fn exif_time_ms(t: &str) -> Option<i64> {
    let (y, mo, d, h, mi, s) = (digits(t, 0, 4)?, digits(t, 5, 2)?, digits(t, 8, 2)?, digits(t, 11, 2)?, digits(t, 14, 2)?, digits(t, 17, 2)?);
    Some(((days_from_civil(y, mo, d) * 24 + h) * 60 + mi) * 60_000 + s * 1000)
}

fn time_of(e: &Entry) -> i64 {
    e.shot.taken_at.as_deref().and_then(exif_time_ms).unwrap_or(e.photo.modified as i64)
}

pub fn folder_of(id: &str) -> String {
    let f = photo_file(id).replace('\\', "/");
    f.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_lowercase())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Source {
    All,
    Folder(String),
    Keyword(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct View {
    pub source: Source,
    #[serde(skip)]
    pub q: String,
    pub camera: String,
    pub lens: String,
    pub date: String,
    pub stars: String,
    /// "", "yes" or "no".
    pub edited: String,
    /// "new" | "old" | "name" | "stars".
    pub sort: String,
}

impl Default for View {
    fn default() -> Self {
        View { source: Source::All, q: String::new(), camera: String::new(), lens: String::new(), date: String::new(), stars: "all".into(), edited: String::new(), sort: "new".into() }
    }
}

pub const SORTS: &[(&str, &str)] = &[("new", "Newest first"), ("old", "Oldest first"), ("name", "File name"), ("stars", "Most stars")];

/// The photos a view shows, as indexes into `photos`.
pub fn filter_photos(photos: &[Entry], f: &View) -> Vec<usize> {
    let want_folder = match &f.source {
        Source::Folder(p) => Some(p.replace('\\', "/").to_lowercase()),
        _ => None,
    };
    let kw = match &f.source {
        Source::Keyword(k) => Some(k.to_lowercase()),
        _ => None,
    };
    let words: Vec<String> = f.q.to_lowercase().split_whitespace().map(String::from).collect();
    let mut out: Vec<usize> = (0..photos.len())
        .filter(|&i| {
            let p = &photos[i];
            if let Some(w) = &want_folder {
                let d = folder_of(&p.photo.id);
                if d != *w && !d.starts_with(&format!("{w}/")) {
                    return false;
                }
            }
            if let Some(k) = &kw {
                if !p.photo.keywords.iter().any(|x| x.to_lowercase() == *k) {
                    return false;
                }
            }
            if !f.camera.is_empty() && camera_of(&p.shot) != f.camera {
                return false;
            }
            if !f.lens.is_empty() && p.shot.lens.as_deref().unwrap_or("") != f.lens {
                return false;
            }
            if !f.date.is_empty() && !day_of(p).starts_with(&f.date) {
                return false;
            }
            if !f.stars.is_empty() && f.stars != "all" && !in_filter(&f.stars, entry_rating(p)) {
                return false;
            }
            if (f.edited == "yes" && !p.photo.developed) || (f.edited == "no" && p.photo.developed) {
                return false;
            }
            if !words.is_empty() {
                let mut hay = vec![p.photo.name.clone(), p.folder.clone(), camera_of(&p.shot), p.shot.lens.clone().unwrap_or_default(), day_of(p)];
                hay.extend(p.photo.keywords.iter().cloned());
                let h = hay.join("\n").to_lowercase();
                if !words.iter().all(|w| h.contains(w.as_str())) {
                    return false;
                }
            }
            true
        })
        .collect();
    let name = |a: &Entry, b: &Entry| lib::natural_cmp(&a.photo.name.to_lowercase(), &b.photo.name.to_lowercase()).then(a.photo.copy.unwrap_or(0).cmp(&b.photo.copy.unwrap_or(0)));
    let t: Vec<i64> = photos.iter().map(time_of).collect();
    match f.sort.as_str() {
        "old" => out.sort_by(|&a, &b| t[a].cmp(&t[b]).then_with(|| name(&photos[a], &photos[b]))),
        "name" => out.sort_by(|&a, &b| name(&photos[a], &photos[b])),
        "stars" => out.sort_by(|&a, &b| entry_rating(&photos[b]).cmp(&entry_rating(&photos[a])).then(t[b].cmp(&t[a]))),
        _ => out.sort_by(|&a, &b| t[b].cmp(&t[a]).then_with(|| name(&photos[a], &photos[b]))),
    }
    out
}

/// What the filter menus offer: cameras, lenses, years and months, keywords, each with a count.
#[derive(Default, Debug)]
pub struct Facets {
    pub cameras: Vec<(String, usize)>,
    pub lenses: Vec<(String, usize)>,
    pub dates: Vec<(String, usize)>,
    pub keywords: Vec<(String, usize)>,
}

pub fn facets<'a>(photos: impl IntoIterator<Item = &'a Entry>) -> Facets {
    let mut cams: HashMap<String, usize> = HashMap::new();
    let mut lenses: HashMap<String, usize> = HashMap::new();
    let mut dates: HashMap<String, usize> = HashMap::new();
    let mut kws: HashMap<String, (String, usize)> = HashMap::new();
    let count = |m: &mut HashMap<String, usize>, k: String| {
        if !k.is_empty() {
            *m.entry(k).or_default() += 1;
        }
    };
    for p in photos {
        count(&mut cams, camera_of(&p.shot));
        count(&mut lenses, p.shot.lens.clone().unwrap_or_default());
        let d = day_of(p);
        if d.len() >= 7 {
            count(&mut dates, d[..4].to_string());
            count(&mut dates, d[..7].to_string());
        }
        for k in &p.photo.keywords {
            kws.entry(k.to_lowercase()).or_insert_with(|| (k.clone(), 0)).1 += 1;
        }
    }
    let list = |m: HashMap<String, usize>| {
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    };
    let mut dates: Vec<_> = dates.into_iter().collect();
    dates.sort_by(|a, b| if a.0[..4] == b.0[..4] { a.0.cmp(&b.0) } else { b.0.cmp(&a.0) });
    let mut keywords: Vec<_> = kws.into_values().collect();
    keywords.sort_by_key(|a| a.0.to_lowercase());
    Facets { cameras: list(cams), lenses: list(lenses), dates, keywords }
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

pub fn date_label(d: &str) -> String {
    if d.len() == 4 {
        return d.to_string();
    }
    let m: usize = d.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(1);
    format!("{} {}", MONTHS[(m.clamp(1, 12)) - 1], &d[..4])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn star_filters_match_3x() {
        assert!(in_filter("stars:3+", 4) && !in_filter("stars:3+", 2));
        assert!(in_filter("stars:3", 3) && !in_filter("stars:3", 4));
        assert!(in_filter("rated", 1) && !in_filter("rated", 0) && in_filter("unrated", -1));
        assert_eq!(star_filters().len(), 8);
    }

    #[test]
    fn dates_round_trip() {
        assert_eq!(civil(days_from_civil(2026, 11, 30)), (2026, 11, 30));
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(date_label("2026-11"), "November 2026");
    }

    #[test]
    fn reads_3x_catalog_entries() {
        let j = r#"{"folders":[{"path":"D:\\Shoot","subfolders":true,"at":5}],"photos":[{"id":"D:\\Shoot\\A.NEF","name":"A.NEF","raw":"D:\\Shoot\\A.NEF","jpeg":null,"sidecar":"D:\\Shoot\\A.xmp","ratingIn":"sidecar","rating":3,"developed":false,"size":10,"modified":1,"folder":"D:\\Shoot","make":"NIKON CORPORATION","model":"NIKON Z 7_2","takenAt":"2026:11:01 10:00:00","orientation":1}]}"#;
        let d: Data = serde_json::from_str(j).unwrap();
        assert_eq!(d.photos[0].photo.rating, Some(3));
        assert_eq!(camera_of(&d.photos[0].shot), "NIKON Z 7_2");
        assert_eq!(day_of(&d.photos[0]), "2026-11-01");
        let v = View { source: Source::Folder("d:/shoot".into()), q: "nikon".into(), ..Default::default() };
        assert_eq!(filter_photos(&d.photos, &v), vec![0]);
    }
}
