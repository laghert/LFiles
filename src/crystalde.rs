use serde::Serialize;
use std::env;
use std::fs;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub const LARGE_OP_BYTES: u64 = 50 * 1024 * 1024; // 50 MB
pub const LONG_OP_SECS: f64 = 1.5;

static OP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Default)]
pub struct CrystalTheme {
    pub color_scheme: String,
    pub accent: String,
    pub icon_theme: String,
    pub renderer_profile: String,
    pub tint_alpha: f64,
}

/// Te same wartości co `AccentPreset::hex` w CrystalDE (`crystal-core/src/config.rs`).
pub fn accent_hex(name: &str) -> Option<&'static str> {
    match name {
        "blue" => Some("#3584e4"),
        "indigo" => Some("#5e5ce6"),
        "purple" => Some("#9141ac"),
        "emerald" => Some("#2ec27e"),
        "amber" => Some("#e66100"),
        "rose" => Some("#e01b24"),
        "slate" => Some("#5e6c84"),
        _ => None,
    }
}

pub fn crystalde_config_path() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("crystalde").join("config.toml")
}

pub fn socket_path() -> Option<PathBuf> {
    env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("crystalde.sock"))
}

fn send_raw(data: &[u8]) {
    let Some(sock) = socket_path() else { return };
    if !sock.exists() {
        return;
    }
    if let Ok(mut stream) = UnixStream::connect(sock) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
        let _ = stream.write_all(data);
    }
}

pub fn send_socket_line(line: &str, background: bool) {
    let mut payload = line.to_string();
    if !payload.ends_with('\n') {
        payload.push('\n');
    }
    if background {
        std::thread::spawn(move || send_raw(payload.as_bytes()));
    } else {
        send_raw(payload.as_bytes());
    }
}

pub fn send_jsonl<T: Serialize>(value: &T, background: bool) {
    if let Ok(line) = serde_json::to_string(value) {
        send_socket_line(&line, background);
    }
}

#[derive(Serialize)]
struct ProgressMsg<'a> {
    op: &'static str,
    id: &'a str,
    title: &'a str,
    subtitle: &'a str,
    fraction: f64,
    icon: &'static str,
}

#[derive(Serialize)]
struct ProgressDoneMsg<'a> {
    op: &'static str,
    id: &'a str,
    title: &'a str,
    subtitle: &'a str,
}

#[derive(Serialize)]
struct ToastMsg<'a> {
    op: &'static str,
    title: &'a str,
    subtitle: &'a str,
    icon: &'a str,
}

pub fn send_island_toast(title: &str, subtitle: &str, icon: &str) {
    let msg = ToastMsg {
        op: "toast",
        title,
        subtitle,
        icon,
    };
    send_jsonl(&msg, true);
}

pub struct IslandProgress {
    pub id: String,
    pub total_bytes: u64,
    pub total_files: usize,
    pub is_move: bool,
    pub active: bool,
    started: Instant,
    last_sent: Instant,
    done: bool,
}

impl IslandProgress {
    pub fn new(total_bytes: u64, total_files: usize, is_move: bool) -> Self {
        let seq = OP_SEQ.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        Self {
            id: format!("lfiles-copy-{seq}"),
            total_bytes,
            total_files: total_files.max(1),
            is_move,
            active: total_bytes > LARGE_OP_BYTES,
            started: now,
            last_sent: now - Duration::from_secs(1),
            done: false,
        }
    }

    pub fn update(&mut self, current_name: &str, done_files: usize, fraction: f64, force: bool) {
        if self.done {
            return;
        }
        let now = Instant::now();
        if !self.active {
            if now.duration_since(self.started).as_secs_f64() <= LONG_OP_SECS {
                return;
            }
            self.active = true;
        } else if !force && now.duration_since(self.last_sent) < Duration::from_millis(200) {
            return;
        }
        self.last_sent = now;
        let idx = (done_files + 1).min(self.total_files);
        let title = if self.is_move { "Przenoszenie" } else { "Kopiowanie" };
        let subtitle = format!("{current_name} ({idx}/{})", self.total_files);
        let msg = ProgressMsg {
            op: "progress",
            id: &self.id,
            title,
            subtitle: &subtitle,
            fraction: fraction.clamp(0.0, 1.0),
            icon: "folder-copy-symbolic",
        };
        send_jsonl(&msg, false);
    }

