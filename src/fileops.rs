use crate::crystalde::IslandProgress;
use crate::scanner::human_size;
use gtk4::gio;
use gtk4::prelude::*;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct TransferResult {
    pub created: Vec<PathBuf>,
    pub moved: Vec<(PathBuf, PathBuf)>,
    pub errors: Vec<String>,
    pub is_move: bool,
}

fn unique_dest(dest_dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let cand = dest_dir.join(name);
    if !cand.exists() {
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
        if !next.exists() {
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
        if meta.is_dir() {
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

fn copy_file_chunked(
    src: &Path,
    dst: &Path,
    done_bytes: &mut u64,
    total_bytes: u64,
    done_files: usize,
    island: &mut IslandProgress,
) -> std::io::Result<()> {
    let mut fin = fs::File::open(src)?;
    let mut fout = fs::File::create(dst)?;
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("...");
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        let n = fin.read(&mut buf)?;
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
    }
    fout.flush()?;
    if let Ok(meta) = fs::metadata(src) {
        let _ = fs::set_permissions(dst, meta.permissions());
    }
    Ok(())
}

fn copy_tree_recursive(
    src: &Path,
    dst: &Path,
    done_bytes: &mut u64,
    total_bytes: u64,
    done_files: &mut usize,
    island: &mut IslandProgress,
) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_tree_recursive(&child_src, &child_dst, done_bytes, total_bytes, done_files, island)?;
        }
    } else {
        copy_file_chunked(src, dst, done_bytes, total_bytes, *done_files, island)?;
        *done_files += 1;
    }
    Ok(())
}

pub fn transfer_sync(sources: &[PathBuf], dest_dir: &Path, is_move: bool) -> TransferResult {
    let mut res = TransferResult {
        created: Vec::new(),
        moved: Vec::new(),
        errors: Vec::new(),
        is_move,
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

    for src in sources {
        let Some(name) = src.file_name().and_then(|n| n.to_str()) else { continue };
        if src.parent() == Some(dest_dir) && is_move {
            continue;
        }
        let is_dir = src.is_dir();
        if is_dir && dest_dir.starts_with(src) {
            res.errors.push(format!("Nie można skopiować „{name}” do samego siebie."));
            continue;
        }
        let dst = unique_dest(dest_dir, name, is_dir);

        if is_move && fs::rename(src, &dst).is_ok() {
            res.created.push(dst.clone());
            res.moved.push((src.clone(), dst));
            done_files += 1;
            continue;
        }

        match copy_tree_recursive(src, &dst, &mut done_bytes, total_bytes, &mut done_files, &mut island) {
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
                res.errors.push(format!("{name}: {e}"));
            }
        }
    }

    let summary = format!("{done_files}/{total_files} ({})", human_size(done_bytes));
    island.finish(&summary);
    res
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

pub fn free_space(path: &Path) -> Option<u64> {
    let f = gio::File::for_path(path);
    let info = f
        .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
        .ok()?;
    Some(info.attribute_uint64("filesystem::free"))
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
