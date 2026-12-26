use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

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

static CACHE: OnceLock<RwLock<HashMap<String, Vec<String>>>> = OnceLock::new();

fn cache() -> &'static RwLock<HashMap<String, Vec<String>>> {
    CACHE.get_or_init(|| {
        let map = fs::read_to_string(tags_file())
            .ok()
            .and_then(|raw| serde_json::from_str::<HashMap<String, Vec<String>>>(&raw).ok())
            .unwrap_or_default();
        RwLock::new(map)
    })
}

pub fn load_all() -> HashMap<String, Vec<String>> {
    cache().read().map(|g| g.clone()).unwrap_or_default()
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
    cache()
        .read()
        .ok()
        .and_then(|g| g.get(key.as_ref()).cloned())
        .unwrap_or_default()
}

pub fn toggle_tag(paths: &[PathBuf], tag_key: &str) {
    if tag_info(tag_key).is_none() || paths.is_empty() {
        return;
    }
    let Ok(mut map) = cache().write() else { return };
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
    let Ok(mut map) = cache().write() else { return };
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

pub fn on_rename(old: &Path, new: &Path) {
    let Ok(mut map) = cache().write() else { return };
    let old_key = old.to_string_lossy().to_string();
    let old_prefix = format!("{}/", old_key.trim_end_matches('/'));
    let new_base = new.to_string_lossy().to_string();
    let mut updates: Vec<(String, String, Vec<String>)> = Vec::new();
    for (k, v) in map.iter() {
        if k == &old_key {
            updates.push((k.clone(), new_base.clone(), v.clone()));
        } else if let Some(rel) = k.strip_prefix(&old_prefix) {
            updates.push((k.clone(), format!("{}/{rel}", new_base.trim_end_matches('/')), v.clone()));
        }
    }
    if !updates.is_empty() {
        for (old_k, _, _) in &updates {
            map.remove(old_k);
        }
        for (_, new_k, v) in updates {
            map.insert(new_k, v);
        }
        save_all(&map);
    }
}

pub fn on_remove(path: &Path) {
    let Ok(mut map) = cache().write() else { return };
    let key = path.to_string_lossy().to_string();
    let prefix = format!("{}/", key.trim_end_matches('/'));
    let before = map.len();
    map.retain(|k, _| k != &key && !k.starts_with(&prefix));
    if map.len() != before {
        save_all(&map);
    }
}
