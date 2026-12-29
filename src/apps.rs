//! Aplikacje: widok zainstalowanych programów i instalacja przez upuszczenie. Całą pracę z
//! pakietami wykonuje `lpm`, a pytanie o odinstalowanie zadaje Amethyst.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Adres widoku „Aplikacje” na pasku i w historii.
pub const LOCATION: &str = "apps:///";

pub fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Applications")
}

pub fn is_appimage(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("appimage"))
}

/// Czy to plik, który umie zainstalować Amethyst.
pub fn is_package(path: &Path) -> bool {
    let name = path.to_string_lossy().to_lowercase();
    [".appimage", ".deb", ".rpm", ".flatpakref", ".exe", ".msi", ".pkg.tar.zst", ".pkg.tar.xz"]
        .iter()
        .any(|s| name.ends_with(s))
}

/// AppImage leżący w `~/Applications` jest już zainstalowany: dwuklik go uruchamia.
pub fn is_installed(path: &Path) -> bool {
    is_appimage(path) && path.parent() == Some(folder().as_path())
}

pub fn run(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_mode(permissions.mode() | 0o100);
    fs::set_permissions(path, permissions)?;
    let mut child = Command::new(path).spawn()?;
    // żeby po zamknięciu programu nie został proces-widmo
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn lpm(args: &[&str]) -> Result<Vec<serde_json::Value>, String> {
    let out = Command::new("lpm")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "Nie znaleziono programu lpm".to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    // `plan` odpowiada jednym dokumentem, instalacja wierszami zdarzeń
    let events = match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(one) => vec![one],
        Err(_) => text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect(),
    };
    if let Some(message) = events.iter().find(|e| e["event"] == "error") {
        return Err(message["message"].as_str().unwrap_or("błąd lpm").to_string());
    }
    if out.status.success() {
        Ok(events)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("błąd lpm").to_string())
    }
}

/// Instaluje AppImage (przeciągnięcie jest zgodą) i zwraca nazwę programu. Plik, który był
/// gdzie indziej, trafia do kosza: program „przeniósł się” do Aplikacji.
pub fn install(source: &Path) -> Result<String, String> {
    let text = source.to_str().ok_or("zła nazwa pliku")?;
    let events = lpm(&["install", text, "--gui", "--json"])?;
    let done = events.iter().find(|e| e["event"] == "done").ok_or("lpm nie potwierdził instalacji")?;
    let stem = done["id"].as_str().and_then(|id| id.strip_prefix("appimage-"));
    if let Some(target) = stem.map(|s| folder().join(format!("{s}.AppImage"))) {
        let moved = target.canonicalize().ok().is_some_and(|t| source.canonicalize().ok() != Some(t));
        if moved {
            use gtk4::prelude::FileExt;
            let _ = gtk4::gio::File::for_path(source).trash(gtk4::gio::Cancellable::NONE);
        }
    }
    Ok(done["name"].as_str().unwrap_or("Program").to_string())
}

/// Po wyrzuceniu do kosza: `lpm` usuwa wpis z menu i z rejestru (pliku już tu nie ma).
pub fn forget(path: &Path) {
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
        let _ = lpm(&["remove", &format!("appimage-{stem}"), "--gui", "--json"]);
    }
}

/// Ikona z wpisu menu, który uruchamia ten plik.
fn menu_icon(path: &Path) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let entry = home
        .join(".local/share/applications")
        .join(format!("lpm-appimage-{}.desktop", path.file_stem()?.to_str()?));
    let text = fs::read_to_string(entry).ok()?;
    let icon = PathBuf::from(text.lines().find_map(|l| l.strip_prefix("Icon="))?);
    icon.is_file().then_some(icon)
}

/// Plik z ikoną AppImage. `lpm` wyjmuje ją bez uruchamiania programu.
pub fn icon(path: &Path) -> Option<PathBuf> {
    menu_icon(path).or_else(|| {
        let events = lpm(&["plan", "install", path.to_str()?, "--json"]).ok()?;
        events.first()?["icon"].as_str().map(PathBuf::from)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_packages() {
        assert!(is_appimage(Path::new("/x/A.AppImage")));
        assert!(is_package(Path::new("a.pkg.tar.zst")) && is_package(Path::new("A.DEB")));
        assert!(!is_package(Path::new("a.tar.gz")));
        assert!(is_installed(&folder().join("A.appimage")));
        assert!(!is_installed(Path::new("/tmp/A.AppImage")));
    }
}
