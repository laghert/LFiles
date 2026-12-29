use crate::crystalde::send_island_toast;
use crate::tags::TAGS;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Clone)]
pub struct SidebarItem {
    pub target: String,
    pub row: gtk4::ListBoxRow,
}

pub struct Sidebar {
    indicator: IndicatorBox,
    pub root: gtk4::Box,
    items: Rc<RefCell<Vec<SidebarItem>>>,
    list_places: gtk4::ListBox,
    list_bookmarks: gtk4::ListBox,
    list_tags: gtk4::ListBox,
    list_devices: gtk4::ListBox,
    _vol_mon: gio::VolumeMonitor,
    on_drop_cb: Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)>,
    on_drive_props_cb: Rc<dyn Fn(String, PathBuf)>,
}

use calcite::indicator::IndicatorBox;

fn make_section_label(title: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(title)
        .xalign(0.0)
        .css_classes(["cl-caps"])
        .build()
}

fn make_listbox() -> gtk4::ListBox {
    gtk4::ListBox::builder()
        .selection_mode(gtk4::SelectionMode::Single)
        .css_classes(["navigation-sidebar"])
        .build()
}

fn make_row(icon: Option<&str>, gicon: Option<&gio::Icon>, label: &str, dot_key: Option<&str>) -> gtk4::ListBoxRow {
    let row = gtk4::ListBoxRow::new();
    let hbox = gtk4::Box::builder()
        .spacing(12)
        .margin_start(6)
        .margin_end(4)
        .margin_top(2)
        .margin_bottom(2)
        .build();

    if let Some(key) = dot_key {
        let slot = gtk4::Box::builder().width_request(16).hexpand(false).build();
        let dot = calcite::ui::dot(key);
        dot.set_hexpand(true);
        slot.append(&dot);
        hbox.append(&slot);
    } else if let Some(gi) = gicon {
        let img = gtk4::Image::from_gicon(gi);
        hbox.append(&img);
    } else if let Some(name) = icon {
        let img = gtk4::Image::from_icon_name(name);
        hbox.append(&img);
    }

    let lbl = gtk4::Label::builder()
        .label(label)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    hbox.append(&lbl);
    row.set_child(Some(&hbox));
    row
}

impl Sidebar {
    pub fn new(
        on_open: impl Fn(&str) + 'static,
        on_drop_to_dir: impl Fn(Vec<PathBuf>, PathBuf, bool) + 'static,
        on_drive_props: impl Fn(String, PathBuf) + 'static,
    ) -> Rc<Self> {
        let vbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .margin_bottom(12)
            .build();

        let list_places = make_listbox();
        let list_bookmarks = make_listbox();
        let list_devices = make_listbox();
        let list_tags = make_listbox();

        vbox.append(&make_section_label("Miejsca"));
        vbox.append(&list_places);
        vbox.append(&list_bookmarks);
        vbox.append(&make_section_label("Urządzenia"));
        vbox.append(&list_devices);
        vbox.append(&make_section_label("Tagi"));
        vbox.append(&list_tags);

        let indicator = IndicatorBox::new();
        indicator.append(&vbox);
        indicator.set_radius(10.0);
        for lb in [&list_places, &list_bookmarks, &list_devices, &list_tags] {
            let ind = indicator.downgrade();
            lb.connect_row_selected(move |_, row| {
                if let (Some(ind), Some(row)) = (ind.upgrade(), row) {
                    ind.select(Some(row.upcast_ref()));
                }
            });
        }

        let scroll = gtk4::ScrolledWindow::builder()
            .child(&indicator)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .build();
        let root = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).vexpand(true).build();
        root.append(&scroll);
        let space = gtk4::Label::builder().xalign(0.0).css_classes(["cl-small"]).margin_start(10).margin_bottom(4).build();
        let home = gio::File::for_path(env::var_os("HOME").unwrap_or_default());
        if let Ok(info) = home.query_filesystem_info("filesystem::size,filesystem::free", gio::Cancellable::NONE) {
            space.set_text(&format!(
                "{} wolne z {}",
                crate::scanner::human_size(info.attribute_uint64("filesystem::free")),
                crate::scanner::human_size(info.attribute_uint64("filesystem::size")),
            ));
            root.append(&space);
        }

