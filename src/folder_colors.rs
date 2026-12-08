use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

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

pub fn load_all() -> HashMap<String, String> {
    let Ok(raw) = fs::read_to_string(colors_file()) else {
        return HashMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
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
    let map = load_all();
    let color = map.get(path.to_string_lossy().as_ref())?;
    FOLDER_COLORS
        .iter()
        .find(|(k, _, _)| k == color)
        .map(|(_, _, icon)| (*icon).to_string())
}

pub fn set_color(paths: &[PathBuf], color: Option<&str>) {
    let mut map = load_all();
    for p in paths {
        let k = p.to_string_lossy().to_string();
        if let Some(c) = color {
            map.insert(k, c.to_string());
        } else {
            map.remove(&k);
        }
    }
    save_all(&map);
}
