use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader};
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
    let mut safe_items = Vec::with_capacity(items.len());
    for it in items {
        let p = Path::new(it);
        if it.starts_with('/')
            || p.is_absolute()
            || p.components().any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(format!("Odrzucono niebezpieczną ścieżkę w archiwum: {it}"));
        }
        safe_items.push(it.as_str());
    }
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(bin);
    cmd.arg("x")
        .arg("-y")
        .arg(format!("-o{}", dest_dir.display()))
        .arg(archive_path)
        .arg("--");
    for it in safe_items {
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

/// Wiersze `tar -tv`: prawa, właściciel, rozmiar, data, godzina, nazwa.
fn parse_tar_listing(text: &str) -> Vec<ArchiveEntry> {
    text.lines()
        .filter_map(|line| {
            let mut rest = line;
            let mut fields = [""; 5];
            for field in &mut fields {
                rest = rest.trim_start();
                let end = rest.find(' ')?;
                (*field, rest) = rest.split_at(end);
            }
            let name = rest.strip_prefix(' ')?;
            let is_dir = fields[0].starts_with('d');
            let name = match name.split_once(" -> ") {
                Some((link, _)) if fields[0].starts_with('l') => link,
                _ => name,
            };
            Some(ArchiveEntry {
                path: name.to_string(),
                size: fields[2].parse().unwrap_or(0),
                is_dir,
            })
        })
        .collect()
}

pub fn list_archive(archive_path: &Path) -> Result<Vec<ArchiveEntry>, String> {
    if is_tarball(archive_path) {
        let mut cmd = Command::new("tar");
        cmd.arg("--quoting-style=literal").arg("-tvf").arg(archive_path);
        return run_archiver(cmd, None).map(|text| parse_tar_listing(&text));
    }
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

/// Błąd oznaczający, że archiwum potrzebuje (innego) hasła.
pub const NEEDS_PASSWORD: &str = "needs-password";

/// Skompresowane tar rozpakowuje `tar`: `7z` zdejmuje tylko kompresję i zostawia sam `.tar`.
fn is_tarball(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    [
        ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.zst", ".tzst", ".tar.bz2",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

/// Uruchamia program i podaje hasło na wejściu, żeby nie było widać go w liście procesów.
fn run_archiver(mut cmd: Command, password: Option<&str>) -> Result<String, String> {
    let mut child = cmd
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let (Some(password), Some(mut stdin)) = (password, child.stdin.take()) {
        let _ = std::io::Write::write_all(&mut stdin, format!("{password}\n").as_bytes());
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return Ok(stdout);
    }
    let errors = String::from_utf8_lossy(&out.stderr).into_owned();
    let all = format!("{stdout}{errors}");
    if all.contains("Wrong password") || all.contains("Enter password") {
        Err(NEEDS_PASSWORD.to_string())
    } else {
        Err(errors.trim().to_string())
    }
}

/// Rozpakowuje całość (puste `items`) albo wskazane pozycje.
pub fn extract_items(
    archive_path: &Path,
    dest_dir: &Path,
    items: &[String],
    password: Option<&str>,
) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let cmd = if is_tarball(archive_path) {
        let mut cmd = Command::new("tar");
        cmd.arg("-xf").arg(archive_path).arg("-C").arg(dest_dir);
        cmd.arg("--").args(items);
        cmd
    } else {
        let bin = sevenzip().ok_or_else(|| "Brak zainstalowanego 7z / 7zz".to_string())?;
        let mut cmd = Command::new(bin);
        cmd.arg("x")
            .arg("-y")
            .arg(format!("-o{}", dest_dir.display()))
            .arg("--")
            .arg(archive_path)
            .args(items);
        cmd
    };
    run_archiver(cmd, password).map(|_| ())
}

pub fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    extract_items(archive_path, dest_dir, &[], None)
}

pub fn create_archive(sources: &[PathBuf], output_path: &Path) -> Result<(), String> {
    let cmd = if is_tarball(output_path) {
        let mut cmd = Command::new("tar");
        cmd.arg("-caf").arg(output_path);
        // Ścieżki względne, żeby w archiwum nie było całego drzewa od korzenia.
        for source in sources {
            if let (Some(parent), Some(name)) = (source.parent(), source.file_name()) {
                cmd.arg("-C").arg(parent).arg(Path::new(".").join(name));
            }
        }
        cmd
    } else {
        let bin = sevenzip().ok_or_else(|| "Brak zainstalowanego 7z / 7zz".to_string())?;
        let mut cmd = Command::new(bin);
        cmd.arg("a").arg("-y").arg("--").arg(output_path).args(sources);
        cmd
    };
    run_archiver(cmd, None).map(|_| ())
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

fn file_contains_query_ci(path: &Path, q_lower: &str) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() > 8 * 1024 * 1024 {
        return false;
    }
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let reader = BufReader::new(file);
    for line in reader.lines().map_while(Result::ok) {
        if line.to_ascii_lowercase().contains(q_lower) {
            return true;
        }
    }
    false
}

fn walk_search_fallback(
    root: &Path,
    query: &str,
    in_content: bool,
    limit: usize,
    on_batch: &impl Fn(Vec<PathBuf>),
) {
    let q_lower = query.to_ascii_lowercase();
    let mut stack = vec![root.to_path_buf()];
    let mut batch = Vec::with_capacity(24);
    let mut total = 0usize;

    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() && !ft.is_symlink() {
                stack.push(path);
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let matched = if in_content {
                file_contains_query_ci(&path, &q_lower)
            } else {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().contains(&q_lower))
            };
            if matched {
                batch.push(path);
                total += 1;
                if batch.len() >= 20 {
                    on_batch(std::mem::take(&mut batch));
                }
                if total >= limit {
                    if !batch.is_empty() {
                        on_batch(batch);
                    }
                    return;
                }
            }
        }
    }
    if !batch.is_empty() {
        on_batch(batch);
    }
}

