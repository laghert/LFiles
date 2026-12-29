use crate::scanner::{FileEntry, dir_size_progress, format_date, format_items_pl, human_size};
use crate::thumbs;
use crate::tools;
use crate::ui::quicklook::icon_for_entry;
use crate::crystalde;
use crate::tags;
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::fs;
use std::io::Read;
use std::sync::{Arc, mpsc};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::rc::Rc;

pub struct PreviewPane {
    pub root: gtk4::Box,
    tag_row: gtk4::Box,
    wallpaper: gtk4::Button,
    actions: [gtk4::Button; 2],
    picture: gtk4::Picture,
    icon: gtk4::Image,
    name_lbl: gtk4::Label,
    type_lbl: gtk4::Label,
    meta_lbl: gtk4::Label,
    text_view: gtk4::TextView,
    text_scroll: gtk4::ScrolledWindow,
    current: Rc<RefCell<Option<FileEntry>>>,
    size_cancel: Rc<RefCell<Arc<AtomicBool>>>,
}

impl PreviewPane {
    pub fn new(
        on_open: impl Fn(&FileEntry) + 'static,
        on_quicklook: impl Fn() + 'static,
    ) -> Rc<Self> {
        let box_root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .width_request(260)
            .css_classes(["preview-panel"])
            .build();

        let picture = gtk4::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk4::ContentFit::Contain)
            .height_request(160)
            .visible(false)
            .build();
        let icon = gtk4::Image::builder().pixel_size(80).build();

        let name_lbl = gtk4::Label::builder()
            .css_classes(["cl-section"])
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .ellipsize(pango::EllipsizeMode::Middle)
            .build();
        let type_lbl = gtk4::Label::builder()
            .css_classes(["dim-label", "caption"])
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .build();

        let text_view = gtk4::TextView::builder()
            .editable(false)
            .monospace(true)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(8)
            .right_margin(8)
            .css_classes(["preview-text"])
            .build();
        let text_scroll = gtk4::ScrolledWindow::builder()
            .child(&text_view)
            .height_request(180)
            .visible(false)
            .build();

