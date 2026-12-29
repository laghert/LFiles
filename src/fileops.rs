use crate::crystalde::IslandProgress;
use crate::scanner::human_size;
use gtk4::gio;
use gtk4::prelude::*;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    Rename,
    Overwrite,
    Skip,
}

#[derive(Debug, Clone)]
pub struct ProgressInfo {
    pub name: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_files: usize,
    pub total_files: usize,
}

#[derive(Debug, Clone)]
pub struct TransferResult {
    pub created: Vec<PathBuf>,
    pub moved: Vec<(PathBuf, PathBuf)>,
    pub errors: Vec<String>,
    pub is_move: bool,
    pub cancelled: bool,
}

fn unique_dest(dest_dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let cand = dest_dir.join(name);
    if fs::symlink_metadata(&cand).is_err() {
        return cand;
    }
    let (stem, ext) = if is_dir {
        (name.to_string(), String::new())
    } else {
        match name.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
            _ => (name.to_string(), String::new()),
        }
    };
    for i in 2..10000 {
        let next = dest_dir.join(format!("{stem} ({i}){ext}"));
        if fs::symlink_metadata(&next).is_err() {
            return next;
        }
    }
    dest_dir.join(format!("{stem}_copy{ext}"))
}

fn measure_paths(sources: &[PathBuf]) -> (u64, usize) {
    let mut total = 0u64;
    let mut files = 0usize;
    let mut stack: Vec<PathBuf> = sources.to_vec();
    while let Some(p) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
        let ft = meta.file_type();
        if ft.is_dir() && !ft.is_symlink() {
            if let Ok(rd) = fs::read_dir(&p) {
                for e in rd.flatten() {
                    stack.push(e.path());
                }
            }
        } else {
            total = total.saturating_add(meta.len());
            files += 1;
        }
    }
    (total, files.max(1))
}

#[allow(clippy::too_many_arguments)]
fn copy_file_chunked(
    src: &Path,
    dst: &Path,
    buf: &mut [u8],
    done_bytes: &mut u64,
    total_bytes: u64,
    done_files: usize,
    total_files: usize,
    island: &mut IslandProgress,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(ProgressInfo),
    last_emit: &mut Instant,
) -> std::io::Result<()> {
    let mut fin = fs::File::open(src)?;
    if fs::symlink_metadata(dst).is_ok() {
        let _ = fs::remove_file(dst);
    }
    let mut fout = fs::File::create(dst)?;
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("...");
    loop {
        wait_while_paused(cancel);
        if cancel.load(Ordering::Relaxed) {
            drop(fout);
            let _ = fs::remove_file(dst);
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "Anulowano przez użytkownika",
            ));
        }
        let n = fin.read(buf)?;
        if n == 0 {
            break;
        }
        fout.write_all(&buf[..n])?;
        *done_bytes = done_bytes.saturating_add(n as u64);
        let frac = if total_bytes > 0 {
            (*done_bytes as f64) / (total_bytes as f64)
        } else {
            1.0
        };
        island.update(name, done_files, frac, false);
        if last_emit.elapsed() >= Duration::from_millis(40) {
            *last_emit = Instant::now();
            on_progress(ProgressInfo {
                name: name.to_string(),
                done_bytes: *done_bytes,
                total_bytes,
                done_files,
                total_files,
            });
        }
    }
    fout.flush()?;
    if let Ok(meta) = fs::metadata(src) {
        let _ = fs::set_permissions(dst, meta.permissions());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn copy_tree_recursive(
    src: &Path,
    dst: &Path,
    buf: &mut [u8],
    done_bytes: &mut u64,
    total_bytes: u64,
    done_files: &mut usize,
    total_files: usize,
    island: &mut IslandProgress,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(ProgressInfo),
    last_emit: &mut Instant,
) -> std::io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "Anulowano przez użytkownika",
        ));
    }
    let meta = fs::symlink_metadata(src)?;
    let ft = meta.file_type();
    if ft.is_symlink() {
        let target = fs::read_link(src)?;
        if fs::symlink_metadata(dst).is_ok() {
            let _ = fs::remove_file(dst);
        }
        std::os::unix::fs::symlink(target, dst)?;
        *done_files += 1;
        return Ok(());
    }
    if ft.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_tree_recursive(
                &child_src,
                &child_dst,
                buf,
                done_bytes,
                total_bytes,
                done_files,
                total_files,
                island,
                cancel,
                on_progress,
                last_emit,
            )?;
        }
    } else {
        copy_file_chunked(
            src,
            dst,
            buf,
            done_bytes,
            total_bytes,
            *done_files,
            total_files,
            island,
            cancel,
            on_progress,
            last_emit,
        )?;
        *done_files += 1;
    }
    Ok(())
}

