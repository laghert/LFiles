use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

pub const FOLDER_COLORS: [(&str, &str, &str); 7] = [
    ("blue", "Niebieski", "folder-blue"),
    ("green", "Zielony", "folder-green"),
    ("orange", "Pomarańczowy", "folder-orange"),
    ("red", "Czerwony", "folder-red"),
    ("yellow", "Żółty", "folder-yellow"),
    ("grey", "Szary", "folder-grey"),
    ("black", "Czarny", "folder-black"),
];

fn colors_file() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("lfiles").join("folder_colors.json")
}

static CACHE: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();

fn cache() -> &'static RwLock<HashMap<String, String>> {
    CACHE.get_or_init(|| {
        let map = fs::read_to_string(colors_file())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        RwLock::new(map)
    })
}

pub fn load_all() -> HashMap<String, String> {
    cache().read().map(|g| g.clone()).unwrap_or_default()
}

fn save_all(map: &HashMap<String, String>) {
    let path = colors_file();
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

pub fn get_icon_name(path: &Path) -> Option<String> {
    let guard = cache().read().ok()?;
    let color = guard.get(path.to_string_lossy().as_ref())?;
    FOLDER_COLORS
        .iter()
        .find(|(k, _, _)| k == color)
        .map(|(_, _, icon)| (*icon).to_string())
}

pub fn paths_with_color(tag_key: &str) -> Vec<PathBuf> {
    let color_key = match tag_key {
        "gray" => "grey",
        other => other,
    };
    let Ok(guard) = cache().read() else {
        return Vec::new();
    };
    guard
        .iter()
        .filter(|(_, c)| c.as_str() == color_key)
        .map(|(p, _)| PathBuf::from(p))
        .filter(|p| p.exists())
        .collect()
}

pub fn set_color(paths: &[PathBuf], color: Option<&str>) {
    let Ok(mut guard) = cache().write() else { return };
    for p in paths {
        let k = p.to_string_lossy().to_string();
        if let Some(c) = color {
            guard.insert(k, c.to_string());
        } else {
            guard.remove(&k);
        }
    }
    save_all(&guard);
}

pub fn on_rename(old: &Path, new: &Path) {
    let Ok(mut guard) = cache().write() else { return };
    let old_prefix = format!("{}/", old.to_string_lossy().trim_end_matches('/'));
    let old_key = old.to_string_lossy().to_string();
    let new_base = new.to_string_lossy().to_string();
    let mut updates: Vec<(String, String, String)> = Vec::new();
    for (k, v) in guard.iter() {
        if k == &old_key {
            updates.push((k.clone(), new_base.clone(), v.clone()));
        } else if let Some(rel) = k.strip_prefix(&old_prefix) {
            updates.push((k.clone(), format!("{}/{rel}", new_base.trim_end_matches('/')), v.clone()));
        }
    }
    if !updates.is_empty() {
        for (old_k, _, _) in &updates {
            guard.remove(old_k);
        }
        for (_, new_k, v) in updates {
            guard.insert(new_k, v);
        }
        save_all(&guard);
    }
}

pub fn on_remove(path: &Path) {
    let Ok(mut guard) = cache().write() else { return };
    let key = path.to_string_lossy().to_string();
    let prefix = format!("{}/", key.trim_end_matches('/'));
    let before = guard.len();
    guard.retain(|k, _| k != &key && !k.starts_with(&prefix));
    if guard.len() != before {
        save_all(&guard);
    }
}
