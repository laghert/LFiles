use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn thumb_cache_dir() -> PathBuf {
    let base = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".cache")
        });
    base.join("lfiles").join("thumbs")
}

fn cache_key_path(src: &Path, mtime: i64) -> PathBuf {
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    mtime.hash(&mut h);
    thumb_cache_dir().join(format!("{:016x}.png", h.finish()))
}

pub fn is_image_mime(ctype: &str) -> bool {
    ctype.starts_with("image/")
}

pub fn is_video_mime(ctype: &str) -> bool {
    ctype.starts_with("video/")
}

fn generate_thumb_sync(path: &Path, ctype: &str, size: i32) -> Option<PathBuf> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta.mtime();
    let cached = cache_key_path(path, mtime);
    if cached.is_file() {
        return Some(cached);
    }
    let dir = thumb_cache_dir();
    let _ = fs::create_dir_all(&dir);

    if is_image_mime(ctype) {
        if let Ok(pb) = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(path, size, size, true) {
            if pb.savev(&cached, "png", &[]).is_ok() {
                return Some(cached);
            }
        }
    } else if is_video_mime(ctype) {
        let tmp = cached.with_extension("tmp.png");
        let status = Command::new("ffmpeg")
            .args(["-y", "-ss", "00:00:01", "-i"])
            .arg(path)
            .args([
                "-vframes",
                "1",
                "-vf",
                &format!("scale={size}:-1:force_original_aspect_ratio=decrease"),
            ])
            .arg(&tmp)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if status.is_ok_and(|s| s.success()) && tmp.is_file() {
            let _ = fs::rename(&tmp, &cached);
            return Some(cached);
        }
        let _ = fs::remove_file(&tmp);
    }
    None
}

pub fn load_thumbnail_async(img: &gtk4::Image, path: PathBuf, ctype: String, size: i32) {
    if !is_image_mime(&ctype) && !is_video_mime(&ctype) {
        return;
    }
    let img_weak = img.downgrade();
    let expected_path = path.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok(opt_thumb) =
            gio::spawn_blocking(move || generate_thumb_sync(&path, &ctype, size)).await
        else {
            return;
        };
        let Some(thumb_path) = opt_thumb else { return };
        let Some(img) = img_weak.upgrade() else { return };
        // Ensure cell wasn't recycled for another item
        let matches = unsafe {
            img.data::<PathBuf>("thumb_path")
                .is_some_and(|p| p.as_ref() == &expected_path)
        };
        if !matches {
            return;
        }
        if let Ok(tex) = gdk::Texture::from_file(&gio::File::for_path(&thumb_path)) {
            img.set_paintable(Some(&tex));
            img.add_css_class("thumbnail");
        }
    });
}
