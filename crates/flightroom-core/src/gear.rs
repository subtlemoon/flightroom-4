//! Your gear, groups and kits (3.x store.js + remote.js). The state is 3.x's
//! "gearcheck-v1" JSON as it is, so it comes over from 3.x unchanged; the gear
//! catalog and the monthly news are 3.x's catalog.json and news.json, fetched
//! from GitHub (the same files 3.x reads) with the copies built in as fallback.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const CATALOG_URL: &str = "https://raw.githubusercontent.com/subtlemoon/Flightroom/main/catalog.json";
pub const NEWS_URL: &str = "https://raw.githubusercontent.com/subtlemoon/Flightroom/main/news.json";
const BUILT_CATALOG: &str = include_str!("../data/catalog.json");
const BUILT_NEWS: &str = include_str!("../data/news.json");
const SEED_GROUPS: &str = include_str!("../data/seed_groups.json");
pub const ACCESSORY_CATEGORIES: [&str; 9] = ["Adapter", "Battery", "Memory card", "Filter", "Flash", "Microphone", "Gimbal", "Tripod", "Other"];
pub const MOUNTS: [&str; 9] = ["Sony E", "Canon RF", "Canon EF", "Nikon Z", "Nikon F", "Fujifilm X", "L-Mount", "Fujifilm G", "Micro Four Thirds"];
pub const SENSORS: [&str; 5] = ["Medium Format", "Full Frame", "APS-C", "Super 35", "Micro Four Thirds"];
pub const CARD_TYPES: [&str; 6] = ["SD", "CFexpress A", "CFexpress B", "XQD", "CFast 2.0", "microSD"];
pub const F_TYPES: [&str; 7] = ["AF-S", "AF-P", "AF-I", "AF-D", "AF", "AI-S", "AI"];

pub fn valid_catalog(c: &Value) -> bool {
    c["gear"].as_array().is_some_and(|g| {
        !g.is_empty() && g.iter().all(|x| x["id"].is_string() && ["body", "lens", "accessory"].contains(&x["type"].as_str().unwrap_or("")))
    }) && c["myGear"].is_array()
        && c["myGroups"].is_array()
}