    pub fn finish(&mut self, summary: &str) {
        if self.done {
            return;
        }
        self.done = true;
        if !self.active {
            return;
        }
        let title = if self.is_move {
            "Zakończono przenoszenie"
        } else {
            "Zakończono kopiowanie"
        };
        let msg = ProgressDoneMsg {
            op: "progress_done",
            id: &self.id,
            title,
            subtitle: summary,
        };
        send_jsonl(&msg, false);
    }
}

pub fn read_theme(config_path: Option<&Path>) -> CrystalTheme {
    let path = config_path
        .map(PathBuf::from)
        .unwrap_or_else(crystalde_config_path);
    let Ok(raw) = fs::read_to_string(path) else {
        return CrystalTheme {
            tint_alpha: 0.72,
            ..Default::default()
        };
    };
    let Ok(val) = raw.parse::<toml::Value>() else {
        return CrystalTheme {
            tint_alpha: 0.72,
            ..Default::default()
        };
    };
    let general = val.get("general").and_then(|v| v.as_table());
    let glass = val.get("glass").and_then(|v| v.as_table());
    CrystalTheme {
        color_scheme: general
            .and_then(|t| t.get("color_scheme"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase(),
        accent: general
            .and_then(|t| t.get("accent"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase(),
        icon_theme: general
            .and_then(|t| t.get("icon_theme"))
            .and_then(|v| v.as_str())
            .unwrap_or("WhiteSur-dark")
            .to_string(),
        renderer_profile: general
            .and_then(|t| t.get("renderer_profile"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase(),
        tint_alpha: glass
            .and_then(|t| t.get("tint_alpha"))
            .and_then(|v| v.as_float())
            .unwrap_or(0.72),
    }
}

pub fn which(bin: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let cand = dir.join(bin);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn open_in_terminal(path: &Path) -> bool {
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(env::var_os("HOME").unwrap_or_default()))
    };
    let dir_str = dir.to_string_lossy().to_string();
    let mut cmd = if let Some(ct) = which("crystal-term") {
        let mut c = Command::new(ct);
        c.arg("--working-directory").arg(&dir_str);
        c
    } else if let Some(kitty) = which("kitty") {
        let mut c = Command::new(kitty);
        c.arg("--directory").arg(&dir_str);
        c
    } else {
        return false;
    };
    cmd.current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

pub fn open_in_editor(path: &Path) -> bool {
    let editors = ["zed", "code", "kate", "gnome-text-editor", "gedit", "mousepad", "geany"];
    if let Some(ed) = editors.iter().find_map(|e| which(e)) {
        return Command::new(ed)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok();
    }
    let term = which("crystal-term").or_else(|| which("kitty"));
    let cli_ed = env::var("EDITOR")
        .ok()
        .and_then(|e| which(&e))
        .or_else(|| ["nvim", "vim", "micro", "nano"].iter().find_map(|e| which(e)));
    if let (Some(t), Some(e)) = (term, cli_ed) {
        return Command::new(t)
            .arg("-e")
            .arg(e)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok();
    }
    false
}

pub fn is_wallpaper_image(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp")
}

pub fn update_wallpaper_config(image_path: &Path, config_path: Option<&Path>) -> std::io::Result<PathBuf> {
    let cfg = config_path
        .map(PathBuf::from)
        .unwrap_or_else(crystalde_config_path);
    if let Some(parent) = cfg.parent() {
        fs::create_dir_all(parent)?;
    }
    let escaped = image_path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let new_line = format!("wallpaper = \"{escaped}\"");

    let content = fs::read_to_string(&cfg).unwrap_or_default();
    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();

    let mut in_general = false;
    let mut general_start: Option<usize> = None;
    let mut general_end = lines.len();
    let mut replaced = false;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            if let Some(end) = trimmed.find(']') {
                let sec = trimmed[1..end].trim();
                if in_general {
                    general_end = idx;
                    break;
                }
                if sec == "general" {
                    in_general = true;
                    general_start = Some(idx);
                }
                continue;
            }
        }
        if in_general {
            let lhs = trimmed.split('=').next().unwrap_or("").trim();
            if lhs == "wallpaper" && trimmed.contains('=') {
                lines[idx] = new_line.clone();
                replaced = true;
                break;
            }
        }
    }

    if !replaced {
        if let Some(start) = general_start {
            let mut insert_at = general_end;
            while insert_at > start + 1 && lines[insert_at - 1].trim().is_empty() {
                insert_at -= 1;
            }
            lines.insert(insert_at, new_line);
        } else {
            let mut prefix = vec!["[general]".to_string(), new_line];
            if !lines.is_empty() {
                prefix.push(String::new());
            }
            prefix.extend(lines);
            lines = prefix;
        }
    }

    let mut out = lines.join("\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    let tmp = cfg.with_extension("toml.tmp");
    fs::write(&tmp, out)?;
    fs::rename(&tmp, &cfg)?;
    Ok(cfg)
}

pub fn set_wallpaper(image_path: &Path, config_path: Option<&Path>) -> bool {
    if update_wallpaper_config(image_path, config_path).is_err() {
        return false;
    }
    send_socket_line("reload\n", true);
    let name = image_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Tapeta");
    send_island_toast("Tapeta CrystalDE", name, "preferences-desktop-wallpaper-symbolic");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixListener;

    #[test]
    fn accents_match_the_desktop() {
        for (name, hex) in [
            ("blue", "#3584e4"),
            ("indigo", "#5e5ce6"),
            ("purple", "#9141ac"),
            ("emerald", "#2ec27e"),
            ("amber", "#e66100"),
            ("rose", "#e01b24"),
            ("slate", "#5e6c84"),
        ] {
            assert_eq!(accent_hex(name), Some(hex), "{name}");
        }
    }

    #[test]
    fn test_wallpaper_extensions() {
        assert!(is_wallpaper_image(Path::new("a.png")));
        assert!(is_wallpaper_image(Path::new("b.JPG")));
        assert!(is_wallpaper_image(Path::new("c.webp")));
        assert!(!is_wallpaper_image(Path::new("d.txt")));
    }

    #[test]
    fn test_read_theme_and_update_wallpaper() {
        let dir = env::temp_dir().join(format!("lfiles_rust_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let cfg = dir.join("config.toml");
        fs::write(
            &cfg,
            "[general]\ncolor_scheme = \"dark\"\naccent = \"indigo\"\nrenderer_profile = \"glass\"\n\n[glass]\ntint_alpha = 0.68\n",
        )
        .unwrap();

        let theme = read_theme(Some(&cfg));
        assert_eq!(theme.color_scheme, "dark");
        assert_eq!(theme.accent, "indigo");
        assert_eq!(theme.renderer_profile, "glass");
        assert!((theme.tint_alpha - 0.68).abs() < 0.001);

        update_wallpaper_config(Path::new("/tmp/wall1.png"), Some(&cfg)).unwrap();
        update_wallpaper_config(Path::new("/tmp/wall2.webp"), Some(&cfg)).unwrap();
        let out = fs::read_to_string(&cfg).unwrap();
        assert!(out.contains("wallpaper = \"/tmp/wall2.webp\""));
        assert_eq!(out.matches("wallpaper =").count(), 1);
        assert!(out.contains("[glass]\ntint_alpha = 0.68"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_island_progress_jsonl() {
        let dir = env::temp_dir().join(format!("lfiles_sock_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sock_path = dir.join("crystalde.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let handle = std::thread::spawn(move || {
            let mut msgs = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = String::new();
                stream.read_to_string(&mut buf).unwrap();
                msgs.push(buf);
            }
            msgs
        });

        unsafe { env::set_var("XDG_RUNTIME_DIR", &dir) };
        let mut ip = IslandProgress::new(60 * 1024 * 1024, 2, false);
        ip.update("big.iso", 0, 0.35, true);
        ip.finish("2/2 (60.0 MB)");

        let msgs = handle.join().unwrap();
        assert_eq!(msgs.len(), 2);
        let v1: serde_json::Value = serde_json::from_str(msgs[0].trim()).unwrap();
        let v2: serde_json::Value = serde_json::from_str(msgs[1].trim()).unwrap();
        assert_eq!(v1["op"], "progress");
        assert_eq!(v1["title"], "Kopiowanie");
        assert_eq!(v1["subtitle"], "big.iso (1/2)");
        assert_eq!(v2["op"], "progress_done");
        assert_eq!(v2["title"], "Zakończono kopiowanie");

        let _ = fs::remove_dir_all(&dir);
    }
}
