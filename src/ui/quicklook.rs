use crate::scanner::{FileEntry, format_date, human_size};
use gtk4::gdk;
use gtk4::gio;
use gtk4::pango;
use gtk4::prelude::*;
use calcite::dialog::ToolbarView;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const TEXT_MAX_BYTES: usize = 128 * 1024;

thread_local! {
    static ICON_CACHE: RefCell<HashMap<String, gio::Icon>> = RefCell::new(HashMap::new());
}

/// Ikona katalogu użytkownika (Pobrane, Obrazy…). O tym, który to który, decyduje XDG,
/// więc działa w każdym języku; nazwy to zapas na brak `user-dirs.dirs`.
fn special_folder_icon(path: &std::path::Path) -> Option<&'static str> {
    use gtk4::glib::UserDirectory as Dir;
    thread_local! {
        static KNOWN: Vec<(std::path::PathBuf, &'static str)> = {
            let home = gtk4::glib::home_dir();
            [
                (Dir::Desktop, "user-desktop"),
                (Dir::Documents, "folder-documents"),
                (Dir::Downloads, "folder-download"),
                (Dir::Music, "folder-music"),
                (Dir::Pictures, "folder-pictures"),
                (Dir::Videos, "folder-videos"),
                (Dir::Templates, "folder-templates"),
                (Dir::PublicShare, "folder-publicshare"),
            ]
            .into_iter()
            // Wyłączony katalog XDG wskazuje na sam dom.
            .filter_map(|(dir, icon)| gtk4::glib::user_special_dir(dir).filter(|p| *p != home).map(|p| (p, icon)))
            .collect()
        };
    }
    if let Some(icon) = KNOWN.with(|k| k.iter().find(|(p, _)| p == path).map(|(_, i)| *i)) {
        return Some(icon);
    }
    if path.parent() != Some(gtk4::glib::home_dir().as_path()) {
        return None;
    }
    icon_by_name(path.file_name()?.to_str()?)
}

fn icon_by_name(name: &str) -> Option<&'static str> {
    const NAMES: [(&str, &[&str]); 8] = [
        ("user-desktop", &["desktop", "pulpit", "schreibtisch", "bureau", "escritorio", "scrivania", "рабочий стол"]),
        ("folder-documents", &["documents", "dokumenty", "dokumente", "documentos", "documenti", "документы"]),
        ("folder-download", &["downloads", "pobrane", "téléchargements", "descargas", "scaricati", "загрузки"]),
        ("folder-music", &["music", "muzyka", "musik", "musique", "música", "musica", "музыка"]),
        ("folder-pictures", &["pictures", "obrazy", "bilder", "images", "imágenes", "immagini", "изображения", "zdjęcia"]),
        ("folder-videos", &["videos", "wideo", "vidéos", "vídeos", "video", "filmy", "видео"]),
        ("folder-templates", &["templates", "szablony", "vorlagen", "modèles", "plantillas", "modelli", "шаблоны"]),
        ("folder-publicshare", &["public", "publiczny", "öffentlich", "público", "pubblici", "общедоступные"]),
    ];
    let lower = name.to_lowercase();
    NAMES.iter().find(|(_, names)| names.contains(&lower.as_str())).map(|(icon, _)| *icon)
}

#[cfg(test)]
mod folder_tests {
    #[test]
    fn known_names_in_several_languages() {
        assert_eq!(super::icon_by_name("Pobrane"), Some("folder-download"));
        assert_eq!(super::icon_by_name("Vidéos"), Some("folder-videos"));
        assert_eq!(super::icon_by_name("ОБРАЗЫ"), None);
        assert_eq!(super::icon_by_name("Android"), None);
    }
}

pub fn icon_for_entry(entry: &FileEntry) -> gio::Icon {
    if entry.is_dir {
        if let Some(custom) = crate::folder_colors::get_icon_name(&entry.path) {
            return ICON_CACHE.with(|c| {
                let mut m = c.borrow_mut();
                m.entry(format!("dir:{custom}"))
                    .or_insert_with(|| gio::ThemedIcon::from_names(&[&custom, "folder"]).upcast())
                    .clone()
            });
        }
        let name = special_folder_icon(&entry.path).unwrap_or("folder");
        return ICON_CACHE.with(|c| {
            let mut m = c.borrow_mut();
            m.entry(format!("dir:{name}"))
                .or_insert_with(|| gio::ThemedIcon::from_names(&[name, "folder"]).upcast())
                .clone()
        });
    }
    ICON_CACHE.with(|c| {
        let mut m = c.borrow_mut();
        m.entry(entry.content_type.clone())
            .or_insert_with(|| gio::content_type_get_icon(&entry.content_type))
            .clone()
    })
}

pub struct QuickLook {
    pub win: gtk4::Window,
    title_lbl: gtk4::Label,
    stack: gtk4::Stack,
    picture: gtk4::Picture,
    text_view: gtk4::TextView,
    info_icon: gtk4::Image,
    info_name: gtk4::Label,
    info_meta: gtk4::Label,
    current: Rc<RefCell<Option<FileEntry>>>,
}

