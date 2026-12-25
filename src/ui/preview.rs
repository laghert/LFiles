use crate::scanner::{FileEntry, format_date, human_size};
use crate::thumbs;
use crate::tools;
use crate::ui::quicklook::icon_for_entry;
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::fs;
use std::io::Read;
use std::rc::Rc;

pub struct PreviewPane {
    pub revealer: gtk4::Revealer,
    picture: gtk4::Picture,
    icon: gtk4::Image,
    name_lbl: gtk4::Label,
    type_lbl: gtk4::Label,
    meta_lbl: gtk4::Label,
    text_view: gtk4::TextView,
    text_scroll: gtk4::ScrolledWindow,
    current: Rc<RefCell<Option<FileEntry>>>,
}

impl PreviewPane {
    pub fn new(
        on_open: impl Fn(&FileEntry) + 'static,
        on_quicklook: impl Fn() + 'static,
    ) -> Rc<Self> {
        let box_root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .width_request(300)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(16)
            .margin_end(16)
            .css_classes(["preview-panel"])
            .build();

        let picture = gtk4::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk4::ContentFit::Contain)
            .height_request(200)
            .visible(false)
            .build();
        let icon = gtk4::Image::builder().pixel_size(84).build();

        let name_lbl = gtk4::Label::builder()
            .css_classes(["title-4"])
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

        let btn_box = gtk4::Box::builder()
            .spacing(8)
            .halign(gtk4::Align::Center)
            .margin_top(6)
            .build();
        let open_btn = gtk4::Button::builder()
            .label("Otwórz")
            .css_classes(["pill", "suggested-action"])
            .build();
        let ql_btn = gtk4::Button::builder()
            .label("Quick Look")
            .css_classes(["pill"])
            .build();
        btn_box.append(&open_btn);
        btn_box.append(&ql_btn);

        box_root.append(&picture);
        box_root.append(&icon);
        box_root.append(&name_lbl);
        box_root.append(&type_lbl);
        box_root.append(&text_scroll);
        box_root.append(&meta_lbl);
        box_root.append(&btn_box);

        let revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideLeft)
            .transition_duration(200)
            .reveal_child(false)
            .child(&box_root)
            .build();

        let current: Rc<RefCell<Option<FileEntry>>> = Rc::new(RefCell::new(None));
        let cur_c = current.clone();
        open_btn.connect_clicked(move |_| {
            if let Some(e) = cur_c.borrow().as_ref() {
                on_open(e);
            }
        });
        ql_btn.connect_clicked(move |_| on_quicklook());

        Rc::new(Self {
            revealer,
            picture,
            icon,
            name_lbl,
            type_lbl,
            meta_lbl,
            text_view,
            text_scroll,
            current,
        })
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
        if !e.is_dir {
            meta.push(format!("Rozmiar: {}", human_size(e.size)));
        }
        if e.mtime > 0 {
            meta.push(format!("Zmodyfikowano: {}", format_date(e.mtime)));
        }
        meta.push(format!("Ścieżka: {}", e.path.display()));
        self.meta_lbl.set_text(&meta.join("\n"));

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