        let meta_lbl = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["dim-label", "caption"])
            .build();

        let tag_row = gtk4::Box::builder().spacing(6).visible(false).build();
        let open_btn = calcite::ui::button("Otwórz", calcite::ui::Kind::Primary);
        let ql_btn = calcite::ui::button("", calcite::ui::Kind::Tonal);
        ql_btn.set_child(Some(&calcite::ui::labelled("view-reveal-symbolic", "Szybki podgląd")));
        let wallpaper = calcite::ui::button("", calcite::ui::Kind::Tonal);
        wallpaper.set_child(Some(&calcite::ui::labelled("preferences-desktop-wallpaper-symbolic", "Ustaw jako tapetę")));
        wallpaper.set_visible(false);

        box_root.append(&picture);
        box_root.append(&icon);
        box_root.append(&name_lbl);
        box_root.append(&type_lbl);
        box_root.append(&text_scroll);
        box_root.append(&meta_lbl);
        box_root.append(&tag_row);
        box_root.append(&open_btn);
        box_root.append(&ql_btn);
        box_root.append(&wallpaper);

        let root = gtk4::Box::builder().hexpand(false).css_classes(["inspector"]).visible(false).build();
        root.append(
            &gtk4::ScrolledWindow::builder()
                .child(&box_root)
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .width_request(286)
                .vexpand(true)
                .build(),
        );

        let current: Rc<RefCell<Option<FileEntry>>> = Rc::new(RefCell::new(None));
        let cur_c = current.clone();
        open_btn.connect_clicked(move |_| {
            if let Some(e) = cur_c.borrow().as_ref() {
                on_open(e);
            }
        });
        ql_btn.connect_clicked(move |_| on_quicklook());
        let cur_c = current.clone();
        wallpaper.connect_clicked(move |_| {
            if let Some(e) = cur_c.borrow().as_ref() {
                if crystalde::set_wallpaper(&e.path, None) {
                    crystalde::send_island_toast("Tapeta", "Ustawiono nową tapetę", "preferences-desktop-wallpaper-symbolic");
                }
            }
        });

        Rc::new(Self {
            root,
            tag_row,
            wallpaper,
            actions: [open_btn.clone(), ql_btn.clone()],
            picture,
            icon,
            name_lbl,
            type_lbl,
            meta_lbl,
            text_view,
            text_scroll,
            current,
            size_cancel: Rc::new(RefCell::new(Arc::new(AtomicBool::new(false)))),
        })
    }

    pub fn set_visible(&self, visible: bool) {
        self.root.set_visible(visible);
        if visible {
            calcite::motion::fade_in(&self.root);
        }
    }

    /// Przy kilku zaznaczonych: podgląd pierwszego i suma wszystkich.
    pub fn show_selection(&self, selected: &[FileEntry]) {
        self.show_entry(selected.first());
        if selected.len() > 1 {
            let bytes: u64 = selected.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
            let others = selected.len() - 1;
            self.type_lbl
                .set_text(&format!("i {others} innych · razem {}", human_size(bytes)));
        }
    }

    pub fn show_entry(&self, entry: Option<&FileEntry>) {
        let Some(e) = entry else {
            *self.current.borrow_mut() = None;
            self.picture.set_visible(false);
            self.text_scroll.set_visible(false);
            self.icon.set_icon_name(Some("folder-symbolic"));
            self.icon.set_visible(true);
            self.name_lbl.set_text("Brak zaznaczenia");
            self.type_lbl.set_text("Wybierz plik, aby zobaczyć podgląd");
            self.meta_lbl.set_text("");
            self.tag_row.set_visible(false);
            self.wallpaper.set_visible(false);
            for button in &self.actions {
                button.set_visible(false);
            }
            return;
        };

        *self.current.borrow_mut() = Some(e.clone());
        self.name_lbl.set_text(&e.name);
        self.type_lbl.set_text(if e.is_dir {
            "Folder"
        } else {
            &e.content_type
        });

        let mut meta = Vec::new();
        if e.is_dir {
            meta.push("Rozmiar: Obliczanie…".to_string());
        } else {
            meta.push(format!("Rozmiar: {}", human_size(e.size)));
        }
        if e.mtime > 0 {
            meta.push(format!("Zmodyfikowano: {}", format_date(e.mtime)));
        }
        if !e.is_dir && thumbs::is_image_mime(&e.content_type) {
            if let Some((_, w, h)) = gtk4::gdk_pixbuf::Pixbuf::file_info(&e.path) {
                meta.push(format!("Wymiary: {w} × {h}"));
            }
        }
        meta.push(format!("Ścieżka: {}", e.path.display()));
        self.meta_lbl.set_text(&meta.join("\n"));

        for button in &self.actions {
            button.set_visible(true);
        }
        while let Some(child) = self.tag_row.first_child() {
            self.tag_row.remove(&child);
        }
        let own = tags::get_tags(&e.path);
        for key in &own {
            if let Some((label, _)) = tags::tag_info(key) {
                self.tag_row.append(&calcite::ui::dot(key));
                self.tag_row.append(&calcite::ui::label(label, "cl-dim"));
            }
        }
        self.tag_row.set_visible(!own.is_empty());
        self.wallpaper
            .set_visible(!e.is_dir && crystalde::is_wallpaper_image(&e.path));

        self.size_cancel.borrow().store(true, Ordering::Relaxed);
        if e.is_dir && !e.is_broken_symlink {
            let cancel = Arc::new(AtomicBool::new(false));
            *self.size_cancel.borrow_mut() = cancel.clone();
            let dir_path = e.path.clone();
            let expected = e.path.clone();
            let mtime = e.mtime;
            let meta_lbl = self.meta_lbl.clone();
            let cur_rc = self.current.clone();
            let (tx, rx) = mpsc::channel::<(usize, u64, bool)>();
            let c_bg = cancel.clone();
            std::thread::spawn(move || {
                let tx_p = tx.clone();
                let res = dir_size_progress(&dir_path, &c_bg, |cnt, bytes| {
                    let _ = tx_p.send((cnt, bytes, false));
                });
                if let Some((cnt, bytes)) = res {
                    let _ = tx.send((cnt, bytes, true));
                }
            });
            glib::timeout_add_local(Duration::from_millis(120), move || {
                if cancel.load(Ordering::Relaxed) {
                    return glib::ControlFlow::Break;
                }
                let mut latest = None;
                let mut disconnected = false;
                loop {
                    match rx.try_recv() {
                        Ok(msg) => latest = Some(msg),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if let Some((cnt, bytes, done)) = latest {
                    if cur_rc.borrow().as_ref().is_some_and(|x| x.path == expected) {
                        let suffix = if done { "" } else { "…" };
                        let mut updated = vec![format!(
                            "Rozmiar: {} ({}){suffix}",
                            human_size(bytes),
                            format_items_pl(cnt)
                        )];
                        if mtime > 0 {
                            updated.push(format!("Zmodyfikowano: {}", format_date(mtime)));
                        }
                        updated.push(format!("Ścieżka: {}", expected.display()));
                        meta_lbl.set_text(&updated.join("\n"));
                    }
                }
                if disconnected {
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        }

        self.picture.set_visible(false);
        self.text_scroll.set_visible(false);
        self.icon.set_from_gicon(&icon_for_entry(e));
        self.icon.set_visible(true);

        if !e.is_dir && thumbs::is_image_mime(&e.content_type) && e.path.is_file() {
            self.picture.set_file(Some(&gio::File::for_path(&e.path)));
            self.picture.set_visible(true);
            self.icon.set_visible(false);
        } else if !e.is_dir && tools::is_pdf(&e.path) && e.path.is_file() {
            let p = e.path.clone();
            let pic = self.picture.clone();
            let ic = self.icon.clone();
            let cur_rc = self.current.clone();
            let expected = e.path.clone();
            glib::MainContext::default().spawn_local(async move {
                let Ok(Ok(png)) = gio::spawn_blocking(move || tools::render_pdf_preview(&p)).await else {
                    return;
                };
                if cur_rc.borrow().as_ref().is_some_and(|x| x.path == expected) {
                    pic.set_file(Some(&gio::File::for_path(&png)));
                    pic.set_visible(true);
                    ic.set_visible(false);
                }
            });
        } else if !e.is_dir && e.content_type.starts_with("text/") && e.path.is_file() {
            if let Ok(file) = fs::File::open(&e.path) {
                let mut bytes = Vec::with_capacity(8192);
                if file.take(8192).read_to_end(&mut bytes).is_ok() {
                    let txt = String::from_utf8_lossy(&bytes);
                    self.text_view.buffer().set_text(&txt);
                    self.text_scroll.set_visible(true);
                }
            }
        }
    }
}
