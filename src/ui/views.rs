use crate::scanner::{FileEntry, format_date, format_items_pl, short_date, human_size, dir_size_progress, scan_dir, SortKey, DATE_GROUPS, date_group, date_group_starts};
use crate::tags;
use crate::thumbs;
use crate::ui::quicklook::icon_for_entry;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

static ZOOM_PCT: AtomicI32 = AtomicI32::new(100);

pub fn zoom_percent() -> i32 {
    ZOOM_PCT.load(Ordering::Relaxed)
}

pub fn adjust_zoom(delta_pct: i32) -> i32 {
    let next = (ZOOM_PCT.load(Ordering::Relaxed) + delta_pct).clamp(70, 180);
    ZOOM_PCT.store(next, Ordering::Relaxed);
    next
}

pub fn scaled_px(base: i32) -> i32 {
    ((base * zoom_percent()) / 100).clamp(14, 140)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    List,
    Grid,
    Columns,
    Gallery,
}

impl ViewMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ViewMode::List => "list",
            ViewMode::Grid => "grid",
            ViewMode::Columns => "columns",
            ViewMode::Gallery => "gallery",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "grid" => ViewMode::Grid,
            "columns" => ViewMode::Columns,
            "gallery" => ViewMode::Gallery,
            _ => ViewMode::List,
        }
    }
}

#[derive(Clone)]
pub struct ViewCallbacks {
    pub on_activate: Rc<dyn Fn(&FileEntry)>,
    pub on_selection_changed: Rc<dyn Fn()>,
    pub on_context_menu: Rc<dyn Fn(f64, f64, bool)>,
    pub on_drop: Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)>,
    pub on_columns_nav: Rc<dyn Fn(PathBuf)>,
    pub on_open_tab: Rc<dyn Fn(PathBuf)>,
    pub on_sort: Rc<dyn Fn(SortKey, bool)>,
}

pub struct FileViews {
    pub stack: gtk4::Stack,
    pub store: gio::ListStore,
    pub selection: gtk4::MultiSelection,
    pub list_view: gtk4::ColumnView,
    pub grid_view: gtk4::GridView,
    pub miller_scroll: gtk4::ScrolledWindow,
    miller_chain: gtk4::Box,
    miller_selected: Rc<RefCell<Option<FileEntry>>>,
    gallery_picture: gtk4::Picture,
    gallery_icon: gtk4::Image,
    gallery_name: gtk4::Label,
    gallery_meta: gtk4::Label,
    gallery_strip: gtk4::Box,
    callbacks: ViewCallbacks,
    current_dir: Rc<RefCell<PathBuf>>,
    pub mode: Rc<RefCell<ViewMode>>,
    sort_cfg: Rc<RefCell<(bool, SortKey, bool)>>,
    sections: gtk4::SortListModel,
    /// Strzałka w nagłówku jest właśnie ustawiana przez nas, nie przez kliknięcie.
    sort_syncing: Rc<Cell<bool>>,
    /// Gdzie byliśmy w odwiedzonych folderach: przewinięcie i zaznaczenie.
    memory: RefCell<HashMap<PathBuf, (f64, Vec<PathBuf>)>>,
    /// Pamięć podręczna rozmiarów katalogów: ścieżka → (liczba elementów, bajty, czy zakończono).
    /// Zamiast plików widać siatkę programów.
    apps_shown: Cell<bool>,
    dir_sizes: Rc<RefCell<HashMap<PathBuf, (usize, u64, bool)>>>,
    /// Widoczne/zrecyklingowane etykiety kolumny „Rozmiar”.
    size_labels: Rc<RefCell<Vec<glib::WeakRef<gtk4::Label>>>>,
    /// Flaga anulowania trwającego skanowania rozmiarów folderów.
    size_cancel: Rc<RefCell<Arc<AtomicBool>>>,
}

/// Nazwy plików łamią się bez dopisywanych myślników.
fn no_hyphens() -> pango::AttrList {
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrInt::new_insert_hyphens(false));
    attrs
}

fn attach_drag_source(
    widget: &impl IsA<gtk4::Widget>,
    entry_getter: impl Fn() -> Option<Vec<FileEntry>> + 'static,
    on_rubberband: Rc<dyn Fn(bool)>,
) {
    // Suppress rubberband while pressing/dragging directly on a file/folder handle,
    // without claiming the click so normal select & double-click work unimpeded.
    let press = gtk4::GestureClick::builder()
        .button(1)
        .propagation_phase(gtk4::PropagationPhase::Capture)
        .build();
    let rb_p = on_rubberband.clone();
    let w_p = widget.downgrade();
    press.connect_pressed(move |_, _, _, _| {
        rb_p(false);
        if let Some(w) = w_p.upgrade() {
            w.add_css_class("pressing");
        }
    });
    let rb_r = on_rubberband.clone();
    let w_r = widget.downgrade();
    press.connect_released(move |_, _, _, _| {
        rb_r(true);
        if let Some(w) = w_r.upgrade() {
            w.remove_css_class("pressing");
        }
    });
    let rb_c = on_rubberband.clone();
    let w_c = widget.downgrade();
    press.connect_cancel(move |_, _| {
        rb_c(true);
        if let Some(w) = w_c.upgrade() {
            w.remove_css_class("pressing");
        }
    });
    widget.add_controller(press);

    let drag = gtk4::DragSource::builder()
        .actions(gdk::DragAction::COPY | gdk::DragAction::MOVE | gdk::DragAction::LINK)
        .propagation_phase(gtk4::PropagationPhase::Capture)
        .build();

    let getter = Rc::new(entry_getter);
    let getter_c = getter.clone();
    drag.connect_prepare(move |_src, _x, _y| {
        let entries = getter_c()?;
        if entries.is_empty() {
            return None;
        }
        let files: Vec<gio::File> = entries.iter().map(|e| gio::File::for_path(&e.path)).collect();
        let fl = gdk::FileList::from_array(&files);
        Some(gdk::ContentProvider::for_value(&fl.to_value()))
    });

    let rb_b = on_rubberband.clone();
    let w_b = widget.downgrade();
    drag.connect_drag_begin(move |src, drag_obj| {
        rb_b(false);
        if let Some(w) = w_b.upgrade() {
            w.remove_css_class("pressing");
        }
        let icon = gtk4::DragIcon::for_drag(drag_obj);
        if let Some(entries) = getter() {
            let hbox = gtk4::Box::builder().spacing(6).css_classes(["drag-icon"]).build();
            if let Some(first) = entries.first() {
                let img = gtk4::Image::from_gicon(&icon_for_entry(first));
                img.set_pixel_size(32);
                hbox.append(&img);
            }
            if entries.len() > 1 {
                let badge = gtk4::Label::builder()
                    .label(&entries.len().to_string())
                    .css_classes(["drag-count"])
                    .build();
                hbox.append(&badge);
            }
            icon.set_child(Some(&hbox));
        } else {
            let _ = src;
        }
    });

    let rb_e = on_rubberband.clone();
    drag.connect_drag_end(move |_, _, _| {
        rb_e(true);
    });
    let rb_x = on_rubberband;
    drag.connect_drag_cancel(move |_, _, _| {
        rb_x(true);
        false
    });

    widget.add_controller(drag);
}

