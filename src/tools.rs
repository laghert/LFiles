use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub struct ArchiveEntry {
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AudioTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub date: String,
}

pub fn is_archive(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    [
        ".7z", ".zip", ".rar", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.zst", ".tzst", ".tar.bz2",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

pub fn is_jar(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
}

pub fn run_jar(path: &Path) -> Result<(), String> {
    let java = crate::crystalde::which("java").ok_or_else(|| "Brak zainstalowanego środowiska Java (java)".to_string())?;
    let mut cmd = Command::new(java);
    cmd.arg("-jar").arg(path);
    if let Some(parent) = path.parent() {
        cmd.current_dir(parent);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn extract_selected_from_archive(
    archive_path: &Path,
    dest_dir: &Path,
    items: &[String],
) -> Result<(), String> {
    let bin = sevenzip().ok_or_else(|| "Brak zainstalowanego 7z / 7zz".to_string())?;
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(bin);
    cmd.arg("x")
        .arg("-y")
        .arg(format!("-o{}", dest_dir.display()))
        .arg(archive_path);
    for it in items {
        cmd.arg(it);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "mp3" | "flac" | "ogg" | "opus" | "m4a" | "wav" | "aac"
            )
        })
}

fn sevenzip() -> Option<&'static str> {
    for bin in ["7zz", "7z", "7za"] {
        if crate::crystalde::which(bin).is_some() {
            return Some(bin);
        }
    }
    None
}

pub fn list_archive(archive_path: &Path) -> Result<Vec<ArchiveEntry>, String> {
    let bin = sevenzip().ok_or_else(|| "Brak zainstalowanego 7z / 7zz".to_string())?;
    let out = Command::new(bin)
        .arg("l")
        .arg("-slt")
        .arg(archive_path)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut entries = Vec::new();
    let mut cur_path = String::new();
    let mut cur_size = 0u64;
    let mut cur_dir = false;
    let mut in_block = false;

    for line in text.lines() {
        if line.is_empty() {
            if in_block && !cur_path.is_empty() {
                entries.push(ArchiveEntry {
                    path: cur_path.clone(),
                    size: cur_size,
                    is_dir: cur_dir,
                });
            }
            cur_path.clear();
            cur_size = 0;
            cur_dir = false;
            in_block = false;
            continue;
        }
        if let Some(v) = line.strip_prefix("Path = ") {
            if v != archive_path.to_string_lossy() {
                cur_path = v.to_string();
                in_block = true;
            }
        } else if let Some(v) = line.strip_prefix("Size = ") {
            cur_size = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("Folder = ") {
            cur_dir = v.trim() == "+";
        }
    }
    if in_block && !cur_path.is_empty() {
        entries.push(ArchiveEntry {
            path: cur_path,
            size: cur_size,
            is_dir: cur_dir,
        });
    }
    Ok(entries)
}

pub fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let bin = sevenzip().ok_or_else(|| "Brak zainstalowanego 7z / 7zz".to_string())?;
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let out = Command::new(bin)
        .arg("x")
        .arg("-y")
        .arg(format!("-o{}", dest_dir.display()))
        .arg(archive_path)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn create_archive(sources: &[PathBuf], output_path: &Path) -> Result<(), String> {
    let bin = sevenzip().ok_or_else(|| "Brak zainstalowanego 7z / 7zz".to_string())?;
    let mut cmd = Command::new(bin);
    cmd.arg("a").arg("-y").arg(output_path);
    for s in sources {
        cmd.arg(s);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn compress_pdf(input: &Path, output: &Path, preset: &str) -> Result<(), String> {
    let gs = crate::crystalde::which("gs").ok_or_else(|| "Brak ghostscript (gs)".to_string())?;
    let out = Command::new(gs)
        .args([
            "-sDEVICE=pdfwrite",
            "-dCompatibilityLevel=1.4",
            &format!("-dPDFSETTINGS=/{preset}"),
            "-dNOPAUSE",
            "-dQUIET",
            "-dBATCH",
            &format!("-sOutputFile={}", output.display()),
        ])
        .arg(input)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn merge_pdfs(inputs: &[PathBuf], output: &Path) -> Result<(), String> {
    let gs = crate::crystalde::which("gs").ok_or_else(|| "Brak ghostscript (gs)".to_string())?;
    let mut cmd = Command::new(gs);
    cmd.args([
        "-dBATCH",
        "-dNOPAUSE",
        "-q",
        "-sDEVICE=pdfwrite",
        &format!("-sOutputFile={}", output.display()),
    ]);
    for p in inputs {
        cmd.arg(p);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn pdf_to_images(input: &Path, dest_dir: &Path) -> Result<(), String> {
    let pdftoppm = crate::crystalde::which("pdftoppm").ok_or_else(|| "Brak pdftoppm (poppler)".to_string())?;
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("page");
    let prefix = dest_dir.join(stem);
    let out = Command::new(pdftoppm)
        .arg("-png")
        .arg(input)
        .arg(&prefix)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn compute_checksums(path: &Path) -> Result<(String, String, String), String> {
    let run = |bin: &str| -> Result<String, String> {
        let out = Command::new(bin).arg(path).output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string())
    };
    Ok((run("md5sum")?, run("sha256sum")?, run("sha512sum")?))
}

pub fn read_audio_tags(path: &Path) -> AudioTags {
    let mut tags = AudioTags::default();
    let Ok(out) = Command::new("ffprobe")
        .args(["-v", "quiet", "-show_entries", "format_tags=title,artist,album,date", "-of", "default=noprint_wrappers=1"])
        .arg(path)
        .output()
    else {
        return tags;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("TAG:title=") {
            tags.title = v.to_string();
        } else if let Some(v) = line.strip_prefix("TAG:artist=") {
            tags.artist = v.to_string();
        } else if let Some(v) = line.strip_prefix("TAG:album=") {
            tags.album = v.to_string();
        } else if let Some(v) = line.strip_prefix("TAG:date=") {
            tags.date = v.to_string();
        }
    }
    tags
}

pub fn write_audio_tags(path: &Path, tags: &AudioTags) -> Result<(), String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("mp3");
    let tmp = path.with_extension(format!("tmp.{ext}"));
    let out = Command::new("ffmpeg")
        .arg("-y")
        .arg("-i")
        .arg(path)
        .args(["-c", "copy"])
        .arg("-metadata")
        .arg(format!("title={}", tags.title))
        .arg("-metadata")
        .arg(format!("artist={}", tags.artist))
        .arg("-metadata")
        .arg(format!("album={}", tags.album))
        .arg("-metadata")
        .arg(format!("date={}", tags.date))
        .arg(&tmp)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        Ok(())
    } else {
        let _ = fs::remove_file(&tmp);
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn read_media_info(path: &Path) -> String {
    let Ok(out) = Command::new("ffprobe")
        .args(["-v", "quiet", "-show_entries", "stream=width,height,codec_name:format=duration,bit_rate", "-of", "default=noprint_wrappers=1"])
        .arg(path)
        .output()
    else {
        return String::new();
    };
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub fn render_pdf_preview(pdf_path: &Path) -> Result<PathBuf, String> {
    let pdftoppm = crate::crystalde::which("pdftoppm").ok_or_else(|| "Brak pdftoppm".to_string())?;
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache")
        })
        .join("lfiles")
        .join("ql");
    fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let prefix = base.join("page");
    let expected = base.join("page-1.png");
    let _ = fs::remove_file(&expected);

    let out = Command::new(pdftoppm)
        .args(["-png", "-f", "1", "-l", "1", "-r", "150", "-singlefile"])
        .arg(pdf_path)
        .arg(&prefix)
        .output()
        .map_err(|e| e.to_string())?;
    let single = base.join("page.png");
    if out.status.success() && single.is_file() {
        Ok(single)
    } else if out.status.success() && expected.is_file() {
        Ok(expected)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn convert_image(
    input: &Path,
    format: &str,
    max_width: Option<u32>,
    rotate_deg: u32,
) -> Result<PathBuf, String> {
    let ffmpeg = crate::crystalde::which("ffmpeg").ok_or_else(|| "Brak ffmpeg".to_string())?;
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let out_path = input
        .parent()
        .unwrap_or(Path::new("/tmp"))
        .join(format!("{stem}_edited.{format}"));

    let mut filters = Vec::new();
    match rotate_deg {
        90 => filters.push("transpose=1".to_string()),
        180 => filters.push("transpose=1,transpose=1".to_string()),
        270 => filters.push("transpose=2".to_string()),
        _ => {}
    }
    if let Some(w) = max_width {
        if w > 0 {
            filters.push(format!("scale={w}:-1:force_original_aspect_ratio=decrease"));
        }
    }

    let mut cmd = Command::new(ffmpeg);
    cmd.arg("-y").arg("-i").arg(input);
    if !filters.is_empty() {
        cmd.arg("-vf").arg(filters.join(","));
    }
    cmd.arg(&out_path);
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(out_path)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn deep_search(root: &Path, query: &str, in_content: bool) -> Vec<PathBuf> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    if in_content {
        if let Some(rg) = crate::crystalde::which("rg") {
            if let Ok(out) = Command::new(rg)
                .args(["--files-with-matches", "-i", "--max-count", "1"])
                .arg(query)
                .arg(root)
                .output()
            {
                return String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .take(200)
                    .map(PathBuf::from)
                    .collect();
            }
        }
    }
    // Recursive filename search (using rg --files if available, or walk)
    if let Some(rg) = crate::crystalde::which("rg") {
        if let Ok(out) = Command::new(rg).arg("--files").arg(root).output() {
            let q = query.to_ascii_lowercase();
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter(|l| {
                    Path::new(l)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.to_ascii_lowercase().contains(&q))
                })
                .take(200)
                .map(PathBuf::from)
                .collect();
        }
    }
    Vec::new()
}