pub fn valid_news(n: &Value) -> bool {
    n["months"].as_array().is_some_and(|m| m.iter().all(|x| x["id"].is_string() && x["title"].is_string() && x["items"].is_array()))
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// The gear pages' data: your state, the catalog and the news.
pub struct Gear {
    dir: PathBuf,
    pub state: Value,
    pub catalog: Value,
    pub news: Value,
    /// Every item: the catalog's (with your edits) then your own, as 3.x lists them.
    pub all: Vec<Value>,
}

impl Gear {
    /// Loads from `dir` (4.0's data folder). On the first start your 3.x gear,
    /// groups and kits come over from `from3` (3.x's stored values), if any.
    pub fn load(dir: &Path, from3: Option<&std::collections::HashMap<String, String>>) -> Gear {
        let catalog = read_json(&dir.join("gear-catalog.json"))
            .or_else(|| from3.and_then(|m| m.get("gearcheck-catalog")).and_then(|t| serde_json::from_str(t).ok()))
            .filter(valid_catalog)
            .unwrap_or_else(|| serde_json::from_str(BUILT_CATALOG).unwrap());
        let news = read_json(&dir.join("gear-news.json"))
            .or_else(|| from3.and_then(|m| m.get("gearcheck-news")).and_then(|t| serde_json::from_str(t).ok()))
            .filter(valid_news)
            .unwrap_or_else(|| serde_json::from_str(BUILT_NEWS).unwrap());
        let mut state = initial();
        let saved = read_json(&dir.join("gear.json")).or_else(|| from3.and_then(|m| m.get("gearcheck-v1")).and_then(|t| serde_json::from_str(t).ok()));
        if let Some(Value::Object(o)) = saved {
            for (k, v) in o {
                state[k] = v;
            }
        }
        let mut g = Gear { dir: dir.to_path_buf(), state, catalog, news, all: Vec::new() };
        g.seed_owned();
        g.rebuild();
        g.save();
        g
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(b) = serde_json::to_vec(&self.state) {
            let _ = crate::library::atomic_write(&self.dir.join("gear.json"), &b);
        }
    }

    /// A newer catalog (from GitHub): kept for next time and used now.
    pub fn set_catalog(&mut self, c: Value) {
        if !valid_catalog(&c) {
            return;
        }
        if let Ok(b) = serde_json::to_vec(&c) {
            let _ = crate::library::atomic_write(&self.dir.join("gear-catalog.json"), &b);
        }
        self.catalog = c;
        self.seed_owned();
        self.rebuild();
        self.save();
    }

    pub fn set_news(&mut self, n: Value) {
        if !valid_news(&n) {
            return;
        }
        if let Ok(b) = serde_json::to_vec(&n) {
            let _ = crate::library::atomic_write(&self.dir.join("gear-news.json"), &b);
        }
        self.news = n;
    }

    /// Jaewon's own gear and kit groups join once, so removing them later sticks (store.js seedOwned).
    fn seed_owned(&mut self) {
        let my_gear: Vec<String> = strs(&self.catalog["myGear"]);
        let my_groups: Vec<Value> = self.catalog["myGroups"].as_array().cloned().unwrap_or_default();
        let s = &mut self.state;
        let seeded = strs(&s["seededOwned"]);
        let fresh: Vec<String> = my_gear.into_iter().filter(|id| !seeded.contains(id)).collect();
        let seeded_groups = strs(&s["seededGroups"]);
        let groups = s["groups"].as_array().cloned().unwrap_or_default();
        let new_groups: Vec<Value> = my_groups
            .iter()
            .filter(|g| {
                let id = g["id"].as_str().unwrap_or("");
                !seeded_groups.iter().any(|x| x == id) && !groups.iter().any(|x| x["id"] == g["id"])
            })
            .cloned()
            .collect();
        let defs: Vec<Value> = my_groups.iter().flat_map(|g| g["presets"].as_array().cloned().unwrap_or_default()).collect();
        let groups: Vec<Value> = groups
            .into_iter()
            .map(|mut g| {
                if let Some(ps) = g["presets"].as_array_mut() {
                    for p in ps {
                        let Some(def) = defs.iter().find(|d| d["id"] == p["id"]) else { continue };
                        if fresh.is_empty() {
                            continue;
                        }
                        for k in ["bodyIds", "lensIds", "accessoryIds"] {
                            let mut have = strs(&p[k]);
                            for id in strs(&def[k]) {
                                if fresh.contains(&id) && !have.contains(&id) {
                                    have.push(id);
                                }
                            }
                            p[k] = json!(have);
                        }
                    }
                }
                g
            })
            .collect();
        let mut owned = strs(&s["owned"]);
        for id in &fresh {
            if !owned.contains(id) {
                owned.push(id.clone());
            }
        }
        let mut all_seeded = seeded;
        all_seeded.extend(fresh);
        let mut sg = seeded_groups;
        for g in &my_groups {
            let id = g["id"].as_str().unwrap_or("").to_string();
            if !sg.contains(&id) {
                sg.push(id);
            }
        }
        s["owned"] = json!(owned);
        s["seededOwned"] = json!(all_seeded);
        s["groups"] = Value::Array(new_groups.into_iter().chain(groups).collect());
        s["seededGroups"] = json!(sg);
    }

    /// Rebuilds `all` after the catalog or your edits change.
    pub fn rebuild(&mut self) {
        let empty = Map::new();
        let ov = self.state["overrides"].as_object().unwrap_or(&empty);
        let mut all: Vec<Value> = self.catalog["gear"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|g| {
                        let mut g = g.clone();
                        if let Some(Value::Object(o)) = ov.get(g["id"].as_str().unwrap_or("")) {
                            for (k, v) in o {
                                g[k] = v.clone();
                            }
                        }
                        g["builtIn"] = json!(true);
                        g
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(c) = self.state["custom"].as_object() {
            for g in c.values() {
                let mut g = g.clone();
                g["builtIn"] = json!(false);
                all.push(g);
            }
        }
        self.all = all;
    }

    pub fn item(&self, id: &str) -> Option<&Value> {
        self.all.iter().find(|g| g["id"] == id)
    }

    pub fn owned(&self) -> Vec<String> {
        strs(&self.state["owned"])
    }

    pub fn is_owned(&self, id: &str) -> bool {
        self.state["owned"].as_array().is_some_and(|a| a.iter().any(|x| x == id))
    }

    pub fn toggle_owned(&mut self, id: &str) {
        let mut o = self.owned();
        if let Some(i) = o.iter().position(|x| x == id) {
            o.remove(i);
        } else {
            o.push(id.into());
        }
        self.state["owned"] = json!(o);
        self.save();
    }

    /// The editing apps the kits are checked against.
    pub fn apps(&self) -> Vec<String> {
        let a = strs(&self.state["settings"]["apps"]);
        if self.state["settings"]["apps"].is_array() {
            a
        } else {
            crate::compat::EDITING_APPS.iter().map(|x| x.0.to_string()).collect()
        }
    }

    pub fn set_apps(&mut self, apps: Vec<String>) {
        self.state["settings"]["apps"] = json!(apps);
        self.save();
    }

    /// A built-in item's edits are kept apart (Reset specs undoes them); your own items change in place.
    pub fn save_item(&mut self, mut item: Value) {
        if let Some(o) = item.as_object_mut() {
            o.remove("builtIn");
        }
        let id = item["id"].as_str().unwrap_or("").to_string();
        let built = self.catalog["gear"].as_array().is_some_and(|a| a.iter().any(|g| g["id"] == id));
        let key = if built { "overrides" } else { "custom" };
        if !self.state[key].is_object() {
            self.state[key] = json!({});
        }
        self.state[key][&id] = item;
        self.rebuild();
        self.save();
    }

    pub fn has_override(&self, id: &str) -> bool {
        self.state["overrides"].get(id).is_some()
    }

    pub fn reset_item(&mut self, id: &str) {
        if let Some(o) = self.state["overrides"].as_object_mut() {
            o.remove(id);
        }
        self.rebuild();
        self.save();
    }

    pub fn delete_item(&mut self, id: &str) {
        if let Some(o) = self.state["custom"].as_object_mut() {
            o.remove(id);
        }
        let o: Vec<String> = self.owned().into_iter().filter(|x| x != id).collect();
        self.state["owned"] = json!(o);
        self.each_kit(|p| {
            for k in ["bodyIds", "lensIds", "accessoryIds"] {
                let v: Vec<String> = strs(&p[k]).into_iter().filter(|x| x != id).collect();
                p[k] = json!(v);
            }
        });
        self.rebuild();
        self.save();
    }

    pub fn set_firmware(&mut self, id: &str, fw: &str) {
        if self.state["custom"].get(id).is_some() {
            self.state["custom"][id]["firmware"] = json!(fw);
            if let Some(o) = self.state["overrides"].as_object_mut() {
                o.remove(id);
            }
        } else {
            if !self.state["overrides"].is_object() {
                self.state["overrides"] = json!({});
            }
            if !self.state["overrides"][id].is_object() {
                self.state["overrides"][id] = json!({});
            }
            self.state["overrides"][id]["firmware"] = json!(fw);
        }
        self.rebuild();
        self.save();
    }

    fn each_kit(&mut self, mut f: impl FnMut(&mut Value)) {
        if let Some(gs) = self.state["groups"].as_array_mut() {
            for g in gs {
                if let Some(ps) = g["presets"].as_array_mut() {
                    for p in ps {
                        f(p);
                    }
                }
            }
        }
    }

    pub fn groups(&self) -> &[Value] {
        self.state["groups"].as_array().map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn group_mut(&mut self, gid: &str) -> Option<&mut Value> {
        self.state["groups"].as_array_mut()?.iter_mut().find(|g| g["id"] == gid)
    }

    pub fn kit_mut(&mut self, gid: &str, kid: &str) -> Option<&mut Value> {
        self.group_mut(gid)?["presets"].as_array_mut()?.iter_mut().find(|p| p["id"] == kid)
    }

    pub fn add_group(&mut self, name: &str, color: &str) -> String {
        let id = uid("g");
        if !self.state["groups"].is_array() {
            self.state["groups"] = json!([]);
        }
        self.state["groups"].as_array_mut().unwrap().push(json!({ "id": id, "name": name, "color": color, "presets": [] }));
        self.save();
        id
    }

    pub fn delete_group(&mut self, gid: &str) {
        if let Some(a) = self.state["groups"].as_array_mut() {
            a.retain(|g| g["id"] != gid);
        }
        self.save();
    }

    pub fn add_kit(&mut self, gid: &str, name: &str) -> Option<String> {
        let id = uid("p");
        let g = self.group_mut(gid)?;
        g["presets"].as_array_mut()?.push(json!({ "id": id, "name": name, "bodyIds": [], "lensIds": [], "accessoryIds": [], "notes": "" }));
        self.save();
        Some(id)
    }

    pub fn duplicate_kit(&mut self, gid: &str, kid: &str) {
        let Some(g) = self.group_mut(gid) else { return };
        let Some(ps) = g["presets"].as_array_mut() else { return };
        if let Some(p) = ps.iter().find(|p| p["id"] == kid).cloned() {
            let mut c = p;
            c["id"] = json!(uid("p"));
            c["name"] = json!(format!("{} (copy)", c["name"].as_str().unwrap_or("")));
            ps.push(c);
        }
        self.save();
    }

    pub fn delete_kit(&mut self, gid: &str, kid: &str) {
        if let Some(ps) = self.group_mut(gid).and_then(|g| g["presets"].as_array_mut()) {
            ps.retain(|p| p["id"] != kid);
        }
        self.save();
    }

    /// The kits an item is in ("Group: Kit").
    pub fn used_in(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        for g in self.groups() {
            for p in g["presets"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                if ["bodyIds", "lensIds", "accessoryIds"].iter().any(|k| p[k].as_array().is_some_and(|a| a.iter().any(|x| x == id))) {
                    out.push(format!("{}: {}", g["name"].as_str().unwrap_or(""), p["name"].as_str().unwrap_or("")));
                }
            }
        }
        out
    }

    /// Whether the newest month of news hasn't been opened yet.
    pub fn news_new(&self) -> bool {
        newest_month(&self.news).is_some_and(|m| self.state["newsSeen"].as_str() != Some(m))
    }

    pub fn mark_news_seen(&mut self) {
        if let Some(m) = newest_month(&self.news).map(String::from) {
            if self.state["newsSeen"].as_str() != Some(&m) {
                self.state["newsSeen"] = json!(m);
                self.save();
            }
        }
    }
}

fn newest_month(n: &Value) -> Option<&str> {
    n["months"].as_array()?.iter().filter_map(|m| m["id"].as_str()).max()
}

fn initial() -> Value {
    json!({
        "custom": {},
        "overrides": {},
        "owned": [],
        "groups": serde_json::from_str::<Value>(SEED_GROUPS).unwrap(),
        "settings": { "apps": ["lightroom", "premiere", "resolve"] },
    })
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// An id like 3.x's uid(): prefix, time and a few random letters.
pub fn uid(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let k = SEQ.fetch_add(1, Ordering::Relaxed) + std::process::id() as u64 * 7919;
    format!("{prefix}-{}{}", base36(ms), base36(k % 1_679_616))
}

fn base36(mut n: u64) -> String {
    let d = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = Vec::new();
    loop {
        s.push(d[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

/// The newest catalog and news from GitHub (None where offline or malformed).
pub fn fetch(agent: &dyn Fn(&str) -> Result<String, String>) -> (Option<Value>, Option<Value>) {
    let get = |u: &str| agent(u).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    (get(CATALOG_URL).filter(valid_catalog), get(NEWS_URL).filter(valid_news))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fr4-gear-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn starts_with_the_seed_groups_and_jaewons_kit() {
        let d = tmp("fresh");
        let g = Gear::load(&d, None);
        let names: Vec<&str> = g.groups().iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names[0], "My kit");
        assert!(names.contains(&"Filming"));
        assert!(g.is_owned("nikon-z7ii"));
        assert!(g.all.len() >= 200);
        // Removing owned gear sticks after a reload.
        let mut g = g;
        g.toggle_owned("nikon-z7ii");
        let g = Gear::load(&d, None);
        assert!(!g.is_owned("nikon-z7ii"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn brings_3x_state_over() {
        let d = tmp("from3");
        let mut m = std::collections::HashMap::new();
        m.insert(
            "gearcheck-v1".to_string(),
            r##"{"owned":["sony-a7iv"],"seededOwned":["nikon-z7ii"],"seededGroups":["g-mine"],"groups":[{"id":"g-x","name":"Weddings","color":"#4dabf7","presets":[]}],"custom":{"custom-1":{"id":"custom-1","type":"lens","brand":"Me","model":"Odd lens","mount":"Sony E"}}}"##.to_string(),
        );
        let g = Gear::load(&d, Some(&m));
        assert!(g.is_owned("sony-a7iv"));
        assert!(!g.is_owned("nikon-z7ii"));
        assert_eq!(g.groups().len(), 1);
        assert_eq!(g.item("custom-1").unwrap()["builtIn"], json!(false));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn edits_to_built_in_gear_can_be_reset() {
        let d = tmp("edit");
        let mut g = Gear::load(&d, None);
        let mut it = g.item("nikon-z7ii").unwrap().clone();
        it["weight"] = json!(700);
        g.save_item(it);
        assert_eq!(g.item("nikon-z7ii").unwrap()["weight"], json!(700));
        g.set_firmware("nikon-z7ii", "1.60");
        assert_eq!(g.item("nikon-z7ii").unwrap()["firmware"], json!("1.60"));
        g.reset_item("nikon-z7ii");
        assert_ne!(g.item("nikon-z7ii").unwrap()["weight"], json!(700));
        let _ = std::fs::remove_dir_all(&d);
    }
}
