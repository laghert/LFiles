use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::env;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn fnv1a_64_update(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h
}

fn stable_hash_key(src: &Path, mtime: i64, file_size: u64, thumb_size: i32) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    h = fnv1a_64_update(h, src.as_os_str().as_bytes());
    h = fnv1a_64_update(h, &[0]);
    h = fnv1a_64_update(h, &mtime.to_le_bytes());
    h = fnv1a_64_update(h, &file_size.to_le_bytes());
    h = fnv1a_64_update(h, &thumb_size.to_le_bytes());
    h
}

fn thumb_cache_dir() -> PathBuf {
    let base = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".cache")
        });
    base.join("lfiles").join("thumbs")
}

fn cache_key_path(src: &Path, mtime: i64, file_size: u64, thumb_size: i32) -> PathBuf {
    let hash = stable_hash_key(src, mtime, file_size, thumb_size);
    thumb_cache_dir().join(format!("{hash:016x}.png"))
}

fn unique_tmp_path(cached: &Path) -> PathBuf {
    let pid = std::process::id();
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let fname = cached
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("thumb");
    cached.with_file_name(format!("{fname}.{pid}.{seq}.tmp.png"))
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
    let file_size = meta.size();
    let cached = cache_key_path(path, mtime, file_size, size);
    if cached.is_file() {
        return Some(cached);
    }
    let dir = thumb_cache_dir();
    let _ = fs::create_dir_all(&dir);
    let tmp = unique_tmp_path(&cached);

    if crate::apps::is_appimage(path) {
        let icon = crate::apps::icon(path)?;
        let pb = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(icon, size, size, true).ok()?;
        if pb.savev(&tmp, "png", &[]).is_ok() && fs::rename(&tmp, &cached).is_ok() {
            return Some(cached);
        }
        let _ = fs::remove_file(&tmp);
    } else if is_image_mime(ctype) {
        if let Ok(pb) = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(path, size, size, true) {
            if pb.savev(&tmp, "png", &[]).is_ok() {
                if fs::rename(&tmp, &cached).is_ok() {
                    return Some(cached);
                }
            }
        }
        let _ = fs::remove_file(&tmp);
    } else if is_video_mime(ctype) {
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
            if fs::rename(&tmp, &cached).is_ok() {
                return Some(cached);
            }
        }
        let _ = fs::remove_file(&tmp);
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TexKey {
    path: PathBuf,
    mtime: i64,
    file_size: u64,
    thumb_size: i32,
}

struct ThumbJob {
    path: PathBuf,
    ctype: String,
    size: i32,
    key: TexKey,
    result_tx: std::sync::mpsc::Sender<ThumbResult>,
}

struct ThumbResult {
    key: TexKey,
    thumb_path: Option<PathBuf>,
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
                let thumb_path = generate_thumb_sync(&job.path, &job.ctype, job.size);
                let _ = job.result_tx.send(ThumbResult {
                    key: job.key,
                    thumb_path,
                });
            });
        }
        ThumbPool {
            queue: Mutex::new(Vec::new()),
            cv: Condvar::new(),
        }
    })
}

const TEX_LRU_CAP: usize = 384;

type PendingWaiter = (glib::WeakRef<gtk4::Image>, PathBuf);

thread_local! {
    static TEX_CACHE: RefCell<HashMap<TexKey, gdk::Texture>> = RefCell::new(HashMap::new());
    static TEX_ORDER: RefCell<VecDeque<TexKey>> = RefCell::new(VecDeque::new());
    static DISPATCH_RX: RefCell<Option<std::sync::mpsc::Receiver<ThumbResult>>> = const { RefCell::new(None) };
    static DISPATCH_TX: RefCell<Option<std::sync::mpsc::Sender<ThumbResult>>> = const { RefCell::new(None) };
    static DISPATCH_WAITERS: RefCell<HashMap<TexKey, Vec<PendingWaiter>>> = RefCell::new(HashMap::new());
    static DISPATCH_RUNNING: Cell<bool> = const { Cell::new(false) };
}

fn cache_texture_get(key: &TexKey) -> Option<gdk::Texture> {
    TEX_CACHE.with(|c| {
        let map = c.borrow();
        let tex = map.get(key).cloned()?;
        TEX_ORDER.with(|ord| {
            let mut order = ord.borrow_mut();
            if let Some(pos) = order.iter().position(|k| k == key) {
                order.remove(pos);
            }
            order.push_back(key.clone());
        });
        Some(tex)
    })
}