fn attach_row_drop_target(
    widget: &impl IsA<gtk4::Widget>,
    dest_getter: impl Fn() -> Option<PathBuf> + 'static,
    on_drop: Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)>,
) {
    let drop = gtk4::DropTarget::new(
        gdk::FileList::static_type(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    let dest_getter = Rc::new(dest_getter);
    let dg = dest_getter.clone();
    let w_weak = widget.downgrade();
    drop.connect_enter(move |_, _, _| {
        if dg().is_some() {
            if let Some(w) = w_weak.upgrade() {
                w.add_css_class("drop-row");
            }
            gdk::DragAction::MOVE
        } else {
            gdk::DragAction::empty()
        }
    });
    let w_weak = widget.downgrade();
    drop.connect_leave(move |_| {
        if let Some(w) = w_weak.upgrade() {
            w.remove_css_class("drop-row");
        }
    });
    let w_weak = widget.downgrade();
    drop.connect_drop(move |t, val, _, _| {
        if let Some(w) = w_weak.upgrade() {
            w.remove_css_class("drop-row");
        }
        let Some(dest) = dest_getter() else { return false };
        let Ok(fl) = val.get::<gdk::FileList>() else { return false };
        let paths: Vec<PathBuf> = fl.files().into_iter().filter_map(|f| f.path()).collect();
        if paths.is_empty() {
            return false;
        }
        let act = t
            .current_drop()
            .map(|d| d.actions())
            .unwrap_or(gdk::DragAction::COPY);
        let is_move = act.contains(gdk::DragAction::MOVE) && !act.contains(gdk::DragAction::COPY);
        on_drop(paths, dest, is_move);
        true
    });
    widget.add_controller(drop);
}

fn attach_cell_context(
    widget: &impl IsA<gtk4::Widget>,
    selection: &gtk4::MultiSelection,
    store: &gio::ListStore,
    entry_rc: &Rc<RefCell<Option<FileEntry>>>,
    on_menu: &Rc<dyn Fn(f64, f64, bool)>,
    root_ref: &gtk4::Stack,
) {
    let g = gtk4::GestureClick::builder().button(3).build();
    let sel = selection.clone();
    let st = store.clone();
    let er = entry_rc.clone();
    let cb = on_menu.clone();
    let rr = root_ref.clone();
    let w_weak = widget.downgrade();
    g.connect_pressed(move |gesture, _, x, y| {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if let Some(entry) = er.borrow().as_ref() {
            for i in 0..st.n_items() {
                if let Some(obj) = st.item(i).and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
                    if obj.borrow::<FileEntry>().path == entry.path {
                        if !sel.is_selected(i) {
                            sel.select_item(i, true);
                        }
                        break;
                    }
                }
            }
        }
        if let Some(w) = w_weak.upgrade() {
            if let Some(pt) = w.compute_point(&rr, &gtk4::graphene::Point::new(x as f32, y as f32)) {
                cb(pt.x() as f64, pt.y() as f64, true);
                return;
            }
        }
        cb(x, y, true);
    });
    widget.add_controller(g);
}

fn attach_middle_tab(
    widget: &impl IsA<gtk4::Widget>,
    entry_rc: &Rc<RefCell<Option<FileEntry>>>,
    on_open_tab: &Rc<dyn Fn(PathBuf)>,
) {
    let m = gtk4::GestureClick::builder().button(2).build();
    let er = entry_rc.clone();
    let cb = on_open_tab.clone();
    m.connect_pressed(move |g, _, _, _| {
        if let Some(e) = er.borrow().as_ref() {
            if e.is_dir {
                g.set_state(gtk4::EventSequenceState::Claimed);
                cb(e.path.clone());
            }
        }
    });
    widget.add_controller(m);
}

fn render_tag_dots(tag_box: &gtk4::Box, path: &Path) {
    while let Some(c) = tag_box.first_child() {
        tag_box.remove(&c);
    }
    let file_tags = tags::get_tags(path);
    for k in &file_tags {
        if let Some((_, hex)) = tags::tag_info(k) {
            let dot = gtk4::DrawingArea::builder()
                .width_request(9)
                .height_request(9)
                .valign(gtk4::Align::Center)
                .build();
            let r = u8::from_str_radix(&hex[1..3], 16).unwrap_or(128) as f64 / 255.0;
            let g = u8::from_str_radix(&hex[3..5], 16).unwrap_or(128) as f64 / 255.0;
            let b = u8::from_str_radix(&hex[5..7], 16).unwrap_or(128) as f64 / 255.0;
            dot.set_draw_func(move |_, cr, w, h| {
                cr.set_source_rgb(r, g, b);
                cr.arc(
                    w as f64 / 2.0,
                    h as f64 / 2.0,
                    (w.min(h) as f64 / 2.0) - 0.5,
                    0.0,
                    std::f64::consts::TAU,
                );
                let _ = cr.fill();
            });
            tag_box.append(&dot);
        }
    }
    tag_box.set_visible(!file_tags.is_empty());
}

impl FileViews {
    pub fn new(callbacks: ViewCallbacks) -> Rc<Self> {
        let stack = gtk4::Stack::builder()
            .vexpand(true)
            .hexpand(true)
            .transition_type(gtk4::StackTransitionType::Crossfade)
            .transition_duration(150)
            .build();
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let sections = gtk4::SortListModel::new(Some(store.clone()), None::<gtk4::Sorter>);
        let selection = gtk4::MultiSelection::new(Some(sections.clone()));

        let list_view = gtk4::ColumnView::builder()
            .show_row_separators(false)
            .show_column_separators(false)
            .enable_rubberband(true)
            .css_classes(["file-view"])
            .build();
        list_view.set_model(Some(&selection));

        let grid_factory = gtk4::SignalListItemFactory::new();
        let grid_view = gtk4::GridView::builder()
            .factory(&grid_factory)
            .max_columns(10)
            .min_columns(1)
            .enable_rubberband(true)
            .css_classes(["file-grid"])
            .build();
        grid_view.set_model(Some(&selection));

        let list_scroll = gtk4::ScrolledWindow::builder()
            .child(&list_view)
            .vexpand(true)
            .hexpand(true)
            .build();
        let grid_scroll = gtk4::ScrolledWindow::builder()
            .child(&grid_view)
            .vexpand(true)
            .hexpand(true)
            .build();

        let miller_chain = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        let miller_scroll = gtk4::ScrolledWindow::builder()
            .child(&miller_chain)
            .vexpand(true)
            .hexpand(true)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        miller_scroll.add_css_class("miller-view");

        // Gallery view
        let gallery_root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .vexpand(true)
            .hexpand(true)
            .build();
        let g_center = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .vexpand(true)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .halign(gtk4::Align::Center)
            .margin_top(18)
            .margin_bottom(12)
            .margin_start(24)
            .margin_end(24)
            .build();
        let gallery_picture = gtk4::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk4::ContentFit::Contain)
            .vexpand(true)
            .hexpand(true)
            .visible(false)
            .build();
        gallery_picture.set_size_request(360, 260);
        let gallery_icon = gtk4::Image::builder().pixel_size(96).build();
        let gallery_name = gtk4::Label::builder()
            .css_classes(["title-2"])
            .ellipsize(pango::EllipsizeMode::Middle)
            .build();
        let gallery_meta = gtk4::Label::builder()
            .css_classes(["dim-label", "caption"])
            .build();
        g_center.append(&gallery_picture);
        g_center.append(&gallery_icon);
        g_center.append(&gallery_name);
        g_center.append(&gallery_meta);
        gallery_root.append(&g_center);

        let gallery_strip = gtk4::Box::builder().spacing(6).build();
        let gallery_strip_scroll = gtk4::ScrolledWindow::builder()
            .child(&gallery_strip)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .css_classes(["gallery-strip"])
            .build();
        gallery_root.append(&gallery_strip_scroll);

        // Empty / status page
        let empty = libadwaita::StatusPage::builder()
            .icon_name("folder-symbolic")
            .title("Pusty folder")
            .build();
        empty.add_css_class("compact");

        stack.add_named(&list_scroll, Some("list"));
        stack.add_named(&grid_scroll, Some("grid"));
        stack.add_named(&miller_scroll, Some("columns"));
        stack.add_named(&gallery_root, Some("gallery"));
        stack.add_named(&empty, Some("empty"));

        let views = Rc::new(Self {
            stack,
            store,
            selection,
            list_view,
            grid_view,
            miller_scroll,
            miller_chain,
            miller_selected: Rc::new(RefCell::new(None)),
            gallery_picture,
            gallery_icon,
            gallery_name,
            gallery_meta,
            gallery_strip,
            callbacks,
            current_dir: Rc::new(RefCell::new(PathBuf::from("/"))),
            mode: Rc::new(RefCell::new(ViewMode::List)),
            sort_cfg: Rc::new(RefCell::new((false, SortKey::Name, false))),
            sections,
            sort_syncing: Rc::new(Cell::new(false)),
            memory: RefCell::default(),
            apps_shown: Cell::new(false),
            dir_sizes: Rc::new(RefCell::new(HashMap::new())),
            size_labels: Rc::new(RefCell::new(Vec::new())),
            size_cancel: Rc::new(RefCell::new(Arc::new(AtomicBool::new(false)))),
        });

        views.setup_list_columns();
        views.setup_grid_factory(&grid_factory);
        views.setup_view_signals();
        views
    }

    fn setup_list_columns(&self) {
        // 1. Name column
        let f_name = gtk4::SignalListItemFactory::new();
        let sel_c = self.selection.clone();
        let store_c = self.store.clone();
        let cb = self.callbacks.clone();
        let st_ref = self.stack.clone();
        let lv_rb = self.list_view.clone();
        let on_rb: Rc<dyn Fn(bool)> = Rc::new(move |en| lv_rb.set_enable_rubberband(en));

        f_name.connect_setup(move |_, item| {
            let li = item.downcast_ref::<gtk4::ListItem>().unwrap();
            let hbox = gtk4::Box::builder()
                .spacing(10)
                .hexpand(true)
                .vexpand(true)
                .css_classes(["name-cell"])
                .height_request(scaled_px(36))
                .build();
            let drag_box = gtk4::Box::builder()
                .spacing(10)
                .halign(gtk4::Align::Start)
                .valign(gtk4::Align::Center)
                .build();
            let img = gtk4::Image::builder().pixel_size(scaled_px(32)).build();
            let lbl = gtk4::Label::builder()
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::Middle)
                .build();
            drag_box.append(&img);
            drag_box.append(&lbl);
            let spacer = gtk4::Box::builder().hexpand(true).build();
            let tag_box = gtk4::Box::builder()
                .spacing(4)
                .halign(gtk4::Align::End)
                .valign(gtk4::Align::Center)
                .visible(false)
                .build();
            hbox.append(&drag_box);
            hbox.append(&spacer);
            hbox.append(&tag_box);
            li.set_child(Some(&hbox));

            let entry_rc: Rc<RefCell<Option<FileEntry>>> = Rc::new(RefCell::new(None));
            unsafe { hbox.set_data("entry_rc", entry_rc.clone()) };

            attach_cell_context(&hbox, &sel_c, &store_c, &entry_rc, &cb.on_context_menu, &st_ref);
            attach_middle_tab(&hbox, &entry_rc, &cb.on_open_tab);

            let sel_drag = sel_c.clone();
            let store_drag = store_c.clone();
            let er_drag = entry_rc.clone();
            attach_drag_source(
                &drag_box,
                move || {
                    let clicked = er_drag.borrow().clone()?;
                    let mut selected = selected_entries_from(&sel_drag, &store_drag);
                    if !selected.iter().any(|e| e.path == clicked.path) {
                        for i in 0..store_drag.n_items() {
                            if let Some(obj) = store_drag.item(i).and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
                                if obj.borrow::<FileEntry>().path == clicked.path {
                                    sel_drag.select_item(i, true);
                                    break;
                                }
                            }
                        }
                        selected = vec![clicked];
                    }
                    Some(selected)
                },
                on_rb.clone(),
            );

            let er_drop = entry_rc.clone();
            attach_row_drop_target(
                &hbox,
                move || {
                    let e = er_drop.borrow();
                    e.as_ref().filter(|x| x.is_dir).map(|x| x.path.clone())
                },
                cb.on_drop.clone(),
            );
        });

        let current_dir = self.current_dir.clone();
        f_name.connect_bind(move |_, item| {
            let Some(li) = item.downcast_ref::<gtk4::ListItem>() else { return };
            let Some(obj) = li.item().and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) else { return };
            let entry = obj.borrow::<FileEntry>().clone();
            let Some(hbox) = li.child().and_then(|w| w.downcast::<gtk4::Box>().ok()) else { return };
            let Some(drag_box) = hbox.first_child().and_then(|w| w.downcast::<gtk4::Box>().ok()) else { return };
            let Some(img) = drag_box.first_child().and_then(|w| w.downcast::<gtk4::Image>().ok()) else { return };
            let Some(lbl) = img.next_sibling().and_then(|w| w.downcast::<gtk4::Label>().ok()) else { return };
            let Some(tag_box) = hbox.last_child().and_then(|w| w.downcast::<gtk4::Box>().ok()) else { return };

            img.remove_css_class("thumbnail");
            img.set_from_gicon(&icon_for_entry(&entry));
            let op = if entry.is_broken_symlink {
                0.5
            } else if entry.hidden {
                0.45
            } else {
                1.0
            };
            img.set_opacity(op);
            if entry.is_broken_symlink {
                hbox.add_css_class("broken-symlink");
                lbl.add_css_class("broken-symlink");
                hbox.set_tooltip_text(Some("Uszkodzone dowiązanie symboliczne"));
            } else {
                hbox.remove_css_class("broken-symlink");
                lbl.remove_css_class("broken-symlink");
                hbox.set_tooltip_text(None);
            }
            unsafe { img.set_data("thumb_path", entry.path.clone()) };
            if !entry.is_dir && !entry.is_broken_symlink {
                thumbs::load_thumbnail_async(&img, entry.path.clone(), entry.content_type.clone(), 48);
            }
            // Wynik z podfolderu: obok nazwy widać, gdzie leży.
            let base = current_dir.borrow().clone();
            match entry.path.parent().and_then(|p| p.strip_prefix(&base).ok()).filter(|r| !r.as_os_str().is_empty()) {
                Some(rel) if base != Path::new("/") => lbl.set_markup(&format!(
                    "{}  <span alpha=\"55%\" weight=\"normal\">{}</span>",
                    glib::markup_escape_text(&entry.name),
                    glib::markup_escape_text(&rel.to_string_lossy())
                )),
                _ => lbl.set_text(&entry.name),
            }
            render_tag_dots(&tag_box, &entry.path);

            unsafe {
                if let Some(rc) = hbox.data::<Rc<RefCell<Option<FileEntry>>>>("entry_rc") {
                    *rc.as_ref().borrow_mut() = Some(entry);
                }
            }
        });

        let col_name = gtk4::ColumnViewColumn::builder()
            .title("Nazwa")
            .factory(&f_name)
            .expand(true)
            .resizable(true)
            .sorter(&gtk4::CustomSorter::new(|_, _| gtk4::Ordering::Equal))
            .build();
        unsafe { col_name.set_data("sort_key", SortKey::Name) };
        self.list_view.append_column(&col_name);

        // 2. Size, Type, Date columns
        for (title, kind, sort_k, xalign, width) in [
            ("Rozmiar", "size", SortKey::Size, 1.0_f32, 95),
            ("Typ", "type", SortKey::Type, 0.0_f32, 160),
            ("Zmodyfikowano", "date", SortKey::Date, 0.0_f32, 150),
        ] {
            let f = gtk4::SignalListItemFactory::new();
            let sel_c = self.selection.clone();
            let store_c = self.store.clone();
            let cb = self.callbacks.clone();
            let st_ref = self.stack.clone();
            let size_labels_setup = self.size_labels.clone();
            let dir_sizes_bind = self.dir_sizes.clone();

            f.connect_setup(move |_, item| {
                let li = item.downcast_ref::<gtk4::ListItem>().unwrap();
                let lbl = gtk4::Label::builder()
                    .xalign(xalign)
                    .hexpand(true)
                    .vexpand(true)
                    .ellipsize(pango::EllipsizeMode::End)
                    .css_classes(["dim-label", "numeric"])
                    .build();
                li.set_child(Some(&lbl));

                let entry_rc: Rc<RefCell<Option<FileEntry>>> = Rc::new(RefCell::new(None));
                unsafe { lbl.set_data("entry_rc", entry_rc.clone()) };
                if kind == "size" {
                    size_labels_setup.borrow_mut().push(lbl.downgrade());
                }
                attach_cell_context(&lbl, &sel_c, &store_c, &entry_rc, &cb.on_context_menu, &st_ref);
            });

            f.connect_bind(move |_, item| {
                let Some(li) = item.downcast_ref::<gtk4::ListItem>() else { return };
                let Some(obj) = li.item().and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) else { return };
                let entry = obj.borrow::<FileEntry>().clone();
                let Some(lbl) = li.child().and_then(|w| w.downcast::<gtk4::Label>().ok()) else { return };
                let (txt, tooltip) = match kind {
                    "size" => {
                        if entry.is_dir {
                            if let Some(&(cnt, bytes, done)) = dir_sizes_bind.borrow().get(&entry.path) {
                                let sz = human_size(bytes);
                                if done {
                                    (sz.clone(), Some(format!("{sz} ({})", format_items_pl(cnt))))
                                } else {
                                    (format!("{sz}…"), Some(format!("Obliczanie: {sz} ({})…", format_items_pl(cnt))))
                                }
                            } else {
                                ("…".to_string(), Some("Obliczanie rozmiaru folderu…".to_string()))
                            }
                        } else {
                            (human_size(entry.size), None)
                        }
                    }
                    "type" => (
                        if entry.is_broken_symlink {
                            "Uszkodzony symlink".to_string()
                        } else if entry.is_dir {
                            "Folder".to_string()
                        } else {
                            gio::content_type_get_description(&entry.content_type).to_string()
                        },
                        None,
                    ),
                    "date" => (short_date(entry.mtime), None),
                    _ => (String::new(), None),
                };
                lbl.set_text(&txt);
                lbl.set_tooltip_text(tooltip.as_deref());
                unsafe {
                    if let Some(rc) = lbl.data::<Rc<RefCell<Option<FileEntry>>>>("entry_rc") {
                        *rc.as_ref().borrow_mut() = Some(entry);
                    }
                }
            });

            let col = gtk4::ColumnViewColumn::builder()
                .title(title)
                .factory(&f)
                .fixed_width(width)
                .resizable(true)
                .sorter(&gtk4::CustomSorter::new(|_, _| gtk4::Ordering::Equal))
                .build();
            unsafe { col.set_data("sort_key", sort_k) };
            self.list_view.append_column(&col);
        }

        if let Some(sorter) = self.list_view.sorter().and_then(|s| s.downcast::<gtk4::ColumnViewSorter>().ok()) {
            let on_sort = self.callbacks.on_sort.clone();
            let syncing = self.sort_syncing.clone();
            sorter.connect_changed(move |s, _| {
                if syncing.get() {
                    return;
                }
                if let Some(col) = s.primary_sort_column() {
                    if let Some(key) = unsafe { col.data::<SortKey>("sort_key").map(|k| *k.as_ref()) } {
                        on_sort(key, s.primary_sort_order() == gtk4::SortType::Descending);
                    }
                }
            });
        }
    }

    fn setup_grid_factory(&self, factory: &gtk4::SignalListItemFactory) {
        let sel_c = self.selection.clone();
        let store_c = self.store.clone();
        let cb = self.callbacks.clone();
        let st_ref = self.stack.clone();
        let gv_rb = self.grid_view.clone();
        let on_rb: Rc<dyn Fn(bool)> = Rc::new(move |en| gv_rb.set_enable_rubberband(en));

        factory.connect_setup(move |_, item| {
            let li = item.downcast_ref::<gtk4::ListItem>().unwrap();
            let outer = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(6)
                .hexpand(true)
                .vexpand(true)
                .css_classes(["grid-cell"])
                .build();
            let icon_wrap = gtk4::Box::builder()
                .halign(gtk4::Align::Center)
                .css_classes(["grid-icon-wrap"])
                .build();
            let img = gtk4::Image::builder().pixel_size(scaled_px(64)).build();
            icon_wrap.append(&img);
            let lbl = gtk4::Label::builder()
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .lines(2)
                .ellipsize(pango::EllipsizeMode::Middle)
                .justify(gtk4::Justification::Center)
                .halign(gtk4::Align::Center)
                .max_width_chars(14)
                .css_classes(["grid-label-pill"])
                .attributes(&no_hyphens())
                .build();
            outer.append(&icon_wrap);
            outer.append(&lbl);
            li.set_child(Some(&outer));

            let entry_rc: Rc<RefCell<Option<FileEntry>>> = Rc::new(RefCell::new(None));
            unsafe { outer.set_data("entry_rc", entry_rc.clone()) };
            attach_cell_context(&outer, &sel_c, &store_c, &entry_rc, &cb.on_context_menu, &st_ref);
            attach_middle_tab(&outer, &entry_rc, &cb.on_open_tab);

            for drag_target in [icon_wrap.upcast_ref::<gtk4::Widget>(), lbl.upcast_ref::<gtk4::Widget>()] {
                let sel_drag = sel_c.clone();
                let store_drag = store_c.clone();
                let er_drag = entry_rc.clone();
                attach_drag_source(
                    drag_target,
                    move || {
                        let clicked = er_drag.borrow().clone()?;
                        let mut selected = selected_entries_from(&sel_drag, &store_drag);
                        if !selected.iter().any(|e| e.path == clicked.path) {
                            for i in 0..store_drag.n_items() {
                                if let Some(obj) = store_drag.item(i).and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
                                    if obj.borrow::<FileEntry>().path == clicked.path {
                                        sel_drag.select_item(i, true);
                                        break;
                                    }
                                }
                            }
                            selected = vec![clicked];
                        }
                        Some(selected)
                    },
                    on_rb.clone(),
                );
            }

            let er_drop = entry_rc.clone();
            attach_row_drop_target(
                &outer,
                move || {
                    let e = er_drop.borrow();
                    e.as_ref().filter(|x| x.is_dir).map(|x| x.path.clone())
                },
                cb.on_drop.clone(),
            );
        });

        factory.connect_bind(|_, item| {
            let Some(li) = item.downcast_ref::<gtk4::ListItem>() else { return };
            let Some(obj) = li.item().and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) else { return };
            let entry = obj.borrow::<FileEntry>().clone();
            let Some(outer) = li.child().and_then(|w| w.downcast::<gtk4::Box>().ok()) else { return };
            let Some(icon_wrap) = outer.first_child().and_then(|w| w.downcast::<gtk4::Box>().ok()) else { return };
            let Some(img) = icon_wrap.first_child().and_then(|w| w.downcast::<gtk4::Image>().ok()) else { return };
            let Some(lbl) = outer.last_child().and_then(|w| w.downcast::<gtk4::Label>().ok()) else { return };

            img.remove_css_class("thumbnail");
            img.set_from_gicon(&icon_for_entry(&entry));
            let op = if entry.is_broken_symlink {
                0.5
            } else if entry.hidden {
                0.45
            } else {
                1.0
            };
            img.set_opacity(op);
            if entry.is_broken_symlink {
                outer.add_css_class("broken-symlink");
                lbl.add_css_class("broken-symlink");
                outer.set_tooltip_text(Some("Uszkodzone dowiązanie symboliczne"));
            } else {
                outer.remove_css_class("broken-symlink");
                lbl.remove_css_class("broken-symlink");
                outer.set_tooltip_text(None);
            }
            unsafe { img.set_data("thumb_path", entry.path.clone()) };
            if !entry.is_dir && !entry.is_broken_symlink {
                thumbs::load_thumbnail_async(&img, entry.path.clone(), entry.content_type.clone(), 160);
            }
            lbl.set_text(&entry.name);

            unsafe {
                if let Some(rc) = outer.data::<Rc<RefCell<Option<FileEntry>>>>("entry_rc") {
                    *rc.as_ref().borrow_mut() = Some(entry);
                }
            }
        });
    }

    fn setup_view_signals(self: &Rc<Self>) {
        let store_a = self.store.clone();
        let cb_a = self.callbacks.on_activate.clone();
        self.list_view.connect_activate(move |_, pos| {
            if let Some(obj) = store_a.item(pos).and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
                let e = obj.borrow::<FileEntry>().clone();
                cb_a(&e);
            }
        });

        let store_b = self.store.clone();
        let cb_b = self.callbacks.on_activate.clone();
        self.grid_view.connect_activate(move |_, pos| {
            if let Some(obj) = store_b.item(pos).and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
                let e = obj.borrow::<FileEntry>().clone();
                cb_b(&e);
            }
        });

        let views_weak = Rc::downgrade(self);
        self.selection.connect_selection_changed(move |_, _, _| {
            if let Some(v) = views_weak.upgrade() {
                v.sync_gallery_selection();
                (v.callbacks.on_selection_changed)();
            }
        });

        // Background drop target on list/grid
        for w in [self.list_view.upcast_ref::<gtk4::Widget>(), self.grid_view.upcast_ref::<gtk4::Widget>()] {
            let cur_dir = self.current_dir.clone();
            attach_row_drop_target(
                w,
                move || Some(cur_dir.borrow().clone()),
                self.callbacks.on_drop.clone(),
            );

            let bg_click = gtk4::GestureClick::builder().button(3).build();
            let cb_menu = self.callbacks.on_context_menu.clone();
            let st_ref = self.stack.clone();
            let w_weak = w.downgrade();
            bg_click.connect_pressed(move |_, _, x, y| {
                if let Some(ww) = w_weak.upgrade() {
                    if let Some(pt) = ww.compute_point(&st_ref, &gtk4::graphene::Point::new(x as f32, y as f32)) {
                        cb_menu(pt.x() as f64, pt.y() as f64, false);
                        return;
                    }
                }
                cb_menu(x, y, false);
            });
            w.add_controller(bg_click);

            // Click on empty background (no row/tile under pointer) unselects active items
            let bg_unselect = gtk4::GestureClick::builder().button(1).build();
            let sel_un = self.selection.clone();
            let ms_un = self.miller_selected.clone();
            let w_pick = w.downgrade();
            bg_unselect.connect_released(move |_, n_press, x, y| {
                if n_press != 1 {
                    return;
                }
                if let Some(ww) = w_pick.upgrade() {
                    if let Some(mut cur) = ww.pick(x, y, gtk4::PickFlags::DEFAULT) {
                        loop {
                            let cname = cur.css_name();
                            if cname == "row"
                                || cur.has_css_class("grid-cell")
                                || cur.has_css_class("name-cell")
                            {
                                return;
                            }
                            if cur == ww {
                                break;
                            }
                            match cur.parent() {
                                Some(p) => cur = p,
                                None => break,
                            }
                        }
                    }
                }
                sel_un.unselect_all();
                *ms_un.borrow_mut() = None;
            });
            w.add_controller(bg_unselect);
        }
    }

    fn scroll_adjustment(&self) -> Option<gtk4::Adjustment> {
        match *self.mode.borrow() {
            ViewMode::List => self.list_view.vadjustment(),
            ViewMode::Grid => self.grid_view.vadjustment(),
            _ => None,
        }
    }

    pub fn set_entries(self: &Rc<Self>, dir: &Path, entries: Vec<FileEntry>) {
        self.apps_shown.set(false);
        let previous = self.current_dir.replace(dir.to_path_buf());
        let moved = previous != dir;
        let here = (
            self.scroll_adjustment().map(|a| a.value()).unwrap_or(0.0),
            selected_entries_from(&self.selection, &self.store)
                .into_iter()
                .map(|e| e.path)
                .collect::<Vec<_>>(),
        );
        let (scroll, selected) = if moved {
            self.memory.borrow_mut().insert(previous.clone(), here);
            let remembered = self.memory.borrow().get(dir).cloned();
            match remembered {
                Some(found) => found,
                // W górę: zaznacz folder, z którego wychodzimy.
                None => (0.0, previous.ancestors().find(|a| a.parent() == Some(dir)).map(Path::to_path_buf).into_iter().collect()),
            }
        } else {
            here
        };
        let objs: Vec<glib::Object> = entries
            .iter()
            .map(|e| glib::BoxedAnyObject::new(e.clone()).upcast())
            .collect();
        let old_len = self.store.n_items();
        self.store.splice(0, old_len, &objs);
        let cur_mode = *self.mode.borrow();
        if cur_mode == ViewMode::Gallery {
            self.rebuild_gallery_strip(&entries);
        } else if cur_mode == ViewMode::Columns {
            self.rebuild_miller(dir);
        }
        self.refresh_visible_page();
        if !selected.is_empty() {
            self.select_paths(&selected);
        }
        if let Some(adj) = self.scroll_adjustment() {
            // Po przeliczeniu układu, inaczej zakres przewijania jest jeszcze stary.
            glib::timeout_add_local_once(std::time::Duration::from_millis(30), move || adj.set_value(scroll));
        }
        if moved {
            calcite::motion::fade_in(&self.stack);
        }
        self.start_dir_size_scan(&entries, !moved);
    }

    fn start_dir_size_scan(self: &Rc<Self>, entries: &[FileEntry], force_refresh: bool) {
        self.size_cancel.borrow().store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        *self.size_cancel.borrow_mut() = cancel.clone();

        let dirs: Vec<PathBuf> = entries
            .iter()
            .filter(|e| e.is_dir && !e.is_broken_symlink)
            .map(|e| e.path.clone())
            .collect();
        if dirs.is_empty() {
            return;
        }

        if force_refresh {
            let mut cache = self.dir_sizes.borrow_mut();
            for d in &dirs {
                cache.remove(d);
            }
        }

        let to_scan: Vec<PathBuf> = {
            let cache = self.dir_sizes.borrow();
            dirs.into_iter()
                .filter(|d| !cache.get(d).is_some_and(|x| x.2))
                .collect()
        };
        if to_scan.is_empty() {
            return;
        }

        let (tx, rx) = mpsc::channel::<(PathBuf, usize, u64, bool)>();
        let queue = Arc::new(Mutex::new(VecDeque::from(to_scan)));
        let workers = queue.lock().map(|q| q.len()).unwrap_or(1).clamp(1, 4);
        for _ in 0..workers {
            let q = queue.clone();
            let tx_w = tx.clone();
            let c_bg = cancel.clone();
            std::thread::spawn(move || {
                while !c_bg.load(Ordering::Relaxed) {
                    let Some(dir_path) = q.lock().ok().and_then(|mut g| g.pop_front()) else {
                        break;
                    };
                    let tx_p = tx_w.clone();
                    let p_msg = dir_path.clone();
                    let result = dir_size_progress(&dir_path, &c_bg, |cnt, bytes| {
                        let _ = tx_p.send((p_msg.clone(), cnt, bytes, false));
                    });
                    if let Some((cnt, bytes)) = result {
                        let _ = tx_w.send((dir_path, cnt, bytes, true));
                    }
                }
            });
        }
        drop(tx);

        let dir_sizes = self.dir_sizes.clone();
        let size_labels = self.size_labels.clone();
        let weak_self = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(80), move || {
            if cancel.load(Ordering::Relaxed) {
                return glib::ControlFlow::Break;
            }
            let mut updates: HashMap<PathBuf, (usize, u64, bool)> = HashMap::new();
            let mut disconnected = false;
            loop {
                match rx.try_recv() {
                    Ok((p, cnt, bytes, done)) => {
                        updates.insert(p, (cnt, bytes, done));
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }

            if !updates.is_empty() {
                let mut cache = dir_sizes.borrow_mut();
                for (p, val) in &updates {
                    cache.insert(p.clone(), *val);
                }
                drop(cache);

                let mut labels = size_labels.borrow_mut();
                labels.retain(|w| w.upgrade().is_some());
                for w in labels.iter() {
                    let Some(lbl) = w.upgrade() else { continue };
                    let path_opt = unsafe {
                        lbl.data::<Rc<RefCell<Option<FileEntry>>>>("entry_rc")
                            .and_then(|rc| rc.as_ref().borrow().as_ref().map(|e| e.path.clone()))
                    };
                    if let Some(p) = path_opt {
                        if let Some(&(cnt, bytes, done)) = updates.get(&p) {
                            let sz = human_size(bytes);
                            if done {
                                lbl.set_text(&sz);
                                lbl.set_tooltip_text(Some(&format!("{sz} ({})", format_items_pl(cnt))));
                            } else {
                                lbl.set_text(&format!("{sz}…"));
                                lbl.set_tooltip_text(Some(&format!(
                                    "Obliczanie: {sz} ({})…",
                                    format_items_pl(cnt)
                                )));
                            }
                        }
                    }
                }
                drop(labels);

                if let Some(views) = weak_self.upgrade() {
                    if *views.mode.borrow() == ViewMode::Gallery {
                        views.sync_gallery_selection();
                    }
                }
            }

            if disconnected {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    pub fn set_mode(self: &Rc<Self>, mode: ViewMode) {
        *self.mode.borrow_mut() = mode;
        if mode == ViewMode::Columns {
            let dir = self.current_dir.borrow().clone();
            self.rebuild_miller(&dir);
        } else if mode == ViewMode::Gallery {
            let mut all = Vec::with_capacity(self.store.n_items() as usize);
            for i in 0..self.store.n_items() {
                if let Some(obj) = self.store.item(i).and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
                    all.push(obj.borrow::<FileEntry>().clone());
                }
            }
            self.rebuild_gallery_strip(&all);
        }
        self.refresh_visible_page();
    }

    /// Lista plików jest wtedy pusta, więc nie ma na czym wykonać operacji na plikach.
    pub fn show_apps(&self, page: &gtk4::Box) {
        self.store.remove_all();
        if let Some(old) = self.stack.child_by_name("apps") {
            self.stack.remove(&old);
        }
        self.stack.add_named(page, Some("apps"));
        self.apps_shown.set(true);
        self.stack.set_visible_child_name("apps");
    }

    pub fn refresh_visible_page(&self) {
        if self.apps_shown.get() {
            self.stack.set_visible_child_name("apps");
            return;
        }
        let mode = *self.mode.borrow();
        if self.store.n_items() == 0 && mode != ViewMode::Columns {
            self.stack.set_visible_child_name("empty");
        } else {
            self.stack.set_visible_child_name(mode.as_str());
        }
    }

    pub fn set_sort_settings(&self, show_hidden: bool, sort_key: SortKey, sort_reverse: bool) {
        *self.sort_cfg.borrow_mut() = (show_hidden, sort_key, sort_reverse);
        self.sync_sort_arrow(sort_key, sort_reverse);
        self.sync_sections(sort_key, sort_reverse);
    }

    fn sync_sort_arrow(&self, key: SortKey, descending: bool) {
        let columns = self.list_view.columns();
        let column = (0..columns.n_items())
            .filter_map(|i| columns.item(i).and_downcast::<gtk4::ColumnViewColumn>())
            .find(|c| unsafe { c.data::<SortKey>("sort_key").map(|k| *k.as_ref()) } == Some(key));
        let order = if descending { gtk4::SortType::Descending } else { gtk4::SortType::Ascending };
        self.sort_syncing.set(true);
        // Bez wyzerowania GTK zostawia strzałkę także przy poprzedniej kolumnie.
        self.list_view.sort_by_column(None::<&gtk4::ColumnViewColumn>, order);
        self.list_view.sort_by_column(column.as_ref(), order);
        self.sort_syncing.set(false);
    }

    /// Nagłówki „Dzisiaj”, „Wczoraj”… mają sens tylko przy sortowaniu po dacie.
    fn sync_sections(&self, key: SortKey, descending: bool) {
        if key != SortKey::Date {
            self.list_view.set_header_factory(None::<&gtk4::ListItemFactory>);
            self.sections.set_section_sorter(None::<&gtk4::Sorter>);
            return;
        }
        let ages = date_group_starts();
        let group = move |obj: &glib::Object| {
            obj.downcast_ref::<glib::BoxedAnyObject>()
                .map(|o| date_group(o.borrow::<FileEntry>().mtime, ages))
                .unwrap_or(4)
        };
        self.sections.set_section_sorter(Some(&gtk4::CustomSorter::new(move |a, b| {
            let order = group(a).cmp(&group(b));
            if descending { order.into() } else { order.reverse().into() }
        })));
        let headers = gtk4::SignalListItemFactory::new();
        headers.connect_setup(|_, item| {
            if let Some(header) = item.downcast_ref::<gtk4::ListHeader>() {
                header.set_child(Some(&gtk4::Label::builder().xalign(0.0).css_classes(["date-heading"]).build()));
            }
        });
        headers.connect_bind(move |_, item| {
            let Some(header) = item.downcast_ref::<gtk4::ListHeader>() else { return };
            if let (Some(obj), Some(label)) = (header.item(), header.child().and_downcast::<gtk4::Label>()) {
                label.set_text(DATE_GROUPS[group(&obj)]);
            }
        });
        self.list_view.set_header_factory(Some(&headers));
    }

    pub fn select_paths(&self, paths: &[PathBuf]) -> Vec<FileEntry> {
        self.selection.unselect_all();
        let mut matched = Vec::new();
        let mut first = true;
        for i in 0..self.store.n_items() {
            if let Some(obj) = self.store.item(i).and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
                let entry = obj.borrow::<FileEntry>().clone();
                if paths.iter().any(|p| p == &entry.path || p.file_name() == entry.path.file_name() && p.parent() == entry.path.parent()) {
                    self.selection.select_item(i, first);
                    first = false;
                    matched.push(entry);
                }
            }
        }
        matched
    }

    pub fn selected_entries(&self) -> Vec<FileEntry> {
        if *self.mode.borrow() == ViewMode::Columns {
            if let Some(e) = self.miller_selected.borrow().clone() {
                return vec![e];
            }
        }
        selected_entries_from(&self.selection, &self.store)
    }

    pub fn step_selection(&self, delta: i32) {
        let n = self.store.n_items() as i32;
        if n == 0 {
            return;
        }
        let cur = (0..n as u32)
            .find(|&i| self.selection.is_selected(i))
            .map(|i| i as i32)
            .unwrap_or(0);
        let next = (cur + delta).clamp(0, n - 1) as u32;
        self.selection.select_item(next, true);
    }

    fn rebuild_gallery_strip(self: &Rc<Self>, entries: &[FileEntry]) {
        while let Some(c) = self.gallery_strip.first_child() {
            self.gallery_strip.remove(&c);
        }
        for (idx, entry) in entries.iter().take(200).enumerate() {
            let btn = gtk4::ToggleButton::builder()
                .css_classes(["flat", "gallery-thumb"])
                .build();
            let col = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(4)
                .width_request(72)
                .build();
            let img = gtk4::Image::from_gicon(&icon_for_entry(entry));
            img.set_pixel_size(40);
            unsafe { img.set_data("thumb_path", entry.path.clone()) };
            if !entry.is_dir {
                thumbs::load_thumbnail_async(&img, entry.path.clone(), entry.content_type.clone(), 96);
            }
            let lbl = gtk4::Label::builder()
                .label(&entry.name)
                .ellipsize(pango::EllipsizeMode::End)
                .max_width_chars(10)
                .css_classes(["caption"])
                .build();
            col.append(&img);
            col.append(&lbl);
            btn.set_child(Some(&col));

            let sel = self.selection.clone();
            btn.connect_toggled(move |b| {
                if b.is_active() {
                    sel.select_item(idx as u32, true);
                }
            });
            self.gallery_strip.append(&btn);
        }
        self.sync_gallery_selection();
    }

    fn sync_gallery_selection(&self) {
        let entries = selected_entries_from(&self.selection, &self.store);
        let entry = entries.into_iter().next().or_else(|| {
            self.store
                .item(0)
                .and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok())
                .map(|b| b.borrow::<FileEntry>().clone())
        });
        let Some(e) = entry else {
            self.gallery_picture.set_visible(false);
            self.gallery_icon.set_visible(false);
            self.gallery_name.set_text("");
            self.gallery_meta.set_text("");
            return;
        };

        self.gallery_name.set_text(&e.name);
        let mut parts = Vec::new();
        if e.is_dir {
            if let Some(&(cnt, bytes, done)) = self.dir_sizes.borrow().get(&e.path) {
                let suffix = if done { "" } else { "…" };
                parts.push(format!("{} ({}){suffix}", human_size(bytes), format_items_pl(cnt)));
            }
        } else {
            parts.push(human_size(e.size));
        }
        if e.mtime > 0 {
            parts.push(format_date(e.mtime));
        }
        self.gallery_meta.set_text(&parts.join("  ·  "));

        if !e.is_dir && e.content_type.starts_with("image/") && e.path.is_file() {
            self.gallery_picture.set_file(Some(&gio::File::for_path(&e.path)));
            self.gallery_picture.set_visible(true);
            self.gallery_icon.set_visible(false);
        } else {
            self.gallery_picture.set_visible(false);
            self.gallery_icon.set_from_gicon(&icon_for_entry(&e));
            self.gallery_icon.set_visible(true);
        }
    }

    fn rebuild_miller(self: &Rc<Self>, path: &Path) {
        while let Some(c) = self.miller_chain.first_child() {
            self.miller_chain.remove(&c);
        }
        *self.miller_selected.borrow_mut() = None;

        let mut chain = vec![path.to_path_buf()];
        let mut cur = path.to_path_buf();
        for _ in 0..2 {
            let Some(p) = cur.parent() else { break };
            if p == cur {
                break;
            }
            chain.insert(0, p.to_path_buf());
            cur = p.to_path_buf();
        }
        for dir in chain {
            self.append_miller_column(&dir);
        }
    }

    fn append_miller_column(self: &Rc<Self>, dir: &Path) {
        let col_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .width_request(230)
            .css_classes(["miller-column"])
            .build();
        let lb = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::Single)
            .css_classes(["navigation-sidebar", "miller-list"])
            .build();

        let cb_act = self.callbacks.on_activate.clone();
        lb.connect_row_activated(move |_, row| {
            let entry = unsafe { row.data::<FileEntry>("entry").map(|p| p.as_ref().clone()) };
            if let Some(e) = entry {
                if !e.is_dir {
                    cb_act(&e);
                }
            }
        });

        let sw = gtk4::ScrolledWindow::builder()
            .child(&lb)
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        col_box.append(&sw);
        self.miller_chain.append(&col_box);

        let dir_bg = dir.to_path_buf();
        let (show_hidden, sort_key, sort_rev) = *self.sort_cfg.borrow();
        let lb_fill = lb.clone();
        let views_fill = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let Ok(entries) = gio::spawn_blocking(move || {
                scan_dir(&dir_bg, show_hidden, sort_key, sort_rev).unwrap_or_default()
            })
            .await
            else {
                return;
            };
            let Some(views) = views_fill.upgrade() else { return };
            for entry in entries {
                let row = gtk4::ListBoxRow::new();
                let hbox = gtk4::Box::builder()
                    .spacing(8)
                    .margin_start(4)
                    .margin_end(4)
                    .margin_top(2)
                    .margin_bottom(2)
                    .build();
                let img = gtk4::Image::from_gicon(&icon_for_entry(&entry));
                img.set_pixel_size(scaled_px(18));
                let lbl = gtk4::Label::builder()
                    .label(&entry.name)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(pango::EllipsizeMode::End)
                    .build();
                if entry.is_broken_symlink {
                    img.set_opacity(0.5);
                    lbl.add_css_class("broken-symlink");
                    row.add_css_class("broken-symlink");
                    row.set_tooltip_text(Some("Uszkodzone dowiązanie symboliczne"));
                } else if entry.hidden {
                    img.set_opacity(0.45);
                }
                hbox.append(&img);
                hbox.append(&lbl);
                if entry.is_dir {
                    let chev = gtk4::Image::builder()
                        .icon_name("go-next-symbolic")
                        .pixel_size(12)
                        .css_classes(["miller-chevron"])
                        .build();
                    hbox.append(&chev);
                }
                row.set_child(Some(&hbox));
                unsafe { row.set_data("entry", entry.clone()) };

                let e_drag = entry.clone();
                attach_drag_source(&row, move || Some(vec![e_drag.clone()]), Rc::new(|_| {}));
                if entry.is_dir {
                    let d_path = entry.path.clone();
                    attach_row_drop_target(
                        &row,
                        move || Some(d_path.clone()),
                        views.callbacks.on_drop.clone(),
                    );
                }

                let g_ctx = gtk4::GestureClick::builder().button(3).build();
                let row_c = row.clone();
                let lb_c = lb_fill.clone();
                let ms = views.miller_selected.clone();
                let cb_menu = views.callbacks.on_context_menu.clone();
                let st_ref = views.stack.clone();
                let e_ctx = entry.clone();
                g_ctx.connect_pressed(move |gesture, _, x, y| {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    lb_c.select_row(Some(&row_c));
                    *ms.borrow_mut() = Some(e_ctx.clone());
                    if let Some(pt) =
                        row_c.compute_point(&st_ref, &gtk4::graphene::Point::new(x as f32, y as f32))
                    {
                        cb_menu(pt.x() as f64, pt.y() as f64, true);
                    } else {
                        cb_menu(x, y, true);
                    }
                });
                row.add_controller(g_ctx);
                lb_fill.append(&row);
            }
        });

        let views_weak = Rc::downgrade(self);
        let col_ref = col_box.clone();
        lb.connect_row_selected(move |_, opt_row| {
            let Some(views) = views_weak.upgrade() else { return };
            // Truncate columns to the right of col_ref
            let mut found = false;
            let mut to_remove = Vec::new();
            let mut ch = views.miller_chain.first_child();
            while let Some(w) = ch {
                let nxt = w.next_sibling();
                if found {
                    to_remove.push(w);
                } else if w == col_ref.clone().upcast::<gtk4::Widget>() {
                    found = true;
                }
                ch = nxt;
            }
            for w in to_remove {
                views.miller_chain.remove(&w);
            }

            let Some(row) = opt_row else {
                *views.miller_selected.borrow_mut() = None;
                return;
            };
            let entry = unsafe { row.data::<FileEntry>("entry").map(|p| p.as_ref().clone()) };
            let Some(entry) = entry else { return };
            *views.miller_selected.borrow_mut() = Some(entry.clone());
            (views.callbacks.on_selection_changed)();

            if entry.is_dir {
                views.append_miller_column(&entry.path);
                (views.callbacks.on_columns_nav)(entry.path.clone());
            } else {
                views.append_miller_preview(&entry);
            }
        });
    }

    fn append_miller_preview(&self, entry: &FileEntry) {
        let pbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .margin_top(24)
            .margin_bottom(16)
            .margin_start(18)
            .margin_end(18)
            .width_request(250)
            .build();
        if entry.content_type.starts_with("image/") && entry.path.is_file() {
            let pic = gtk4::Picture::builder()
                .can_shrink(true)
                .content_fit(gtk4::ContentFit::Contain)
                .height_request(160)
                .build();
            pic.set_file(Some(&gio::File::for_path(&entry.path)));
            pbox.append(&pic);
        } else {
            let img = gtk4::Image::from_gicon(&icon_for_entry(entry));
            img.set_pixel_size(72);
            pbox.append(&img);
        }
        pbox.append(
            &gtk4::Label::builder()
                .label(&entry.name)
                .css_classes(["heading"])
                .wrap(true)
                .justify(gtk4::Justification::Center)
                .build(),
        );
        let mut meta = vec![format!("Rozmiar: {}", human_size(entry.size))];
        if !entry.content_type.is_empty() {
            meta.push(format!("Typ: {}", entry.content_type));
        }
        if entry.mtime > 0 {
            meta.push(format!("Zmodyfikowano: {}", format_date(entry.mtime)));
        }
        pbox.append(
            &gtk4::Label::builder()
                .label(&meta.join("\n"))
                .css_classes(["dim-label", "caption"])
                .justify(gtk4::Justification::Center)
                .wrap(true)
                .build(),
        );
        let open_btn = gtk4::Button::builder()
            .label("Otwórz")
            .css_classes(["pill"])
            .halign(gtk4::Align::Center)
            .margin_top(6)
            .build();
        let cb = self.callbacks.on_activate.clone();
        let e_c = entry.clone();
        open_btn.connect_clicked(move |_| cb(&e_c));
        pbox.append(&open_btn);
        self.miller_chain.append(&pbox);
    }
}

fn selected_entries_from(sel: &gtk4::MultiSelection, store: &gio::ListStore) -> Vec<FileEntry> {
    let mut out = Vec::new();
    let bits = sel.selection();
    let n = store.n_items();
    for i in 0..n {
        if bits.contains(i) {
            if let Some(obj) = store.item(i).and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) {
                out.push(obj.borrow::<FileEntry>().clone());
            }
        }
    }
    out
}