thread_local! {
    /// Flaga pauzy transferu wykonywanego w tym wątku.
    static PAUSE: std::cell::RefCell<Option<std::sync::Arc<AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

pub fn set_pause_flag(flag: Option<std::sync::Arc<AtomicBool>>) {
    PAUSE.with(|p| *p.borrow_mut() = flag);
}

/// Czeka, dopóki transfer jest wstrzymany; anulowanie przerywa czekanie.
fn wait_while_paused(cancel: &AtomicBool) {
    PAUSE.with(|p| {
        if let Some(flag) = p.borrow().as_ref() {
            while flag.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
}

pub fn transfer_sync(sources: &[PathBuf], dest_dir: &Path, is_move: bool) -> TransferResult {
    let cancel = AtomicBool::new(false);
    transfer_sync_with_options(
        sources,
        dest_dir,
        is_move,
        ConflictPolicy::Rename,
        &cancel,
        |_| {},
    )
}

pub fn transfer_sync_with_options(
    sources: &[PathBuf],
    dest_dir: &Path,
    is_move: bool,
    conflict: ConflictPolicy,
    cancel: &AtomicBool,
    on_progress: impl Fn(ProgressInfo),
) -> TransferResult {
    let mut res = TransferResult {
        created: Vec::new(),
        moved: Vec::new(),
        errors: Vec::new(),
        is_move,
        cancelled: false,
    };

    let (total_bytes, total_files) = measure_paths(sources);
    let mut island = IslandProgress::new(total_bytes, total_files, is_move);
    if island.active {
        let first_name = sources
            .first()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("...");
        island.update(first_name, 0, 0.0, true);
    }

    let mut done_bytes = 0u64;
    let mut done_files = 0usize;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut last_emit = Instant::now() - Duration::from_millis(100);
    let dest_canon = fs::canonicalize(dest_dir).ok();

    for src in sources {
        if cancel.load(Ordering::Relaxed) {
            res.cancelled = true;
            break;
        }
        let Some(name) = src.file_name().and_then(|n| n.to_str()) else { continue };
        let Ok(lmeta) = fs::symlink_metadata(src) else {
            res.errors.push(format!("{name}: nie można odczytać pliku"));
            continue;
        };
        let is_symlink = lmeta.file_type().is_symlink();
        let is_dir = !is_symlink && lmeta.file_type().is_dir();

        if src.parent() == Some(dest_dir) && is_move {
            continue;
        }
        if is_dir {
            let self_copy = match (&dest_canon, fs::canonicalize(src).ok()) {
                (Some(d), Some(s)) => d.starts_with(&s),
                _ => dest_dir.starts_with(src),
            };
            if self_copy {
                res.errors.push(format!("Nie można skopiować „{name}” do samego siebie."));
                continue;
            }
        }

        let candidate = dest_dir.join(name);
        let dst = if fs::symlink_metadata(&candidate).is_ok() {
            match conflict {
                ConflictPolicy::Skip => {
                    done_files += 1;
                    continue;
                }
                ConflictPolicy::Overwrite => {
                    if candidate == *src {
                        done_files += 1;
                        continue;
                    }
                    candidate
                }
                ConflictPolicy::Rename => unique_dest(dest_dir, name, is_dir),
            }
        } else {
            candidate
        };

        on_progress(ProgressInfo {
            name: name.to_string(),
            done_bytes,
            total_bytes,
            done_files,
            total_files,
        });

        if is_move && fs::rename(src, &dst).is_ok() {
            res.created.push(dst.clone());
            res.moved.push((src.clone(), dst));
            done_files += 1;
            continue;
        }

        match copy_tree_recursive(
            src,
            &dst,
            &mut buf,
            &mut done_bytes,
            total_bytes,
            &mut done_files,
            total_files,
            &mut island,
            cancel,
            &on_progress,
            &mut last_emit,
        ) {
            Ok(()) => {
                if is_move {
                    let rm_res = if is_dir {
                        fs::remove_dir_all(src)
                    } else {
                        fs::remove_file(src)
                    };
                    if let Err(e) = rm_res {
                        res.errors.push(format!("{name}: {e}"));
                    } else {
                        res.moved.push((src.clone(), dst.clone()));
                    }
                }
                res.created.push(dst);
            }
            Err(e) => {
                if cancel.load(Ordering::Relaxed) || e.kind() == std::io::ErrorKind::Interrupted {
                    res.cancelled = true;
                    break;
                }
                res.errors.push(format!("{name}: {e}"));
            }
        }
    }

    let summary = format!("{done_files}/{total_files} ({})", human_size(done_bytes));
    island.finish(&summary);
    res
}

pub fn move_or_copy_sync(src: &Path, dst: &Path) -> std::io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) => {
            let Some(parent) = dst.parent() else {
                return Err(e);
            };
            let lmeta = fs::symlink_metadata(src)?;
            let is_dir = !lmeta.file_type().is_symlink() && lmeta.file_type().is_dir();
            let cancel = AtomicBool::new(false);
            let mut buf = vec![0u8; 4 * 1024 * 1024];
            let mut done_bytes = 0u64;
            let mut done_files = 0usize;
            let mut island = IslandProgress::new(0, 1, true);
            let mut last_emit = Instant::now();
            copy_tree_recursive(
                src,
                dst,
                &mut buf,
                &mut done_bytes,
                0,
                &mut done_files,
                1,
                &mut island,
                &cancel,
                &|_| {},
                &mut last_emit,
            )?;
            if is_dir {
                fs::remove_dir_all(src)?;
            } else {
                fs::remove_file(src)?;
            }
            let _ = parent;
            Ok(())
        }
        Err(e) => Err(e),
    }
}

pub fn trash_paths(paths: &[PathBuf]) -> Vec<String> {
    let mut errors = Vec::new();
    for p in paths {
        let f = gio::File::for_path(p);
        if let Err(e) = f.trash(gio::Cancellable::NONE) {
            errors.push(format!("{}: {}", p.display(), e));
        }
    }
    errors
}

fn trash_files_dir() -> PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".local/share/Trash/files")
}