fn cache_texture_put(key: TexKey, tex: gdk::Texture) {
    TEX_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        TEX_ORDER.with(|ord| {
            let mut order = ord.borrow_mut();
            if map.contains_key(&key) {
                if let Some(pos) = order.iter().position(|k| k == &key) {
                    order.remove(pos);
                }
                order.push_back(key.clone());
            } else {
                while order.len() >= TEX_LRU_CAP {
                    if let Some(old) = order.pop_front() {
                        map.remove(&old);
                    }
                }
                order.push_back(key.clone());
            }
        });
        map.insert(key, tex);
    });
}

fn ensure_dispatcher_channel() -> std::sync::mpsc::Sender<ThumbResult> {
    DISPATCH_TX.with(|tx_cell| {
        if let Some(tx) = tx_cell.borrow().as_ref() {
            return tx.clone();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        DISPATCH_RX.with(|rx_cell| *rx_cell.borrow_mut() = Some(rx));
        *tx_cell.borrow_mut() = Some(tx.clone());
        tx
    })
}

fn ensure_dispatcher_running() {
    DISPATCH_RUNNING.with(|running| {
        if running.get() {
            return;
        }
        running.set(true);
        glib::timeout_add_local(std::time::Duration::from_millis(16), || {
            let mut drained = Vec::new();
            DISPATCH_RX.with(|rx_cell| {
                if let Some(rx) = rx_cell.borrow().as_ref() {
                    while let Ok(res) = rx.try_recv() {
                        drained.push(res);
                    }
                }
            });

            for res in drained {
                let waiters = DISPATCH_WAITERS
                    .with(|w| w.borrow_mut().remove(&res.key))
                    .unwrap_or_default();
                let Some(thumb_path) = res.thumb_path else {
                    continue;
                };
                let Ok(tex) = gdk::Texture::from_file(&gio::File::for_path(&thumb_path)) else {
                    continue;
                };
                cache_texture_put(res.key, tex.clone());
                for (img_weak, expected_path) in waiters {
                    if let Some(img) = img_weak.upgrade() {
                        let matches = unsafe {
                            img.data::<PathBuf>("thumb_path")
                                .is_some_and(|p| p.as_ref() == &expected_path)
                        };
                        if matches {
                            img.set_paintable(Some(&tex));
                            img.add_css_class("thumbnail");
                        }
                    }
                }
            }

            let has_more = DISPATCH_WAITERS.with(|w| !w.borrow().is_empty());
            if has_more {
                glib::ControlFlow::Continue
            } else {
                DISPATCH_RUNNING.with(|r| r.set(false));
                glib::ControlFlow::Break
            }
        });
    });
}

pub fn load_thumbnail_async(img: &gtk4::Image, path: PathBuf, ctype: String, size: i32) {
    if !is_image_mime(&ctype) && !is_video_mime(&ctype) && !crate::apps::is_appimage(&path) {
        return;
    }
    let Ok(meta) = fs::metadata(&path) else {
        return;
    };
    let key = TexKey {
        path: path.clone(),
        mtime: meta.mtime(),
        file_size: meta.size(),
        thumb_size: size,
    };
    if let Some(tex) = cache_texture_get(&key) {
        img.set_paintable(Some(&tex));
        img.add_css_class("thumbnail");
        return;
    }
    let img_weak = img.downgrade();
    let expected_path = path.clone();
    let already_queued = DISPATCH_WAITERS.with(|w| {
        let mut map = w.borrow_mut();
        let entry = map.entry(key.clone()).or_default();
        let had = !entry.is_empty();
        entry.push((img_weak, expected_path));
        had
    });
    if !already_queued {
        let result_tx = ensure_dispatcher_channel();
        let pool = thumb_pool();
        let mut q = pool.queue.lock().unwrap();
        if q.len() >= 96 {
            let drop_cnt = q.len() - 64;
            let dropped: Vec<_> = q.drain(0..drop_cnt).collect();
            DISPATCH_WAITERS.with(|w| {
                let mut map = w.borrow_mut();
                for d in dropped {
                    map.remove(&d.key);
                }
            });
        }
        q.push(ThumbJob {
            path,
            ctype,
            size,
            key,
            result_tx,
        });
        pool.cv.notify_one();
    }
    ensure_dispatcher_running();
}