impl QuickLook {
    pub fn new(
        parent: &gtk4::ApplicationWindow,
        on_open: impl Fn(&FileEntry) + 'static,
        on_step: impl Fn(i32) + 'static,
    ) -> Rc<Self> {
        let win = gtk4::Window::builder()
            .transient_for(parent)
            .default_width(660)
            .default_height(500)
            .modal(false)
            .hide_on_close(true)
            .build();
        win.add_css_class("quicklook-window");
        win.add_css_class("cl-dialog");

        let tv = ToolbarView::new();
        tv.add_css_class("lfiles-popup-body");
        let hb = gtk4::HeaderBar::new();
        let title_lbl = gtk4::Label::builder()
            .css_classes(["heading"])
            .ellipsize(pango::EllipsizeMode::Middle)
            .build();
        hb.set_title_widget(Some(&title_lbl));
        let open_btn = gtk4::Button::builder()
            .label("Otwórz")
            .css_classes(["suggested-action"])
            .build();
        hb.pack_end(&open_btn);
        tv.add_top_bar(&hb);

        let stack = gtk4::Stack::builder().vexpand(true).hexpand(true).build();
        let picture = gtk4::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk4::ContentFit::Contain)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        stack.add_named(&picture, Some("image"));

        let text_view = gtk4::TextView::builder()
            .editable(false)
            .monospace(true)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .top_margin(14)
            .bottom_margin(14)
            .left_margin(16)
            .right_margin(16)
            .build();
        let sw = gtk4::ScrolledWindow::builder()
            .child(&text_view)
            .vexpand(true)
            .build();
        stack.add_named(&sw, Some("text"));

        let info_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .margin_top(24)
            .margin_bottom(24)
            .margin_start(24)
            .margin_end(24)
            .build();
        let info_icon = gtk4::Image::builder().pixel_size(96).build();
        let info_name = gtk4::Label::builder()
            .css_classes(["title-2"])
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .build();
        let info_meta = gtk4::Label::builder()
            .css_classes(["dim-label"])
            .justify(gtk4::Justification::Center)
            .build();
        info_box.append(&info_icon);
        info_box.append(&info_name);
        info_box.append(&info_meta);
        stack.add_named(&info_box, Some("info"));

        tv.set_content(Some(&stack));
        win.set_child(Some(&tv.root));

        let ql = Rc::new(Self {
            win: win.clone(),
            title_lbl,
            stack,
            picture,
            text_view,
            info_icon,
            info_name,
            info_meta,
            current: Rc::new(RefCell::new(None)),
        });

        let cur = ql.current.clone();
        open_btn.connect_clicked(move |_| {
            if let Some(entry) = cur.borrow().as_ref() {
                on_open(entry);
            }
        });

        let keys = gtk4::EventControllerKey::new();
        let win_weak = win.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::space || key == gdk::Key::Escape {
                if let Some(w) = win_weak.upgrade() {
                    w.set_visible(false);
                }
                return gtk4::glib::Propagation::Stop;
            }
            if key == gdk::Key::Up || key == gdk::Key::Left {
                on_step(-1);
                return gtk4::glib::Propagation::Stop;
            }
            if key == gdk::Key::Down || key == gdk::Key::Right {
                on_step(1);
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
        win.add_controller(keys);

        ql
    }

    pub fn show_entry(&self, entry: &FileEntry) {
        *self.current.borrow_mut() = Some(entry.clone());
        self.title_lbl.set_text(&entry.name);

        if !entry.is_dir && entry.content_type.starts_with("image/") && entry.path.is_file() {
            self.picture.set_file(Some(&gio::File::for_path(&entry.path)));
            self.stack.set_visible_child_name("image");
            return;
        }

        if !entry.is_dir && crate::tools::is_pdf(&entry.path) && entry.path.is_file() {
            let p = entry.path.clone();
            let pic = self.picture.clone();
            let st = self.stack.clone();
            let cur_rc = self.current.clone();
            let expected = entry.path.clone();
            gtk4::glib::MainContext::default().spawn_local(async move {
                let Ok(Ok(png)) = gio::spawn_blocking(move || crate::tools::render_pdf_preview(&p)).await else {
                    return;
                };
                if cur_rc.borrow().as_ref().is_some_and(|e| e.path == expected) {
                    pic.set_file(Some(&gio::File::for_path(&png)));
                    st.set_visible_child_name("image");
                }
            });
            // Fall through to show info placeholder while PDF page renders
        }

        let ext = entry
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_text = entry.content_type.starts_with("text/")
            || matches!(
                ext.as_str(),
                "rs" | "py" | "sh" | "md" | "json" | "toml" | "yaml" | "yml" | "css" | "js" | "ts" | "c" | "h" | "txt" | "log"
            );
        if !entry.is_dir && is_text && entry.path.is_file() {
            if let Ok(file) = std::fs::File::open(&entry.path) {
                use std::io::Read;
                let mut bytes = Vec::with_capacity(TEXT_MAX_BYTES);
                if file.take(TEXT_MAX_BYTES as u64).read_to_end(&mut bytes).is_ok() {
                    let txt = String::from_utf8_lossy(&bytes);
                    self.text_view.buffer().set_text(&txt);
                    self.stack.set_visible_child_name("text");
                    return;
                }
            }
        }

        self.info_icon.set_from_gicon(&icon_for_entry(entry));
        self.info_name.set_text(&entry.name);
        let mut meta = Vec::new();
        if !entry.is_dir {
            meta.push(human_size(entry.size));
        }
        if !entry.content_type.is_empty() {
            meta.push(entry.content_type.clone());
        }
        if entry.mtime > 0 {
            meta.push(format_date(entry.mtime));
        }
        self.info_meta.set_text(&meta.join("  ·  "));
        self.stack.set_visible_child_name("info");
    }
}