pub fn trash_paths_with_records(paths: &[PathBuf]) -> (Vec<(PathBuf, Option<PathBuf>)>, Vec<String>) {
    let tdir = trash_files_dir();
    let before: std::collections::HashSet<std::ffi::OsString> = fs::read_dir(&tdir)
        .ok()
        .map(|rd| rd.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();

    let mut records = Vec::new();
    let mut errors = Vec::new();
    let mut known = before;

    for p in paths {
        let f = gio::File::for_path(p);
        match f.trash(gio::Cancellable::NONE) {
            Ok(()) => {
                // Find the newly added file in Trash/files corresponding to this item
                let mut found = None;
                if let Some(name) = p.file_name() {
                    let exact = tdir.join(name);
                    if !known.contains(name) && fs::symlink_metadata(&exact).is_ok() {
                        known.insert(name.to_os_string());
                        found = Some(exact);
                    } else if let Ok(rd) = fs::read_dir(&tdir) {
                        for e in rd.flatten() {
                            let fname = e.file_name();
                            if !known.contains(&fname) {
                                known.insert(fname);
                                found = Some(e.path());
                                break;
                            }
                        }
                    }
                }
                records.push((p.clone(), found));
            }
            Err(e) => {
                errors.push(format!("{}: {}", p.display(), e));
            }
        }
    }
    (records, errors)
}

pub fn delete_paths(paths: &[PathBuf]) -> Vec<String> {
    let mut errors = Vec::new();
    for p in paths {
        let r = if p.is_dir() && !p.is_symlink() {
            fs::remove_dir_all(p)
        } else {
            fs::remove_file(p)
        };
        if let Err(e) = r {
            errors.push(format!("{}: {}", p.display(), e));
        }
    }
    errors
}

/// Miejsce, w którym naprawdę leżą dane dla podanego punktu montowania. W systemach atomic `/`
/// to pełny obraz tylko do odczytu, a pliki trafiają na dysk pod `/var`.
pub fn data_mount(path: &Path) -> &Path {
    if path == Path::new("/") && Path::new("/run/ostree-booted").exists() {
        Path::new("/var")
    } else {
        path
    }
}

pub fn free_space(path: &Path) -> Option<u64> {
    let f = gio::File::for_path(data_mount(path));
    let info = f
        .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
        .ok()?;
    Some(info.attribute_uint64("filesystem::free"))
}