pub fn deep_search(root: &Path, query: &str, in_content: bool) -> Vec<PathBuf> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    if in_content {
        if let Some(rg) = crate::crystalde::which("rg") {
            if let Ok(out) = Command::new(rg)
                .args(["--files-with-matches", "-i", "--max-count", "1", "-F", "--"])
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
    // Recursive filename search (using rg --files if available, or Rust fallback)
    if !in_content {
        if let Some(rg) = crate::crystalde::which("rg") {
            if let Ok(out) = Command::new(rg).args(["--files", "--"]).arg(root).output() {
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
    }
    let collected = std::cell::RefCell::new(Vec::new());
    walk_search_fallback(root, query, in_content, 200, &|batch| {
        collected.borrow_mut().extend(batch);
    });
    collected.into_inner()
}

pub fn deep_search_streaming(
    root: &Path,
    query: &str,
    in_content: bool,
    on_batch: impl Fn(Vec<PathBuf>),
) {
    if query.trim().is_empty() {
        return;
    }
    let Some(rg) = crate::crystalde::which("rg") else {
        walk_search_fallback(root, query, in_content, 250, &on_batch);
        return;
    };

    let mut cmd = Command::new(rg);
    if in_content {
        cmd.args(["--files-with-matches", "-i", "--max-count", "1", "-F", "--"])
            .arg(query)
            .arg(root);
    } else {
        cmd.args(["--files", "--"]).arg(root);
    }
    let Ok(mut child) = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.wait();
        return;
    };

    let q_lower = query.to_ascii_lowercase();
    let reader = BufReader::new(stdout);
    let mut batch = Vec::with_capacity(24);
    let mut total = 0usize;

    for line in reader.lines().map_while(Result::ok) {
        let matched = if in_content {
            true
        } else {
            Path::new(&line)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().contains(&q_lower))
        };
        if matched {
            batch.push(PathBuf::from(line));
            total += 1;
            if batch.len() >= 20 {
                on_batch(std::mem::take(&mut batch));
            }
            if total >= 250 {
                let _ = child.kill();
                break;
            }
        }
    }
    if !batch.is_empty() {
        on_batch(batch);
    }
    let _ = child.wait();
}

#[derive(Debug, Clone, Default)]
pub struct VideoStreamInfo {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub fps_str: String,
    pub v_codec: String,
    pub v_profile: String,
    pub pix_fmt: String,
    pub a_codec: String,
    pub a_channels: u32,
    pub a_sample_rate: String,
    pub duration_secs: f64,
    pub duration_str: String,
    pub bitrate_kbps: u64,
    pub format_name: String,
}

#[derive(Debug, Clone, Default)]
pub struct GpuSupport {
    pub has_nvenc: bool,
    pub has_vaapi: bool,
    pub has_qsv: bool,
    pub vaapi_device: Option<String>,
    pub gpu_label: String,
    pub encoders: HashSet<String>,
}

impl GpuSupport {
    pub fn supports_gpu_for(&self, codec: &str) -> Option<&'static str> {
        match codec {
            "h264" => {
                if self.has_nvenc && self.encoders.contains("h264_nvenc") {
                    Some("NVENC (h264_nvenc)")
                } else if self.has_vaapi && self.encoders.contains("h264_vaapi") {
                    Some("VAAPI (h264_vaapi)")
                } else if self.has_qsv && self.encoders.contains("h264_qsv") {
                    Some("QSV (h264_qsv)")
                } else {
                    None
                }
            }
            "h265" => {
                if self.has_nvenc && self.encoders.contains("hevc_nvenc") {
                    Some("NVENC (hevc_nvenc)")
                } else if self.has_vaapi && self.encoders.contains("hevc_vaapi") {
                    Some("VAAPI (hevc_vaapi)")
                } else if self.has_qsv && self.encoders.contains("hevc_qsv") {
                    Some("QSV (hevc_qsv)")
                } else {
                    None
                }
            }
            "vp9" => {
                if self.has_vaapi && self.encoders.contains("vp9_vaapi") {
                    Some("VAAPI (vp9_vaapi)")
                } else if self.has_qsv && self.encoders.contains("vp9_qsv") {
                    Some("QSV (vp9_qsv)")
                } else {
                    None
                }
            }
            "av1" => {
                if self.has_nvenc && self.encoders.contains("av1_nvenc") {
                    Some("NVENC (av1_nvenc)")
                } else if self.has_vaapi && self.encoders.contains("av1_vaapi") {
                    Some("VAAPI (av1_vaapi)")
                } else if self.has_qsv && self.encoders.contains("av1_qsv") {
                    Some("QSV (av1_qsv)")
                } else {
                    None
                }
            }
            "prores" => None, // ProRes jest kodowany na CPU (prores_ks)
            _ => None,
        }
    }
}

