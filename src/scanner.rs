use gtk4::gio;
use gtk4::prelude::*;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Type,
    Date,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub name_lower: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_broken_symlink: bool,
    pub size: u64,
    pub mtime: i64,
    pub content_type: String,
    pub hidden: bool,
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx + 1 < UNITS.len() {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.1} {}", UNITS[idx])
    }
}

pub fn format_items_pl(count: usize) -> String {
    let rem100 = count % 100;
    let rem10 = count % 10;
    let word = if count == 1 {
        "element"
    } else if (2..=4).contains(&rem10) && !(12..=14).contains(&rem100) {
        "elementy"
    } else {
        "elementów"
    };
    format!("{count} {word}")
}

/// Liczy elementy i łączny rozmiar plików w katalogu (bez podążania za symlinkami
/// i z pominięciem wirtualnych systemów plików). Zwraca `None` po anulowaniu.
pub fn dir_size(path: &Path, cancel: &AtomicBool) -> Option<(usize, u64)> {
    dir_size_progress(path, cancel, |_, _| {})
}

/// Wersja `dir_size` raportująca postęp na żywo co ~120 ms.
pub fn dir_size_progress<F>(path: &Path, cancel: &AtomicBool, mut on_progress: F) -> Option<(usize, u64)>
where
    F: FnMut(usize, u64),
{
    const VIRTUAL_ROOTS: [&str; 3] = ["/proc", "/sys", "/dev"];
    let mut count = 0usize;
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut last_report = Instant::now();
    let mut stack = vec![path.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if VIRTUAL_ROOTS.iter().any(|v| dir == Path::new(v)) {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for item in rd.flatten() {
            seen += 1;
            if seen & 255 == 0 {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                if last_report.elapsed() >= Duration::from_millis(120) {
                    on_progress(count, total);
                    last_report = Instant::now();
                }
            }
            count += 1;
            let p = item.path();
            if let Ok(m) = fs::symlink_metadata(&p) {
                if m.is_dir() {
                    stack.push(p);
                } else {
                    total = total.saturating_add(m.len());
                }
            }
        }
    }
    Some((count, total))
}

pub fn format_date(secs: i64) -> String {
    if secs <= 0 {
        return String::new();
    }
    if let Ok(dt) = gtk4::glib::DateTime::from_unix_local(secs) {
        return dt.format("%Y-%m-%d %H:%M").map(|s| s.to_string()).unwrap_or_default();
    }
    String::new()
}

pub const DATE_GROUPS: [&str; 5] = ["Dzisiaj", "Wczoraj", "Ostatnie 7 dni", "W tym miesiącu", "Starsze"];

/// Numer grupy w `DATE_GROUPS`; `ages` to początki doby dziś, wczoraj i tydzień temu oraz początek miesiąca.
pub fn date_group(mtime: i64, ages: [i64; 4]) -> usize {
    ages.iter().position(|&start| mtime >= start).unwrap_or(4)
}

pub fn date_group_starts() -> [i64; 4] {
    use gtk4::glib::DateTime;
    let Ok(now) = DateTime::now_local() else { return [0; 4] };
    let Ok(today) = DateTime::from_local(now.year(), now.month(), now.day_of_month(), 0, 0, 0.0) else {
        return [0; 4];
    };
    let back = |days: i32| today.add_days(-days).map(|d| d.to_unix()).unwrap_or(0);
    let week = back(6);
    // Początek miesiąca nie może być później niż początek tygodnia, inaczej grupy by się przeplatały.
    let month = back(now.day_of_month() - 1).min(week);
    [today.to_unix(), back(1), week, month]
}

/// Krótka data do listy plików; pełną pokazują właściwości.
pub fn short_date(secs: i64) -> String {
    use gtk4::glib::DateTime;
    let (true, Ok(dt), Ok(now)) = (secs > 0, DateTime::from_unix_local(secs), DateTime::now_local())
    else {
        return String::new();
    };
    let day = |d: &DateTime| d.ymd();
    let fmt = if day(&dt) == day(&now) {
        "dziś, %H:%M"
    } else if now.add_days(-1).is_ok_and(|y| day(&dt) == day(&y)) {
        "wczoraj, %H:%M"
    } else if dt.year() == now.year() {
        "%-d %b"
    } else {
        "%-d %b %Y"
    };
    dt.format(fmt).map(|s| s.to_string()).unwrap_or_default()
}

fn fast_mime_for_path(path: &Path) -> String {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let mime = match ext.to_ascii_lowercase().as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "webp" => Some("image/webp"),
            "gif" => Some("image/gif"),
            "svg" => Some("image/svg+xml"),
            "bmp" => Some("image/bmp"),
            "mp4" | "m4v" => Some("video/mp4"),
            "mkv" => Some("video/x-matroska"),
            "webm" => Some("video/webm"),
            "mov" => Some("video/quicktime"),
            "avi" => Some("video/x-msvideo"),
            "mp3" => Some("audio/mpeg"),
            "flac" => Some("audio/flac"),
            "ogg" | "opus" => Some("audio/ogg"),
            "wav" => Some("audio/wav"),
            "m4a" => Some("audio/mp4"),
            "pdf" => Some("application/pdf"),
            "zip" => Some("application/zip"),
            "7z" => Some("application/x-7z-compressed"),
            "rar" => Some("application/vnd.rar"),
            "tar" => Some("application/x-tar"),
            "gz" => Some("application/gzip"),
            "xz" => Some("application/x-xz"),
            "jar" => Some("application/java-archive"),
            "deb" => Some("application/vnd.debian.binary-package"),
            "txt" | "log" | "conf" | "cfg" | "ini" => Some("text/plain"),
            "md" => Some("text/markdown"),
            "rs" => Some("text/x-rust"),
            "py" => Some("text/x-python"),
            "js" => Some("application/javascript"),
            "ts" => Some("text/typescript"),
            "json" => Some("application/json"),
            "toml" => Some("application/toml"),
            "html" | "htm" => Some("text/html"),
            "css" => Some("text/css"),
            "sh" => Some("application/x-shellscript"),
            _ => None,
        };
        if let Some(m) = mime {
            return m.to_string();
        }
    }
    let (ctype, _) = gio::content_type_guess(Some(path), None);
    ctype.to_string()
}

