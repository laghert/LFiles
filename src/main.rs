#![allow(dead_code)]

mod apps;
mod crystalde;
mod dbus_fm;
mod fileops;
mod folder_colors;
mod scanner;
mod settings;
mod tags;
mod thumbs;
mod tools;
mod ui;

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::env;
use std::rc::Rc;

fn has_vulkan_icd() -> bool {
    for dir in ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d"] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            if rd.flatten().any(|e| {
                e.path().extension().and_then(|x| x.to_str()) == Some("json")
            }) {
                return true;
            }
        }
    }
    false
}

fn has_gl_dri() -> bool {
    std::path::Path::new("/dev/dri").exists()
        && (std::path::Path::new("/usr/lib/libEGL.so.1").exists()
            || std::path::Path::new("/usr/lib/x86_64-linux-gnu/libEGL.so.1").exists())
}

fn ensure_local_bin_in_path() {
    if let Some(home) = env::var_os("HOME") {
        let local_bin = std::path::PathBuf::from(home).join(".local").join("bin");
        let cur = env::var_os("PATH").unwrap_or_default();
        let mut paths: Vec<std::path::PathBuf> = env::split_paths(&cur).collect();
        if !paths.iter().any(|p| p == &local_bin) {
            paths.insert(0, local_bin);
            if let Ok(joined) = env::join_paths(paths) {
                unsafe { env::set_var("PATH", joined) };
            }
        }
    }
}

fn configure_gsk_renderer() {
    if env::var_os("GSK_RENDERER").is_some() {
        return;
    }
    let chosen = if has_vulkan_icd() && std::path::Path::new("/dev/dri").exists() {
        "vulkan"
    } else if has_gl_dri() {
        "gl"
    } else {
        "cairo"
    };
    unsafe { env::set_var("GSK_RENDERER", chosen) };
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-v") {
        println!("{} 2.1.0", ui::window::APP_NAME);
        return glib::ExitCode::SUCCESS;
    }

    ensure_local_bin_in_path();
    configure_gsk_renderer();

    let mut flags = gio::ApplicationFlags::HANDLES_OPEN;
    if env::var_os("LFILES_NON_UNIQUE").is_some() {
        flags |= gio::ApplicationFlags::NON_UNIQUE;
    }

    let app = adw::Application::builder()
        .application_id(ui::window::APP_ID)
        .flags(flags)
        .build();

    let active_win: Rc<RefCell<Option<Rc<ui::window::AppWindow>>>> = Rc::new(RefCell::new(None));
    let _fm1_owner: Rc<RefCell<Option<gio::OwnerId>>> = Rc::new(RefCell::new(None));

    let aw_dbus = active_win.clone();
    let fm1_slot = _fm1_owner.clone();
    app.connect_startup(move |_| {
        ui::window::apply_theme_and_css();
        let aw_ref = aw_dbus.clone();
        *fm1_slot.borrow_mut() = dbus_fm::register_file_manager1(move |req| {
            let binding = aw_ref.borrow();
            let Some(aw) = binding.as_ref() else { return };
            match req {
                dbus_fm::Fm1Request::ShowFolders(uris) => {
                    for (i, uri) in uris.into_iter().enumerate() {
                        if i == 0 {
                            aw.navigate(&uri, true);
                        } else {
                            aw.new_tab(&uri);
                        }
                    }
                    aw.win.present();
                }
                dbus_fm::Fm1Request::ShowItems(uris) => {
                    let mut by_parent: Vec<(String, Vec<std::path::PathBuf>)> = Vec::new();
                    for uri in uris {
                        let f = gio::File::for_uri(&uri);
                        let parent_uri = f
                            .parent()
                            .map(|p| p.uri().to_string())
                            .unwrap_or_else(|| uri.clone());
                        let path = f.path().unwrap_or_else(|| std::path::PathBuf::from(&uri));
                        if let Some((_, list)) = by_parent.iter_mut().find(|(p, _)| p == &parent_uri) {
                            list.push(path);
                        } else {
                            by_parent.push((parent_uri, vec![path]));
                        }
                    }
                    for (i, (parent_uri, items)) in by_parent.into_iter().enumerate() {
                        if i > 0 {
                            aw.new_tab(&parent_uri);
                        }
                        aw.navigate_and_select(&parent_uri, items, false);
                    }
                    aw.win.present();
                }
                dbus_fm::Fm1Request::ShowItemProperties(uris) => {
                    let mut by_parent: Vec<(String, Vec<std::path::PathBuf>)> = Vec::new();
                    for uri in uris {
                        let f = gio::File::for_uri(&uri);
                        let parent_uri = f
                            .parent()
                            .map(|p| p.uri().to_string())
                            .unwrap_or_else(|| uri.clone());
                        let path = f.path().unwrap_or_else(|| std::path::PathBuf::from(&uri));
                        if let Some((_, list)) = by_parent.iter_mut().find(|(p, _)| p == &parent_uri) {
                            list.push(path);
                        } else {
                            by_parent.push((parent_uri, vec![path]));
                        }
                    }
                    for (i, (parent_uri, items)) in by_parent.into_iter().enumerate() {
                        if i > 0 {
                            aw.new_tab(&parent_uri);
                        }
                        aw.navigate_and_select(&parent_uri, items, true);
                    }
                    aw.win.present();
                }
            }
        });
    });

    let aw_act = active_win.clone();
    app.connect_activate(move |app| {
        let home = env::var("HOME").unwrap_or_else(|_| "/".to_string());
        let aw = ui::window::AppWindow::new(app, &home);
        *aw_act.borrow_mut() = Some(aw.clone());
        aw.win.present();
    });

    let aw_open = active_win.clone();
    app.connect_open(move |app, files, _| {
        let loc = files
            .first()
            .and_then(|f| f.path())
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| env::var("HOME").unwrap_or_else(|_| "/".to_string()));
        if let Some(existing) = aw_open.borrow().as_ref() {
            existing.navigate(&loc, true);
            existing.win.present();
        } else {
            let aw = ui::window::AppWindow::new(app, &loc);
            *aw_open.borrow_mut() = Some(aw.clone());
            aw.win.present();
        }
    });

    app.run()
}
