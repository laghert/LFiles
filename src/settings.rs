use crate::scanner::SortKey;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub view_mode: String,
    pub show_hidden: bool,
    pub sort_key: String,
    pub sort_reverse: bool,
    pub window_width: i32,
    pub window_height: i32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            view_mode: "list".to_string(),
            show_hidden: false,
            sort_key: "name".to_string(),
            sort_reverse: false,
            window_width: 1200,
            window_height: 760,
        }
    }
}

impl AppSettings {
    pub fn sort_key_enum(&self) -> SortKey {
        match self.sort_key.as_str() {
            "size" => SortKey::Size,
            "type" => SortKey::Type,
            "date" => SortKey::Date,
            _ => SortKey::Name,
        }
    }

    pub fn set_sort_key(&mut self, key: SortKey) {
        self.sort_key = match key {
            SortKey::Name => "name",
            SortKey::Size => "size",
            SortKey::Type => "type",
            SortKey::Date => "date",
        }
        .to_string();
    }
}

fn settings_path() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("lfiles").join("settings.json")
}

pub fn load() -> AppSettings {
    let Ok(raw) = fs::read_to_string(settings_path()) else {
        return AppSettings::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save(s: &AppSettings) {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}