pub fn entry_from_path(path: &Path) -> Option<FileEntry> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let lmeta = fs::symlink_metadata(path).ok()?;
    let is_symlink = lmeta.file_type().is_symlink();
    let (meta, is_broken_symlink) = if is_symlink {
        match fs::metadata(path) {
            Ok(m) => (m, false),
            Err(_) => (lmeta, true),
        }
    } else {
        (lmeta, false)
    };
    let is_dir = meta.is_dir();
    let size = if is_dir { 0 } else { meta.size() };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let content_type = if is_dir {
        "inode/directory".to_string()
    } else {
        fast_mime_for_path(path)
    };
    let hidden = name.starts_with('.');
    let name_lower = name.to_lowercase();
    Some(FileEntry {
        name,
        name_lower,
        path: path.to_path_buf(),
        is_dir,
        is_symlink,
        is_broken_symlink,
        size,
        mtime,
        content_type,
        hidden,
    })
}

pub fn scan_dir(
    dir: &Path,
    show_hidden: bool,
    sort_key: SortKey,
    sort_reverse: bool,
) -> Result<Vec<FileEntry>, String> {
    let rd = fs::read_dir(dir).map_err(|e| e.to_string())?;
    let mut paths = Vec::new();
    for item in rd.flatten() {
        let name = item.file_name();
        if !show_hidden && name.to_string_lossy().starts_with('.') {
            continue;
        }
        paths.push(item.path());
    }
    let mut entries = if paths.len() > 128 {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 8))
            .unwrap_or(4);
        let chunk_size = (paths.len() + threads - 1) / threads;
        let mut out = Vec::with_capacity(paths.len());
        std::thread::scope(|s| {
            let handles: Vec<_> = paths
                .chunks(chunk_size)
                .map(|chunk| s.spawn(move || chunk.iter().filter_map(|p| entry_from_path(p)).collect::<Vec<_>>()))
                .collect();
            for h in handles {
                if let Ok(part) = h.join() {
                    out.extend(part);
                }
            }
        });
        out
    } else {
        paths.iter().filter_map(|p| entry_from_path(p)).collect()
    };
    sort_entries(&mut entries, sort_key, sort_reverse);
    Ok(entries)
}

pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0;
    let mut j = 0;

    while i < ab.len() && j < bb.len() {
        let ac = ab[i];
        let bc = bb[j];
        if ac.is_ascii_digit() && bc.is_ascii_digit() {
            let i0 = i;
            let j0 = j;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_digits = &ab[i0..i];
            let b_digits = &bb[j0..j];
            let a_trim = a_digits
                .iter()
                .position(|&c| c != b'0')
                .map_or(&b"0"[..], |p| &a_digits[p..]);
            let b_trim = b_digits
                .iter()
                .position(|&c| c != b'0')
                .map_or(&b"0"[..], |p| &b_digits[p..]);
            let ord = a_trim.len().cmp(&b_trim.len()).then_with(|| a_trim.cmp(b_trim));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            let raw_ord = a_digits.len().cmp(&b_digits.len());
            if raw_ord != std::cmp::Ordering::Equal {
                return raw_ord;
            }
        } else {
            let ord = ac.cmp(&bc);
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

pub fn sort_entries(entries: &mut [FileEntry], key: SortKey, reverse: bool) {
    entries.sort_by(|a, b| {
        // Foldery na górze, poza sortowaniem po dacie: tam liczy się sama chronologia.
        if key != SortKey::Date {
            match (a.is_dir, b.is_dir) {
                (true, false) => return std::cmp::Ordering::Less,
                (false, true) => return std::cmp::Ordering::Greater,
                _ => {}
            }
        }
        let ord = match key {
            SortKey::Name => natural_cmp(&a.name_lower, &b.name_lower),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Type => a.content_type.cmp(&b.content_type),
            SortKey::Date => a.mtime.cmp(&b.mtime),
        };
        let ord = if ord == std::cmp::Ordering::Equal {
            natural_cmp(&a.name_lower, &b.name_lower)
        } else {
            ord
        };
        if reverse { ord.reverse() } else { ord }
    });
}

pub fn scan_gio_uri(
    uri: &str,
    show_hidden: bool,
    sort_key: SortKey,
    sort_reverse: bool,
) -> Result<Vec<FileEntry>, String> {
    let root = gio::File::for_uri(uri);
    let enumerator = root
        .enumerate_children(
            "standard::name,standard::display-name,standard::type,standard::size,standard::content-type,time::modified,standard::is-hidden",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .map_err(|e| e.to_string())?;

    let mut entries = Vec::new();
    loop {
        let info = match enumerator.next_file(gio::Cancellable::NONE) {
            Ok(Some(info)) => info,
            Ok(None) => break,
            Err(e) => {
                eprintln!("LFiles: skip GIO entry in {uri}: {e}");
                continue;
            }
        };
        let name = info.name().to_string_lossy().to_string();
        let hidden = info.is_hidden() || name.starts_with('.');
        if !show_hidden && hidden {
            continue;
        }
        let child = root.child(&name);
        let path = child.path().unwrap_or_else(|| PathBuf::from(child.uri().as_str()));
        let is_dir = info.file_type() == gio::FileType::Directory;
        let size = if is_dir { 0 } else { info.size().max(0) as u64 };
        let mtime = info.attribute_uint64("time::modified") as i64;
        let content_type = info
            .content_type()
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                if is_dir {
                    "inode/directory".to_string()
                } else {
                    "application/octet-stream".to_string()
                }
            });
        let display = info.display_name().to_string();
        let name_lower = display.to_lowercase();
        entries.push(FileEntry {
            name: display,
            name_lower,
            path,
            is_dir,
            is_symlink: info.file_type() == gio::FileType::SymbolicLink,
            is_broken_symlink: false,
            size,
            mtime,
            content_type,
            hidden,
        });
    }
    sort_entries(&mut entries, sort_key, sort_reverse);
    Ok(entries)
}

#[cfg(test)]
mod group_tests {
    use super::*;

    #[test]
    fn date_groups_follow_age() {
        let ages = [1000, 900, 400, 100];
        let got: Vec<usize> = [1500, 1000, 950, 500, 200, 50].iter().map(|&t| date_group(t, ages)).collect();
        assert_eq!(got, [0, 0, 1, 2, 3, 4]);
    }
}