pub fn detect_gpu_video_support() -> GpuSupport {
    let mut info = GpuSupport::default();
    if let Ok(out) = Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).output() {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('V') {
                if let Some(name) = trimmed.split_whitespace().nth(1) {
                    info.encoders.insert(name.to_string());
                }
            }
        }
    }

    let nv_ok = Path::new("/dev/nvidia0").exists()
        || Command::new("nvidia-smi")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    info.has_nvenc = nv_ok && info.encoders.contains("h264_nvenc");

    let render_node = ["/dev/dri/renderD128", "/dev/dri/renderD129"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .map(String::from);
    info.has_vaapi = render_node.is_some() && info.encoders.contains("h264_vaapi");
    info.vaapi_device = render_node;
    info.has_qsv = info.has_vaapi && info.encoders.contains("h264_qsv");

    info.gpu_label = if info.has_nvenc {
        "NVIDIA GPU (NVENC)".to_string()
    } else if info.has_vaapi {
        format!(
            "GPU VAAPI ({})",
            info.vaapi_device.as_deref().unwrap_or("/dev/dri/renderD128")
        )
    } else {
        "Brak sprzętowego GPU (tylko CPU)".to_string()
    };
    info
}

pub fn format_duration_hms(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "0:00".to_string();
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn probe_video_info(path: &Path) -> Option<VideoStreamInfo> {
    let out = Command::new("ffprobe")
        .args(["-v", "quiet", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let mut info = VideoStreamInfo::default();

    if let Some(fmt) = json.get("format") {
        info.duration_secs = fmt
            .get("duration")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        info.duration_str = format_duration_hms(info.duration_secs);
        info.bitrate_kbps = fmt
            .get("bit_rate")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok())
            .map(|b| b / 1000)
            .unwrap_or(0);
        info.format_name = fmt
            .get("format_long_name")
            .or_else(|| fmt.get("format_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
    }

    if let Some(streams) = json.get("streams").and_then(|s| s.as_array()) {
        for st in streams {
            let kind = st.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
            if kind == "video" && info.v_codec.is_empty() {
                info.width = st.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                info.height = st.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                info.v_codec = st
                    .get("codec_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                info.v_profile = st
                    .get("profile")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                info.pix_fmt = st
                    .get("pix_fmt")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let fps_raw = st
                    .get("avg_frame_rate")
                    .or_else(|| st.get("r_frame_rate"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("0/1");
                if let Some((num, den)) = fps_raw.split_once('/') {
                    let n: f64 = num.parse().unwrap_or(0.0);
                    let d: f64 = den.parse().unwrap_or(1.0);
                    if d > 0.0 && n > 0.0 {
                        info.fps = n / d;
                        info.fps_str = if (info.fps - info.fps.round()).abs() < 0.05 {
                            format!("{:.0} fps", info.fps.round())
                        } else {
                            format!("{:.2} fps", info.fps)
                        };
                    }
                }
            } else if kind == "audio" && info.a_codec.is_empty() {
                info.a_codec = st
                    .get("codec_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                info.a_channels = st.get("channels").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                info.a_sample_rate = st
                    .get("sample_rate")
                    .and_then(|v| v.as_str())
                    .map(|s| format!("{s} Hz"))
                    .unwrap_or_default();
            }
        }
    }
    Some(info)
}

pub fn extract_video_frame(video_path: &Path) -> Option<PathBuf> {
    let ffmpeg = crate::crystalde::which("ffmpeg")?;
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"))
        .join("lfiles")
        .join("props");
    let _ = fs::create_dir_all(&base);
    let out_png = base.join("video_frame.png");
    let _ = fs::remove_file(&out_png);

    for ss in ["2", "0"] {
        let ok = Command::new(&ffmpeg)
            .args(["-y", "-ss", ss, "-i"])
            .arg(video_path)
            .args(["-vframes", "1", "-vf", "scale=640:-1:force_original_aspect_ratio=decrease"])
            .arg(&out_png)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if ok && out_png.is_file() {
            return Some(out_png);
        }
    }
    None
}

pub fn extract_audio_cover(audio_path: &Path) -> Option<PathBuf> {
    let ffmpeg = crate::crystalde::which("ffmpeg")?;
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"))
        .join("lfiles")
        .join("props");
    let _ = fs::create_dir_all(&base);
    let out_png = base.join("audio_cover.png");
    let _ = fs::remove_file(&out_png);
    let ok = Command::new(ffmpeg)
        .args(["-y", "-i"])
        .arg(audio_path)
        .args(["-an", "-vframes", "1", "-vf", "scale=320:-1:force_original_aspect_ratio=decrease"])
        .arg(&out_png)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok && out_png.is_file() {
        Some(out_png)
    } else {
        None
    }
}

pub fn probe_pdf_details(path: &Path) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let Ok(out) = Command::new("pdfinfo").arg(path).output() else {
        return rows;
    };
    if !out.status.success() {
        return rows;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if val.is_empty() {
                continue;
            }
            let mapped = match key {
                "Pages" => Some("Liczba stron"),
                "Page size" => Some("Rozmiar strony"),
                "PDF version" => Some("Wersja PDF"),
                "Title" => Some("Tytuł"),
                "Author" => Some("Autor"),
                "Creator" => Some("Program"),
                "Encrypted" => Some("Szyfrowanie"),
                _ => None,
            };
            if let Some(pl_k) = mapped {
                rows.push((pl_k.to_string(), val.to_string()));
            }
        }
    }
    rows
}

#[derive(Debug, Clone)]
pub struct VideoConvertOptions {
    pub codec: String,        // "h264", "h265", "prores", "vp9", "av1"
    pub profile: String,      // "high", "main", "baseline", "main10", "0".."3"
    pub use_gpu: bool,
    pub container: String,    // "mp4", "mkv", "mov", "webm"
    pub quality: u32,         // CRF/CQ (16..38)
    pub target_fps: Option<u32>,
    pub target_height: Option<u32>,
    pub audio_mode: String,   // "copy", "aac_192", "opus_128", "pcm", "none"
}

pub fn convert_video_with_progress(
    input: &Path,
    output: &Path,
    opts: &VideoConvertOptions,
    gpu: &GpuSupport,
    duration_secs: f64,
    on_progress: impl Fn(f64, String),
) -> Result<PathBuf, String> {
    let ffmpeg = crate::crystalde::which("ffmpeg").ok_or_else(|| "Brak ffmpeg w systemie".to_string())?;
    let mut cmd = Command::new(ffmpeg);
    cmd.arg("-y");

    let mut use_vaapi_upload = false;
    let v_encoder = match (opts.codec.as_str(), opts.use_gpu) {
        ("h264", true) if gpu.has_nvenc && gpu.encoders.contains("h264_nvenc") => "h264_nvenc",
        ("h264", true) if gpu.has_vaapi && gpu.encoders.contains("h264_vaapi") => {
            use_vaapi_upload = true;
            "h264_vaapi"
        }
        ("h264", _) => "libx264",
        ("h265", true) if gpu.has_nvenc && gpu.encoders.contains("hevc_nvenc") => "hevc_nvenc",
        ("h265", true) if gpu.has_vaapi && gpu.encoders.contains("hevc_vaapi") => {
            use_vaapi_upload = true;
            "hevc_vaapi"
        }
        ("h265", _) => "libx265",
        ("vp9", true) if gpu.has_vaapi && gpu.encoders.contains("vp9_vaapi") => {
            use_vaapi_upload = true;
            "vp9_vaapi"
        }
        ("vp9", _) => "libvpx-vp9",
        ("av1", true) if gpu.has_nvenc && gpu.encoders.contains("av1_nvenc") => "av1_nvenc",
        ("av1", true) if gpu.has_vaapi && gpu.encoders.contains("av1_vaapi") => {
            use_vaapi_upload = true;
            "av1_vaapi"
        }
        ("av1", _) if gpu.encoders.contains("libsvtav1") => "libsvtav1",
        ("av1", _) => "libaom-av1",
        ("prores", _) => "prores_ks",
        _ => "libx264",
    };

    if use_vaapi_upload {
        let dev = gpu.vaapi_device.as_deref().unwrap_or("/dev/dri/renderD128");
        cmd.args(["-vaapi_device", dev]);
    }

    cmd.arg("-i").arg(input);

    // Filters: fps, scale, and optional VAAPI hwupload
    let mut vf_parts: Vec<String> = Vec::new();
    if let Some(fps) = opts.target_fps {
        vf_parts.push(format!("fps={fps}"));
    }
    if let Some(h) = opts.target_height {
        // Ensure even width with -2
        vf_parts.push(format!("scale=-2:{h}:force_original_aspect_ratio=decrease"));
    }
    if use_vaapi_upload {
        vf_parts.push("format=nv12,hwupload".to_string());
    }
    if !vf_parts.is_empty() {
        cmd.args(["-vf", &vf_parts.join(",")]);
    }

    cmd.args(["-c:v", v_encoder]);
    match v_encoder {
        "prores_ks" => {
            let prof = match opts.profile.as_str() {
                "0" | "1" | "2" | "3" => opts.profile.as_str(),
                _ => "2",
            };
            cmd.args(["-profile:v", prof, "-vendor", "apl0", "-pix_fmt", "yuv422p10le"]);
        }
        "libx264" => {
            cmd.args(["-crf", &opts.quality.to_string(), "-preset", "medium", "-pix_fmt", "yuv420p"]);
            if matches!(opts.profile.as_str(), "high" | "main" | "baseline") {
                cmd.args(["-profile:v", &opts.profile]);
            }
        }
        "libx265" => {
            cmd.args(["-crf", &opts.quality.to_string(), "-preset", "medium"]);
            if opts.profile == "main10" {
                cmd.args(["-pix_fmt", "yuv420p10le", "-profile:v", "main10"]);
            } else {
                cmd.args(["-pix_fmt", "yuv420p", "-profile:v", "main"]);
            }
        }
        "h264_nvenc" | "hevc_nvenc" | "av1_nvenc" => {
            cmd.args(["-cq", &opts.quality.to_string(), "-preset", "p4"]);
        }
        "h264_vaapi" | "hevc_vaapi" | "vp9_vaapi" | "av1_vaapi" => {
            cmd.args(["-qp", &opts.quality.to_string()]);
        }
        "libvpx-vp9" => {
            cmd.args(["-crf", &opts.quality.to_string(), "-b:v", "0", "-row-mt", "1"]);
        }
        "libsvtav1" => {
            cmd.args(["-crf", &opts.quality.to_string(), "-preset", "6"]);
        }
        _ => {}
    }

    match opts.audio_mode.as_str() {
        "none" => {
            cmd.arg("-an");
        }
        "pcm" => {
            cmd.args(["-c:a", "pcm_s16le"]);
        }
        "opus_128" => {
            cmd.args(["-c:a", "libopus", "-b:a", "128k"]);
        }
        "aac_192" => {
            cmd.args(["-c:a", "aac", "-b:a", "192k"]);
        }
        _ => {
            // copy
            if opts.container == "webm" {
                cmd.args(["-c:a", "libopus", "-b:a", "128k"]);
            } else {
                cmd.args(["-c:a", "copy"]);
            }
        }
    }

    cmd.args(["-progress", "pipe:1", "-nostats"]).arg(output);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    on_progress(0.02, format!("Uruchamianie {v_encoder}… Dekodowanie i pakowanie strumieni"));

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let err_handle = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut se) = stderr {
            use std::io::Read;
            let _ = se.read_to_string(&mut s);
        }
        s
    });

    if let Some(out) = stdout {
        let reader = BufReader::new(out);
        let mut cur_fps = String::new();
        let mut cur_speed = String::new();
        let mut cur_size_bytes: u64 = 0;
        let mut cur_time_us: f64 = 0.0;

        for line in reader.lines().map_while(Result::ok) {
            if let Some(v) = line.strip_prefix("fps=") {
                cur_fps = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("speed=") {
                cur_speed = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("total_size=") {
                cur_size_bytes = v.trim().parse().unwrap_or(0);
            } else if let Some(v) = line.strip_prefix("out_time_us=") {
                cur_time_us = v.trim().parse::<f64>().unwrap_or(0.0);
            } else if let Some(v) = line.strip_prefix("progress=") {
                let frac = if duration_secs > 0.0 {
                    ((cur_time_us / 1_000_000.0) / duration_secs).clamp(0.02, 0.99)
                } else {
                    0.5
                };
                let pct = (frac * 100.0).round() as u32;
                let mb = cur_size_bytes as f64 / (1024.0 * 1024.0);
                let phase = if v.trim() == "end" {
                    "Pakowanie kontenera zakończone"
                } else {
                    "Dekodowanie → kodowanie → pakowanie"
                };
                on_progress(
                    if v.trim() == "end" { 1.0 } else { frac },
                    format!(
                        "{phase} ({v_encoder}): {pct}% · {} fps · {} · {mb:.1} MB",
                        if cur_fps.is_empty() { "—" } else { &cur_fps },
                        if cur_speed.is_empty() { "—" } else { &cur_speed }
                    ),
                );
            }
        }
    }

    let status = child.wait().map_err(|e| e.to_string())?;
    let err_txt = err_handle.join().unwrap_or_default();
    if status.success() && output.is_file() {
        on_progress(1.0, format!("Gotowe ({v_encoder}) -> {}", output.file_name().and_then(|n| n.to_str()).unwrap_or("")));
        Ok(output.to_path_buf())
    } else {
        let _ = fs::remove_file(output);
        let tail: String = err_txt.lines().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        Err(if tail.is_empty() { "Błąd konwersji ffmpeg".to_string() } else { tail })
    }
}

#[cfg(test)]
mod archive_tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lfiles-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn tar_gz_round_trip_keeps_files_not_just_the_tar() {
        let dir = temp("tar");
        fs::write(dir.join("a b.txt"), "tresc").unwrap();
        let archive = dir.join("x.tar.gz");
        create_archive(&[dir.join("a b.txt")], &archive).unwrap();
        let listed = list_archive(&archive).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].path.ends_with("a b.txt") && listed[0].size == 5);
        extract_archive(&archive, &dir.join("out")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("out/a b.txt")).unwrap(), "tresc");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn encrypted_archive_asks_for_password() {
        let Some(bin) = sevenzip() else { return };
        let dir = temp("pass");
        fs::write(dir.join("s.txt"), "tajne").unwrap();
        let archive = dir.join("x.7z");
        let made = Command::new(bin)
            .args(["a", "-ptest123", "-mhe=on"])
            .arg(&archive)
            .arg(dir.join("s.txt"))
            .output()
            .unwrap();
        assert!(made.status.success());
        let out = dir.join("out");
        for wrong in [None, Some("zle")] {
            assert_eq!(extract_items(&archive, &out, &[], wrong), Err(NEEDS_PASSWORD.into()));
        }
        extract_items(&archive, &out, &[], Some("test123")).unwrap();
        assert_eq!(fs::read_to_string(out.join("s.txt")).unwrap(), "tajne");
        fs::remove_dir_all(dir).unwrap();
    }
}
