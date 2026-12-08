use gtk4::gio;
use gtk4::prelude::*;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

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
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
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

pub fn format_date(secs: i64) -> String {
    if secs <= 0 {
        return String::new();
    }
    if let Ok(dt) = gtk4::glib::DateTime::from_unix_local(secs) {
        return dt.format("%Y-%m-%d %H:%M").map(|s| s.to_string()).unwrap_or_default();
    }
    String::new()
}

pub fn entry_from_path(path: &Path) -> Option<FileEntry> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let lmeta = fs::symlink_metadata(path).ok()?;
    let is_symlink = lmeta.file_type().is_symlink();
    let meta = if is_symlink {
        fs::metadata(path).unwrap_or(lmeta)
    } else {
        lmeta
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
        let (ctype, _) = gio::content_type_guess(Some(path), None);
        ctype.to_string()
    };
    let hidden = name.starts_with('.');
    Some(FileEntry {
        name,
        path: path.to_path_buf(),
        is_dir,
        is_symlink,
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
    let mut entries = Vec::new();
    for item in rd.flatten() {
        let path = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if let Some(entry) = entry_from_path(&path) {
            entries.push(entry);
        }
    }
    sort_entries(&mut entries, sort_key, sort_reverse);
    Ok(entries)
}

pub fn sort_entries(entries: &mut [FileEntry], sort_key: SortKey, reverse: bool) {
    entries.sort_by(|a, b| {
        // Folders always first (macOS Finder / Nautilus standard)
        match (a.is_dir, b.is_dir) {
            (true, false) => return std::cmp::Ordering::Less,
            (false, true) => return std::cmp::Ordering::Greater,
            _ => {}
        }
        let ord = match sort_key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Type => a.content_type.cmp(&b.content_type),
            SortKey::Date => a.mtime.cmp(&b.mtime),
        };
        let ord = if ord == std::cmp::Ordering::Equal {
            a.name.to_lowercase().cmp(&b.name.to_lowercase())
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
    while let Ok(Some(info)) = enumerator.next_file(gio::Cancellable::NONE) {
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
        entries.push(FileEntry {
            name: info.display_name().to_string(),
            path,
            is_dir,
            is_symlink: info.file_type() == gio::FileType::SymbolicLink,
            size,
            mtime,
            content_type,
            hidden,
        });
    }
    sort_entries(&mut entries, sort_key, sort_reverse);
    Ok(entries)
}
