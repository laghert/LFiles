//! Siatka zainstalowanych programów w miejscu listy plików.

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, pango};
use std::path::PathBuf;
use std::rc::Rc;

fn uninstall(tile: &gtk4::Box, id: &str) {
    let popover = gtk4::Popover::new();
    let button = gtk4::Button::builder().label("Odinstaluj…").css_classes(["flat"]).build();
    popover.set_child(Some(&button));
    popover.set_parent(tile);
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    let (id, weak) = (id.to_string(), popover.downgrade());
    button.connect_clicked(move |_| {
        if let Some(p) = weak.upgrade() {
            p.popdown();
        }
        // Amethyst pyta o potwierdzenie i usuwa; program systemowy odrzuci.
        if let Ok(mut child) = std::process::Command::new("amethyst").args(["uninstall", &id]).spawn() {
            std::thread::spawn(move || child.wait());
        }
    });
    popover.popup();
}

pub fn build(on_drop: Rc<dyn Fn(Vec<PathBuf>)>) -> gtk4::Box {
    let page = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(12).margin_top(12).margin_bottom(12).margin_start(16).margin_end(16).build();
    let search = gtk4::SearchEntry::builder().placeholder_text("Szukaj aplikacji").halign(gtk4::Align::Center).width_request(320).build();
    page.append(&search);
    let grid = gtk4::FlowBox::builder().selection_mode(gtk4::SelectionMode::None).homogeneous(true).max_children_per_line(12).min_children_per_line(3).valign(gtk4::Align::Start).activate_on_single_click(true).build();

    let theme = gdk::Display::default().map(|d| gtk4::IconTheme::for_display(&d));
    let mut apps: Vec<gio::AppInfo> = gio::AppInfo::all().into_iter().filter(|a| a.should_show()).collect();
    apps.sort_by_key(|a| a.display_name().to_lowercase());
    let shown = Rc::new(apps.clone());
    for app in &apps {
        let tile = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(6).margin_top(8).margin_bottom(8).build();
        let icon = gtk4::Image::from_icon_name("application-x-executable");
        icon.set_pixel_size(64);
        if let Some(i) = app.icon().filter(|i| theme.as_ref().is_none_or(|t| t.has_gicon(i))) {
            icon.set_from_gicon(&i);
        }
        tile.append(&icon);
        let name = app.display_name();
        tile.append(&gtk4::Label::builder().label(name.as_str()).ellipsize(pango::EllipsizeMode::End).width_chars(12).max_width_chars(12).build());
        tile.set_tooltip_text(Some(&name));
        if let Some(id) = app.id() {
            let click = gtk4::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
            let weak = tile.downgrade();
            click.connect_pressed(move |_, _, _, _| {
                if let Some(tile) = weak.upgrade() {
                    uninstall(&tile, &id);
                }
            });
            tile.add_controller(click);
        }
        grid.append(&tile);
    }

    let query = search.clone();
    let names = shown.clone();
    grid.set_filter_func(move |child| {
        let q = query.text().to_lowercase();
        names.get(child.index() as usize).is_some_and(|a| a.display_name().to_lowercase().contains(q.as_str()))
    });
    let g = grid.clone();
    search.connect_search_changed(move |_| g.invalidate_filter());
    grid.connect_child_activated(move |_, child| {
        if let Some(app) = shown.get(child.index() as usize) {
            let context = gdk::Display::default().map(|d| d.app_launch_context());
            if let Err(e) = app.launch(&[], context.as_ref()) {
                eprintln!("{}: {e}", app.display_name());
            }
        }
    });

    page.append(&gtk4::ScrolledWindow::builder().child(&grid).vexpand(true).hscrollbar_policy(gtk4::PolicyType::Never).build());
    page.append(&gtk4::Label::builder().label("Przeciągnij tu program, żeby go zainstalować. Prawy przycisk odinstalowuje.").wrap(true).css_classes(["dim-label"]).build());

    let target = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY | gdk::DragAction::MOVE);
    target.connect_drop(move |_, value, _, _| {
        let Ok(list) = value.get::<gdk::FileList>() else { return false };
        let paths: Vec<PathBuf> = list.files().into_iter().filter_map(|f| f.path()).collect();
        on_drop(paths);
        true
    });
    page.add_controller(target);
    page
}
