use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub const TAGS: [(&str, &str, &str); 7] = [
    ("red", "Czerwony", "#ff3b30"),
    ("orange", "Pomarańczowy", "#ff9500"),
    ("yellow", "Żółty", "#ffcc00"),
    ("green", "Zielony", "#34c759"),
    ("blue", "Niebieski", "#007aff"),
    ("purple", "Fioletowy", "#af52de"),
    ("gray", "Szary", "#8e8e93"),
];

pub fn tag_info(key: &str) -> Option<(&'static str, &'static str)> {
    TAGS.iter().find(|(k, _, _)| *k == key).map(|(_, l, c)| (*l, *c))
}

fn tags_file() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("lfiles").join("tags.json")
}

pub fn load_all() -> HashMap<String, Vec<String>> {
    let path = tags_file();
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, Vec<String>>>(&raw).unwrap_or_default()
}

fn save_all(map: &HashMap<String, Vec<String>>) {
    let path = tags_file();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(data) = serde_json::to_string_pretty(map) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, data).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}

pub fn get_tags(path: &Path) -> Vec<String> {
    let key = path.to_string_lossy();
    load_all().get(key.as_ref()).cloned().unwrap_or_default()
}

pub fn toggle_tag(paths: &[PathBuf], tag_key: &str) {
    if tag_info(tag_key).is_none() || paths.is_empty() {
        return;
    }
    let mut map = load_all();
    let all_have = paths.iter().all(|p| {
        map.get(p.to_string_lossy().as_ref())
            .is_some_and(|v| v.iter().any(|t| t == tag_key))
    });
    for p in paths {
        let k = p.to_string_lossy().to_string();
        let entry = map.entry(k.clone()).or_default();
        if all_have {
            entry.retain(|t| t != tag_key);
        } else if !entry.iter().any(|t| t == tag_key) {
            entry.push(tag_key.to_string());
        }
        if entry.is_empty() {
            map.remove(&k);
        }
    }
    save_all(&map);
}

pub fn clear_tags(paths: &[PathBuf]) {
    let mut map = load_all();
    let mut changed = false;
    for p in paths {
        if map.remove(p.to_string_lossy().as_ref()).is_some() {
            changed = true;
        }
    }
    if changed {
        save_all(&map);
    }
}

pub fn paths_with_tag(tag_key: &str) -> Vec<PathBuf> {
    load_all()
        .into_iter()
        .filter(|(_, tags)| tags.iter().any(|t| t == tag_key))
        .map(|(p, _)| PathBuf::from(p))
        .filter(|p| p.exists())
        .collect()
}