        let items = Rc::new(RefCell::new(Vec::new()));
        let vol_mon = gio::VolumeMonitor::get();

        let on_open: Rc<dyn Fn(&str)> = Rc::new(on_open);
        let on_drop: Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)> = Rc::new(on_drop_to_dir);
        let on_drive_props: Rc<dyn Fn(String, PathBuf)> = Rc::new(on_drive_props);

        let sb = Rc::new(Self {
            root,
            indicator,
            items,
            list_places,
            list_bookmarks,
            list_tags,
            list_devices,
            _vol_mon: vol_mon.clone(),
            on_drop_cb: on_drop.clone(),
            on_drive_props_cb: on_drive_props,
        });

        let sb_weak_bm = Rc::downgrade(&sb);
        sb.populate_places(&on_drop);
        sb.populate_bookmarks(&on_drop, sb_weak_bm);
        sb.populate_tags();
        sb.populate_devices(&on_drop);

        for lb in [&sb.list_places, &sb.list_bookmarks, &sb.list_devices, &sb.list_tags] {
            let items_ref = sb.items.clone();
            let cb = on_open.clone();
            let lb_all = [
                sb.list_places.clone(),
                sb.list_bookmarks.clone(),
                sb.list_devices.clone(),
                sb.list_tags.clone(),
            ];
            lb.connect_row_activated(move |activated_lb, row| {
                for other in &lb_all {
                    if other != activated_lb {
                        other.unselect_all();
                    }
                }
                if let Some(found) = items_ref.borrow().iter().find(|it| it.row == *row) {
                    cb(&found.target);
                }
            });
        }

        let sb_weak = Rc::downgrade(&sb);
        let on_drop_c = on_drop.clone();
        vol_mon.connect_mount_added(move |_, _| {
            if let Some(s) = sb_weak.upgrade() {
                s.populate_devices(&on_drop_c);
            }
        });
        let sb_weak = Rc::downgrade(&sb);
        let on_drop_c = on_drop.clone();
        vol_mon.connect_mount_removed(move |_, _| {
            if let Some(s) = sb_weak.upgrade() {
                s.populate_devices(&on_drop_c);
            }
        });

        sb
    }

    fn attach_drop(
        row: &gtk4::ListBoxRow,
        target: &str,
        on_drop: &Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)>,
    ) {
        if target.starts_with("tag://") || target == "trash:///" {
            return;
        }
        let dest = PathBuf::from(target);
        if !dest.is_dir() && target != crate::apps::LOCATION {
            return;
        }
        let drop = gtk4::DropTarget::new(
            gdk::FileList::static_type(),
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        let row_c = row.clone();
        drop.connect_enter(move |_, _, _| {
            row_c.add_css_class("drop-row");
            gdk::DragAction::MOVE
        });
        let row_c = row.clone();
        drop.connect_leave(move |_| {
            row_c.remove_css_class("drop-row");
        });
        let row_c = row.clone();
        let cb = on_drop.clone();
        drop.connect_drop(move |t, val, _, _| {
            row_c.remove_css_class("drop-row");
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
            cb(paths, dest.clone(), is_move);
            true
        });
        row.add_controller(drop);
    }

    fn add_item(
        &self,
        list: &gtk4::ListBox,
        icon: Option<&str>,
        gicon: Option<&gio::Icon>,
        label: &str,
        target: String,
        dot_key: Option<&str>,
        on_drop: Option<&Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)>>,
    ) {
        let row = make_row(icon, gicon, label, dot_key);
        if let Some(cb) = on_drop {
            Self::attach_drop(&row, &target, cb);
        }
        list.append(&row);
        self.items.borrow_mut().push(SidebarItem { target, row });
    }

    fn populate_places(&self, on_drop: &Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)>) {
        let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
        self.add_item(
            &self.list_places,
            Some("user-home-symbolic"),
            None,
            "Katalog domowy",
            home.to_string_lossy().to_string(),
            None,
            Some(on_drop),
        );
        self.add_item(
            &self.list_places,
            Some("application-x-executable-symbolic"),
            None,
            "Aplikacje",
            crate::apps::LOCATION.to_string(),
            None,
            Some(on_drop),
        );
        let user_dirs = [
            (glib::UserDirectory::Desktop, "user-desktop-symbolic", "Pulpit"),
            (glib::UserDirectory::Documents, "folder-documents-symbolic", "Dokumenty"),
            (glib::UserDirectory::Downloads, "folder-download-symbolic", "Pobrane"),
            (glib::UserDirectory::Music, "folder-music-symbolic", "Muzyka"),
            (glib::UserDirectory::Pictures, "folder-pictures-symbolic", "Obrazy"),
            (glib::UserDirectory::Videos, "folder-videos-symbolic", "Wideo"),
        ];
        for (dir_type, icon, label) in user_dirs {
            if let Some(p) = glib::user_special_dir(dir_type) {
                if p.is_dir() && p != home {
                    self.add_item(
                        &self.list_places,
                        Some(icon),
                        None,
                        label,
                        p.to_string_lossy().to_string(),
                        None,
                        Some(on_drop),
                    );
                }
            }
        }
        let trash_row = make_row(Some("user-trash-symbolic"), None, "Kosz", None);
        let empty_btn = gtk4::Button::builder()
            .icon_name("edit-clear-all-symbolic")
            .tooltip_text("Opróżnij kosz")
            .css_classes(["flat", "row-eject"])
            .valign(gtk4::Align::Center)
            .build();
        empty_btn.connect_clicked(|_| {
            let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
            for sub in ["files", "info"] {
                let d = home.join(".local/share/Trash").join(sub);
                if let Ok(rd) = fs::read_dir(&d) {
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.is_dir() && !p.is_symlink() {
                            let _ = fs::remove_dir_all(&p);
                        } else {
                            let _ = fs::remove_file(&p);
                        }
                    }
                }
            }
            send_island_toast("Kosz opróżniony", "Usunięto wszystkie elementy", "user-trash-symbolic");
        });
        if let Some(hbox) = trash_row.child().and_then(|c| c.downcast::<gtk4::Box>().ok()) {
            hbox.append(&empty_btn);
        }
        self.list_places.append(&trash_row);
        self.items.borrow_mut().push(SidebarItem {
            target: "trash:///".to_string(),
            row: trash_row,
        });
    }

    fn bookmarks_file() -> PathBuf {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config")
            })
            .join("gtk-3.0")
            .join("bookmarks")
    }

    pub fn toggle_bookmark(self: &Rc<Self>, path: &std::path::Path) -> bool {
        let uri = gio::File::for_path(path).uri().to_string();
        let cfg = Self::bookmarks_file();
        let existing = fs::read_to_string(&cfg).unwrap_or_default();
        let mut lines: Vec<String> = existing
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        let had = lines.iter().any(|l| l.split_whitespace().next() == Some(uri.as_str()));
        if had {
            lines.retain(|l| l.split_whitespace().next() != Some(uri.as_str()));
        } else {
            lines.push(uri);
        }
        if let Some(parent) = cfg.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut out = lines.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = fs::write(&cfg, out);
        self.refresh_bookmarks();
        !had
    }

    pub fn refresh_bookmarks(self: &Rc<Self>) {
        while let Some(c) = self.list_bookmarks.first_child() {
            self.list_bookmarks.remove(&c);
        }
        self.items
            .borrow_mut()
            .retain(|it| it.row.parent().as_ref() != Some(self.list_bookmarks.upcast_ref()));
        let cb = self.on_drop_cb.clone();
        self.populate_bookmarks(&cb, Rc::downgrade(self));
    }

    fn populate_bookmarks(
        &self,
        on_drop: &Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)>,
        sb_weak: std::rc::Weak<Self>,
    ) {
        let cfg = Self::bookmarks_file();
        let Ok(raw) = fs::read_to_string(cfg) else { return };
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut parts = trimmed.splitn(2, ' ');
            let uri = parts.next().unwrap_or("");
            let custom = parts.next();
            let f = gio::File::for_uri(uri);
            if let Some(p) = f.path() {
                if p.is_dir() {
                    let label = custom
                        .map(|s| s.to_string())
                        .or_else(|| p.file_name().map(|n| n.to_string_lossy().to_string()))
                        .unwrap_or_else(|| p.to_string_lossy().to_string());
                    let row = make_row(Some("folder-symbolic"), None, &label, None);
                    let target = p.to_string_lossy().to_string();
                    Self::attach_drop(&row, &target, on_drop);
                    let rm_btn = gtk4::Button::builder()
                        .icon_name("window-close-symbolic")
                        .tooltip_text("Usuń z zakładek")
                        .css_classes(["flat", "row-eject"])
                        .valign(gtk4::Align::Center)
                        .build();
                    let sw = sb_weak.clone();
                    let p_rm = p.clone();
                    rm_btn.connect_clicked(move |_| {
                        if let Some(s) = sw.upgrade() {
                            s.toggle_bookmark(&p_rm);
                        }
                    });
                    if let Some(hbox) = row.child().and_then(|c| c.downcast::<gtk4::Box>().ok()) {
                        hbox.append(&rm_btn);
                    }
                    self.list_bookmarks.append(&row);
                    self.items.borrow_mut().push(SidebarItem { target, row });
                }
            }
        }
    }

    fn populate_tags(&self) {
        for (key, label, _) in TAGS {
            self.add_item(
                &self.list_tags,
                None,
                None,
                label,
                format!("tag://{key}"),
                Some(key),
                None,
            );
        }
    }

    fn add_drive_row(
        &self,
        icon: Option<&str>,
        gicon: Option<&gio::Icon>,
        name: &str,
        mount_path: &std::path::Path,
        mount: Option<&gio::Mount>,
        size_override: Option<(u64, u64)>,
        on_drop: &Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)>,
    ) {
        let row = gtk4::ListBoxRow::new();
        let outer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(3)
            .margin_start(6)
            .margin_end(4)
            .margin_top(4)
            .margin_bottom(4)
            .build();

        let top = gtk4::Box::builder().spacing(10).build();
        if let Some(gi) = gicon {
            top.append(&gtk4::Image::from_gicon(gi));
        } else if let Some(ic) = icon {
            top.append(&gtk4::Image::from_icon_name(ic));
        }
        top.append(
            &gtk4::Label::builder()
                .label(name)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build(),
        );

        let info_btn = gtk4::Button::builder()
            .icon_name("dialog-information-symbolic")
            .tooltip_text("Właściwości dysku (wykres)")
            .css_classes(["flat", "row-eject"])
            .valign(gtk4::Align::Center)
            .build();
        let dp_cb = self.on_drive_props_cb.clone();
        let d_name = name.to_string();
        let d_path = mount_path.to_path_buf();
        info_btn.connect_clicked(move |_| dp_cb(d_name.clone(), d_path.clone()));
        top.append(&info_btn);

        if let Some(m) = mount {
            if m.can_unmount() || m.can_eject() {
                let eject_btn = gtk4::Button::builder()
                    .icon_name("media-eject-symbolic")
                    .tooltip_text("Wysuń / Odmontuj")
                    .css_classes(["flat", "row-eject"])
                    .valign(gtk4::Align::Center)
                    .build();
                let m_c = m.clone();
                let name_c = name.to_string();
                eject_btn.connect_clicked(move |_| {
                    let n = name_c.clone();
                    if m_c.can_eject() {
                        m_c.eject_with_operation(
                            gio::MountUnmountFlags::NONE,
                            gio::MountOperation::NONE,
                            gio::Cancellable::NONE,
                            move |res| {
                                if res.is_ok() {
                                    send_island_toast("Wysunięto napęd", &n, "media-eject-symbolic");
                                }
                            },
                        );
                    } else {
                        m_c.unmount_with_operation(
                            gio::MountUnmountFlags::NONE,
                            gio::MountOperation::NONE,
                            gio::Cancellable::NONE,
                            move |res| {
                                if res.is_ok() {
                                    send_island_toast("Odmontowano napęd", &n, "media-eject-symbolic");
                                }
                            },
                        );
                    }
                });
                top.append(&eject_btn);
            }
        }
        outer.append(&top);

        // Disk usage % bar
        let sizes = if let Some((used, total)) = size_override {
            Some((total.saturating_sub(used), total))
        } else {
            let f = gio::File::for_path(crate::fileops::data_mount(Path::new(mount_path)));
            f.query_filesystem_info("filesystem::size,filesystem::free", gio::Cancellable::NONE)
                .ok()
                .map(|info| {
                    let total = info.attribute_uint64("filesystem::size");
                    let free = info.attribute_uint64("filesystem::free");
                    (free, total)
                })
        };
        if let Some((free, total)) = sizes {
            if total > 0 {
                let used = total.saturating_sub(free);
                let frac = (used as f64 / total as f64).clamp(0.0, 1.0);
                let bar = gtk4::LevelBar::builder()
                    .min_value(0.0)
                    .max_value(1.0)
                    .value(frac)
                    .build();
                let sub = gtk4::Label::builder()
                    .label(&format!(
                        "{:.0}% zajęte · {} wolne",
                        frac * 100.0,
                        crate::scanner::human_size(free)
                    ))
                    .xalign(0.0)
                    .css_classes(["dim-label", "caption"])
                    .build();
                outer.append(&bar);
                outer.append(&sub);
            }
        }

        row.set_child(Some(&outer));
        let target = mount_path.to_string_lossy().to_string();
        Self::attach_drop(&row, &target, on_drop);
        self.list_devices.append(&row);
        self.items.borrow_mut().push(SidebarItem { target, row });
    }

    fn populate_devices(&self, on_drop: &Rc<dyn Fn(Vec<PathBuf>, PathBuf, bool)>) {
        while let Some(c) = self.list_devices.first_child() {
            self.list_devices.remove(&c);
        }
        self.items
            .borrow_mut()
            .retain(|it| it.row.parent().as_ref() != Some(self.list_devices.upcast_ref()));

        if let Ok(demo) = std::env::var("LFILES_DEMO_DRIVES") {
            for spec in demo.split(';').filter(|s| !s.trim().is_empty()) {
                let parts: Vec<&str> = spec.split('|').collect();
                if parts.len() >= 4 {
                    let name = parts[0];
                    let path = std::path::Path::new(parts[1]);
                    let used: u64 = parts[2].parse().unwrap_or(0);
                    let total: u64 = parts[3].parse().unwrap_or(1);
                    let icon = if name.contains("NAS") || name.contains("Backup") {
                        "network-server-symbolic"
                    } else {
                        "drive-harddisk-symbolic"
                    };
                    self.add_drive_row(Some(icon), None, name, path, None, Some((used, total)), on_drop);
                }
            }
            return;
        }

        self.add_drive_row(
            Some("drive-harddisk-symbolic"),
            None,
            "System plików (/)",
            std::path::Path::new("/"),
            None,
            None,
            on_drop,
        );
        self.add_item(
            &self.list_devices,
            Some("network-server-symbolic"),
            None,
            "Połącz z serwerem…",
            "connect:///".to_string(),
            None,
            None,
        );

        for mount in self._vol_mon.mounts() {
            let root = mount.root();
            if let Some(p) = root.path() {
                if p == PathBuf::from("/") {
                    continue;
                }
                let name = mount.name().to_string();
                let icon = mount.icon();
                self.add_drive_row(None, Some(&icon), &name, &p, Some(&mount), None, on_drop);
            }
        }
    }

    pub fn select_target(&self, target: &str) {
        self.indicator.select(None);
        for lb in [&self.list_places, &self.list_bookmarks, &self.list_devices, &self.list_tags] {
            lb.unselect_all();
        }
        for it in self.items.borrow().iter() {
            if it.target == target {
                if let Some(parent) = it.row.parent().and_then(|p| p.downcast::<gtk4::ListBox>().ok()) {
                    parent.select_row(Some(&it.row));
                }
                break;
            }
        }
    }
}
