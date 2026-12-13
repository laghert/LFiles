use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex, OnceLock};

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

struct ThumbJob {
    path: PathBuf,
    ctype: String,
    size: i32,
    tx: std::sync::mpsc::Sender<Option<PathBuf>>,
}

struct ThumbPool {
    queue: Mutex<Vec<ThumbJob>>,
    cv: Condvar,
}

static THUMB_POOL: OnceLock<ThumbPool> = OnceLock::new();

fn thumb_pool() -> &'static ThumbPool {
    THUMB_POOL.get_or_init(|| {
        for _ in 0..4 {
            std::thread::spawn(|| loop {
                let job = {
                    let pool = thumb_pool();
                    let mut q = pool.queue.lock().unwrap();
                    while q.is_empty() {
                        q = pool.cv.wait(q).unwrap();
                    }
                    // LIFO: prioritize newest (currently visible) thumbnails
                    q.pop().unwrap()
                };
                let res = generate_thumb_sync(&job.path, &job.ctype, job.size);
                let _ = job.tx.send(res);
            });
        }
        ThumbPool {
            queue: Mutex::new(Vec::new()),
            cv: Condvar::new(),
        }
    })
}

const TEX_LRU_CAP: usize = 384;

thread_local! {
    static TEX_CACHE: RefCell<HashMap<PathBuf, gdk::Texture>> = RefCell::new(HashMap::new());
    static TEX_ORDER: RefCell<Vec<PathBuf>> = RefCell::new(Vec::new());
}

fn cache_texture_get(path: &Path) -> Option<gdk::Texture> {
    TEX_CACHE.with(|c| c.borrow().get(path).cloned())
}

fn cache_texture_put(path: PathBuf, tex: gdk::Texture) {
    TEX_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.contains_key(&path) {
            return;
        }
        TEX_ORDER.with(|ord| {
            let mut order = ord.borrow_mut();
            if order.len() >= TEX_LRU_CAP {
                let old = order.remove(0);
                map.remove(&old);
            }
            order.push(path.clone());
        });
        map.insert(path, tex);
    });
}

pub fn load_thumbnail_async(img: &gtk4::Image, path: PathBuf, ctype: String, size: i32) {
    if !is_image_mime(&ctype) && !is_video_mime(&ctype) {
        return;
    }
    if let Some(tex) = cache_texture_get(&path) {
        img.set_paintable(Some(&tex));
        img.add_css_class("thumbnail");
        return;
    }
    let img_weak = img.downgrade();
    let expected_path = path.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let pool = thumb_pool();
        let mut q = pool.queue.lock().unwrap();
        if q.len() >= 96 {
            let drop_cnt = q.len() - 64;
            q.drain(0..drop_cnt);
        }
        q.push(ThumbJob {
            path,
            ctype,
            size,
            tx,
        });
        pool.cv.notify_one();
    }

    glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
        match rx.try_recv() {
            Ok(Some(thumb_path)) => {
                if let Some(img) = img_weak.upgrade() {
                    let matches = unsafe {
                        img.data::<PathBuf>("thumb_path")
                            .is_some_and(|p| p.as_ref() == &expected_path)
                    };
                    if matches {
                        if let Ok(tex) = gdk::Texture::from_file(&gio::File::for_path(&thumb_path)) {
                            cache_texture_put(expected_path.clone(), tex.clone());
                            img.set_paintable(Some(&tex));
                            img.add_css_class("thumbnail");
                        }
                    }
                }
                glib::ControlFlow::Break
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                if img_weak.upgrade().is_none() {
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            }
        }
    });
}
