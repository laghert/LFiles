use crate::crystalde::send_island_toast;
use crate::scanner::{FileEntry, format_date, human_size};
use crate::tools::{self, AudioTags};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub fn show_checksum_dialog(parent: &adw::ApplicationWindow, entry: &FileEntry) {
    let win = adw::Dialog::builder()
                .title(&format!("Sumy kontrolne — {}", entry.name))
        .content_width(580)
        .content_height(380)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .build();

    let make_row = |title: &str| -> adw::ActionRow {
        let r = adw::ActionRow::builder()
            .title(title)
            .subtitle("Obliczanie…")
            .subtitle_selectable(true)
            .build();
        r
    };

    let row_md5 = make_row("MD5");
    let row_sha256 = make_row("SHA-256");
    let row_sha512 = make_row("SHA-512");
    list.append(&row_md5);
    list.append(&row_sha256);
    list.append(&row_sha512);
    vbox.append(&list);

    let cmp_group = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .build();
    let cmp_entry = adw::EntryRow::builder().title("Porównaj z oczekiwaną sumą").build();
    let cmp_status = adw::ActionRow::builder().title("Wynik porównania").subtitle("Wklej hash powyżej").build();
    cmp_group.append(&cmp_entry);
    cmp_group.append(&cmp_status);
    vbox.append(&cmp_group);

    tv.set_content(Some(&vbox));
    win.set_child(Some(&tv));
    win.present(Some(parent));

    let path = entry.path.clone();
    let hashes = Rc::new(std::cell::RefCell::new((String::new(), String::new(), String::new())));
    let hashes_c = hashes.clone();
    let r1 = row_md5.clone();
    let r2 = row_sha256.clone();
    let r3 = row_sha512.clone();

    glib::MainContext::default().spawn_local(async move {
        let Ok(res) = gio::spawn_blocking(move || tools::compute_checksums(&path)).await else {
            return;
        };
        match res {
            Ok((m, s256, s512)) => {
                r1.set_subtitle(&m);
                r2.set_subtitle(&s256);
                r3.set_subtitle(&s512);
                *hashes_c.borrow_mut() = (m, s256, s512);
            }
            Err(e) => {
                r1.set_subtitle(&format!("Błąd: {e}"));
            }
        }
    });

    cmp_entry.connect_changed(move |e| {
        let want = e.text().trim().to_ascii_lowercase();
        if want.is_empty() {
            cmp_status.set_subtitle("Wklej hash powyżej");
            return;
        }
        let (m, s256, s512) = &*hashes.borrow();
        if want == *m || want == *s256 || want == *s512 {
            cmp_status.set_subtitle("✓ ZGODNA suma kontrolna");
        } else {
            cmp_status.set_subtitle("✗ NIEZGODNA suma kontrolna");
        }
    });
}

pub fn show_batch_rename_dialog(
    parent: &adw::ApplicationWindow,
    entries: Vec<FileEntry>,
    on_done: impl Fn() + 'static,
) {
    let win = adw::Dialog::builder()
                .title(&format!("Masowa zmiana nazw ({} elem.)", entries.len()))
        .content_width(600)
        .content_height(460)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    let hb = adw::HeaderBar::new();
    let apply_btn = gtk4::Button::builder()
        .label("Zmień nazwy")
        .css_classes(["suggested-action"])
        .build();
    hb.pack_end(&apply_btn);
    tv.add_top_bar(&hb);

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .margin_top(14)
        .margin_bottom(14)
        .margin_start(16)
        .margin_end(16)
        .build();

    let controls = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .build();
    let find_row = adw::EntryRow::builder().title("Znajdź tekst").build();
    let repl_row = adw::EntryRow::builder().title("Zamień na").build();
    let prefix_row = adw::EntryRow::builder().title("Prefiks (opcjonalnie)").build();
    let num_row = adw::SwitchRow::builder().title("Dodaj numerację (001, 002…)").active(false).build();
    controls.append(&find_row);
    controls.append(&repl_row);
    controls.append(&prefix_row);
    controls.append(&num_row);
    vbox.append(&controls);

    let preview_list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .build();
    let sw = gtk4::ScrolledWindow::builder()
        .child(&preview_list)
        .vexpand(true)
        .build();
    vbox.append(&sw);

    tv.set_content(Some(&vbox));
    win.set_child(Some(&tv));

    let compute_names = {
        let entries = entries.clone();
        let find_row = find_row.clone();
        let repl_row = repl_row.clone();
        let prefix_row = prefix_row.clone();
        let num_row = num_row.clone();
        move || -> Vec<(PathBuf, String)> {
            let f = find_row.text().to_string();
            let r = repl_row.text().to_string();
            let pfx = prefix_row.text().to_string();
            let numbered = num_row.is_active();
            entries
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    let mut name = e.name.clone();
                    if !f.is_empty() {
                        name = name.replace(&f, &r);
                    }
                    if !pfx.is_empty() {
                        name = format!("{pfx}{name}");
                    }
                    if numbered {
                        name = format!("{:03}_{name}", i + 1);
                    }
                    (e.path.clone(), name)
                })
                .collect()
        }
    };

    let refresh_preview = {
        let compute_names = compute_names.clone();
        let preview_list = preview_list.clone();
        move || {
            while let Some(c) = preview_list.first_child() {
                preview_list.remove(&c);
            }
            for (old_p, new_n) in compute_names() {
                let old_n = old_p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let row = adw::ActionRow::builder()
                    .title(old_n)
                    .subtitle(&format!("→  {new_n}"))
                    .build();
                preview_list.append(&row);
            }
        }
    };

    refresh_preview();
    let rp = refresh_preview.clone();
    find_row.connect_changed(move |_| rp());
    let rp = refresh_preview.clone();
    repl_row.connect_changed(move |_| rp());
    let rp = refresh_preview.clone();
    prefix_row.connect_changed(move |_| rp());
    let rp = refresh_preview.clone();
    num_row.connect_active_notify(move |_| rp());

    let win_c = win.clone();
    apply_btn.connect_clicked(move |_| {
        for (old_p, new_n) in compute_names() {
            if let Some(parent) = old_p.parent() {
                let dst = parent.join(&new_n);
                if dst != old_p && !dst.exists() {
                    let _ = fs::rename(&old_p, &dst);
                }
            }
        }
        on_done();
        win_c.close();
    });

    win.present(Some(parent));
}

pub fn show_archive_dialog(
    parent: &adw::ApplicationWindow,
    archive_path: &Path,
    on_done: impl Fn() + 'static,
) {
    let win = adw::Dialog::builder()
                .title(&format!(
            "Archiwum — {}",
            archive_path.file_name().and_then(|n| n.to_str()).unwrap_or("")
        ))
        .content_width(600)
        .content_height(480)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    let hb = adw::HeaderBar::new();
    let extract_sel_btn = gtk4::Button::builder()
        .label("Wypakuj zaznaczone")
        .sensitive(false)
        .build();
    let extract_btn = gtk4::Button::builder()
        .label("Wypakuj wszystko")
        .css_classes(["suggested-action"])
        .build();
    hb.pack_end(&extract_btn);
    hb.pack_end(&extract_sel_btn);
    tv.add_top_bar(&hb);

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .margin_top(10)
        .margin_bottom(12)
        .margin_start(14)
        .margin_end(14)
        .build();

    let search = gtk4::SearchEntry::builder()
        .placeholder_text("Filtruj pliki w archiwum…")
        .build();
    let summary_lbl = gtk4::Label::builder()
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .label("Wczytywanie archiwum…")
        .build();
    vbox.append(&search);
    vbox.append(&summary_lbl);

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::Multiple)
        .build();
    let sw = gtk4::ScrolledWindow::builder().child(&list).vexpand(true).build();
    vbox.append(&sw);
    tv.set_content(Some(&vbox));
    win.set_child(Some(&tv));
    win.present(Some(parent));

    let all_items: Rc<std::cell::RefCell<Vec<tools::ArchiveEntry>>> =
        Rc::new(std::cell::RefCell::new(Vec::new()));

    let rebuild = {
        let list = list.clone();
        let all_items = all_items.clone();
        let es_btn = extract_sel_btn.clone();
        move |filter: &str| {
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            let f = filter.to_ascii_lowercase();
            for it in all_items
                .borrow()
                .iter()
                .filter(|x| f.is_empty() || x.path.to_ascii_lowercase().contains(&f))
                .take(600)
            {
                let row = adw::ActionRow::builder()
                    .title(&it.path)
                    .subtitle(if it.is_dir {
                        "Folder".to_string()
                    } else {
                        human_size(it.size)
                    })
                    .build();
                row.add_prefix(&gtk4::Image::from_icon_name(if it.is_dir {
                    "folder-symbolic"
                } else {
                    "text-x-generic-symbolic"
                }));
                unsafe { row.set_data("arc_path", it.path.clone()) };
                list.append(&row);
            }
            es_btn.set_sensitive(false);
        }
    };

    let es_c = extract_sel_btn.clone();
    list.connect_selected_rows_changed(move |lb| {
        es_c.set_sensitive(!lb.selected_rows().is_empty());
    });

    let rb_c = rebuild.clone();
    search.connect_search_changed(move |s| rb_c(&s.text()));

    let ap = archive_path.to_path_buf();
    let all_c = all_items.clone();
    let sum_c = summary_lbl.clone();
    let rb_c = rebuild.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok(res) = gio::spawn_blocking(move || tools::list_archive(&ap)).await else {
            return;
        };
        match res {
            Ok(items) => {
                let total_sz: u64 = items.iter().map(|i| i.size).sum();
                sum_c.set_text(&format!(
                    "{} elementów  ·  łącznie {}",
                    items.len(),
                    human_size(total_sz)
                ));
                *all_c.borrow_mut() = items;
                rb_c("");
            }
            Err(e) => {
                sum_c.set_text(&format!("Błąd odczytu: {e}"));
            }
        }
    });

    let on_done = Rc::new(on_done);

    let ap = archive_path.to_path_buf();
    let win_c = win.clone();
    let list_c = list.clone();
    let cb_sel = on_done.clone();
    extract_sel_btn.connect_clicked(move |_| {
        let chosen: Vec<String> = list_c
            .selected_rows()
            .into_iter()
            .filter_map(|r| unsafe { r.data::<String>("arc_path").map(|p| p.as_ref().clone()) })
            .collect();
        if chosen.is_empty() {
            return;
        }
        let stem = ap.file_stem().and_then(|s| s.to_str()).unwrap_or("extracted").to_string();
        let dest = ap.parent().unwrap_or(Path::new("/tmp")).join(&stem);
        let ap_c = ap.clone();
        let win_cc = win_c.clone();
        let cb = cb_sel.clone();
        let n = chosen.len();
        glib::MainContext::default().spawn_local(async move {
            let _ = gio::spawn_blocking(move || tools::extract_selected_from_archive(&ap_c, &dest, &chosen)).await;
            send_island_toast("Wypakowano wybrane", &format!("{n} elem."), "package-x-generic-symbolic");
            cb();
            win_cc.close();
        });
    });

    let ap = archive_path.to_path_buf();
    let win_c = win.clone();
    extract_btn.connect_clicked(move |_| {
        let stem = ap.file_stem().and_then(|s| s.to_str()).unwrap_or("extracted").to_string();
        let dest = ap.parent().unwrap_or(Path::new("/tmp")).join(&stem);
        let ap_c = ap.clone();
        let win_cc = win_c.clone();
        let cb = on_done.clone();
        glib::MainContext::default().spawn_local(async move {
            let _ = gio::spawn_blocking(move || tools::extract_archive(&ap_c, &dest)).await;
            send_island_toast("Archiwum wypakowane", &stem, "package-x-generic-symbolic");
            cb();
            win_cc.close();
        });
    });
}

pub fn show_compress_dialog(
    parent: &adw::ApplicationWindow,
    sources: Vec<PathBuf>,
    dest_dir: PathBuf,
    on_done: impl Fn() + 'static,
) {
    let default_name = sources
        .first()
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("archiwum");

    let dlg = adw::AlertDialog::builder()
        .heading("Utwórz archiwum")
        .build();
    let box_c = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .build();
    let name_entry = gtk4::Entry::builder()
        .text(&format!("{default_name}.7z"))
        .activates_default(true)
        .build();
    let fmt_lbl = gtk4::Label::builder()
        .label("Obsługiwane rozszerzenia: .7z, .zip, .tar.gz, .tar.zst")
        .css_classes(["dim-label", "caption"])
        .xalign(0.0)
        .build();
    box_c.append(&name_entry);
    box_c.append(&fmt_lbl);
    dlg.set_extra_child(Some(&box_c));
    dlg.add_response("cancel", "Anuluj");
    dlg.add_response("ok", "Kompresuj");
    dlg.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    dlg.set_default_response(Some("ok"));

    let on_done = Rc::new(on_done);
    dlg.connect_response(None, move |_, resp| {
        if resp != "ok" {
            return;
        }
        let fname = name_entry.text().trim().to_string();
        if fname.is_empty() {
            return;
        }
        let out = dest_dir.join(&fname);
        let srcs = sources.clone();
        let cb = on_done.clone();
        glib::MainContext::default().spawn_local(async move {
            let _ = gio::spawn_blocking(move || tools::create_archive(&srcs, &out)).await;
            send_island_toast("Utworzono archiwum", &fname, "package-x-generic-symbolic");
            cb();
        });
    });
    dlg.present(Some(parent));
}

pub fn show_audio_tags_dialog(parent: &adw::ApplicationWindow, path: &Path) {
    let win = adw::Dialog::builder()
                .title(&format!(
            "Tagi audio — {}",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("")
        ))
        .content_width(460)
        .content_height(320)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    let hb = adw::HeaderBar::new();
    let save_btn = gtk4::Button::builder()
        .label("Zapisz")
        .css_classes(["suggested-action"])
        .build();
    hb.pack_end(&save_btn);
    tv.add_top_bar(&hb);

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let cur = tools::read_audio_tags(path);
    let r_title = adw::EntryRow::builder().title("Tytuł").text(&cur.title).build();
    let r_artist = adw::EntryRow::builder().title("Wykonawca").text(&cur.artist).build();
    let r_album = adw::EntryRow::builder().title("Album").text(&cur.album).build();
    let r_date = adw::EntryRow::builder().title("Rok / Data").text(&cur.date).build();
    for r in [&r_title, &r_artist, &r_album, &r_date] {
        list.append(r);
    }
    tv.set_content(Some(&list));
    win.set_child(Some(&tv));

    let p = path.to_path_buf();
    let win_c = win.clone();
    save_btn.connect_clicked(move |_| {
        let tags = AudioTags {
            title: r_title.text().to_string(),
            artist: r_artist.text().to_string(),
            album: r_album.text().to_string(),
            date: r_date.text().to_string(),
        };
        let p_c = p.clone();
        let win_cc = win_c.clone();
        glib::MainContext::default().spawn_local(async move {
            let _ = gio::spawn_blocking(move || tools::write_audio_tags(&p_c, &tags)).await;
            win_cc.close();
        });
    });

    win.present(Some(parent));
}

pub fn show_properties_dialog(parent: &adw::ApplicationWindow, entry: &FileEntry) {
    let win = adw::Dialog::builder()
                .title(&format!("Właściwości — {}", entry.name))
        .content_width(480)
        .content_height(460)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());
    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let add_row = |k: &str, v: &str| -> adw::ActionRow {
        let r = adw::ActionRow::builder()
            .title(k)
            .subtitle(v)
            .subtitle_selectable(true)
            .build();
        list.append(&r);
        r
    };

    add_row("Nazwa", &entry.name);
    let parent_loc = entry
        .path
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "/".to_string());
    add_row("Lokalizacja", &parent_loc);
    add_row("Pełna ścieżka", &entry.path.to_string_lossy());
    add_row(
        "Typ",
        if entry.is_dir {
            "Folder (inode/directory)"
        } else {
            &entry.content_type
        },
    );

    if entry.is_dir {
        let contents_row = add_row("Zawartość", "Obliczanie…");
        if let Some(free) = crate::fileops::free_space(&entry.path) {
            add_row("Wolne miejsce", &human_size(free));
        }
        let dir_path = entry.path.clone();
        let row_c = contents_row.clone();
        glib::MainContext::default().spawn_local(async move {
            let Ok((count, bytes)) = gio::spawn_blocking(move || {
                let mut cnt = 0usize;
                let mut total = 0u64;
                let mut stack = vec![dir_path];
                while let Some(d) = stack.pop() {
                    if let Ok(rd) = fs::read_dir(&d) {
                        for item in rd.flatten() {
                            cnt += 1;
                            if let Ok(m) = fs::symlink_metadata(item.path()) {
                                if m.is_dir() {
                                    stack.push(item.path());
                                } else {
                                    total = total.saturating_add(m.len());
                                }
                            }
                        }
                    }
                }
                (cnt, total)
            })
            .await
            else {
                return;
            };
            row_c.set_subtitle(&format!("{count} elementów, łącznie {}", human_size(bytes)));
        });
    } else {
        add_row("Rozmiar", &format!("{} ({} B)", human_size(entry.size), entry.size));
    }

    if let Ok(meta) = fs::symlink_metadata(&entry.path) {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        add_row("Uprawnienia", &format!("{mode:04o}"));
        if !entry.is_dir {
            let exec_row = adw::SwitchRow::builder()
                .title("Zezwalaj na wykonywanie pliku jako programu")
                .active((mode & 0o100) != 0)
                .build();
            let p_exec = entry.path.clone();
            exec_row.connect_active_notify(move |r| {
                if let Ok(m) = fs::metadata(&p_exec) {
                    let mut perms = m.permissions();
                    let cur = perms.mode();
                    let next = if r.is_active() { cur | 0o111 } else { cur & !0o111 };
                    perms.set_mode(next);
                    let _ = fs::set_permissions(&p_exec, perms);
                }
            });
            list.append(&exec_row);
        }
    }
    add_row("Zmodyfikowano", &format_date(entry.mtime));

    if !entry.is_dir {
        let media_info = tools::read_media_info(&entry.path);
        if !media_info.is_empty() {
            add_row("Metadane (ffprobe)", &media_info);
        }
    }

    tv.set_content(Some(&gtk4::ScrolledWindow::builder().child(&list).vexpand(true).build()));
    win.set_child(Some(&tv));
    win.present(Some(parent));
}

pub fn show_multi_properties_dialog(parent: &adw::ApplicationWindow, entries: Vec<FileEntry>) {
    let win = adw::Dialog::builder()
                .title(&format!("Właściwości — {} elementów", entries.len()))
        .content_width(480)
        .content_height(360)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());
    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let add_row = |k: &str, v: &str| -> adw::ActionRow {
        let r = adw::ActionRow::builder()
            .title(k)
            .subtitle(v)
            .subtitle_selectable(true)
            .build();
        list.append(&r);
        r
    };

    let dirs = entries.iter().filter(|e| e.is_dir).count();
    let files = entries.len() - dirs;
    add_row(
        "Zaznaczono",
        &format!("{} elementów (pliki: {files}, foldery: {dirs})", entries.len()),
    );

    if let Some(parent_loc) = entries.first().and_then(|e| e.path.parent()) {
        add_row("Lokalizacja", &parent_loc.to_string_lossy());
    }

    let size_row = add_row("Łączny rozmiar", "Obliczanie…");
    let paths: Vec<PathBuf> = entries.iter().map(|e| e.path.clone()).collect();
    let sr = size_row.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok((total_items, total_bytes)) = gio::spawn_blocking(move || {
            let mut cnt = 0usize;
            let mut total = 0u64;
            let mut stack = paths;
            while let Some(p) = stack.pop() {
                if let Ok(m) = fs::symlink_metadata(&p) {
                    if m.is_dir() {
                        if let Ok(rd) = fs::read_dir(&p) {
                            for item in rd.flatten() {
                                stack.push(item.path());
                            }
                        }
                    } else {
                        cnt += 1;
                        total = total.saturating_add(m.len());
                    }
                }
            }
            (cnt, total)
        })
        .await
        else {
            return;
        };
        sr.set_subtitle(&format!(
            "{} ({total_bytes} B, {total_items} plików)",
            human_size(total_bytes)
        ));
    });

    tv.set_content(Some(&gtk4::ScrolledWindow::builder().child(&list).vexpand(true).build()));
    win.set_child(Some(&tv));
    win.present(Some(parent));
}

pub fn show_connect_dialog(
    parent: &adw::ApplicationWindow,
    on_connect: impl Fn(String) + 'static,
) {
    let dlg = adw::AlertDialog::builder()
        .heading("Połącz z serwerem")
        .body("Wpisz adres zasobu sieciowego (np. smb://serwer/udzial, sftp://user@host, ftp://host)")
        .build();
    let entry = gtk4::Entry::builder()
        .placeholder_text("smb://192.168.1.10/share")
        .activates_default(true)
        .build();
    dlg.set_extra_child(Some(&entry));
    dlg.add_response("cancel", "Anuluj");
    dlg.add_response("connect", "Połącz");
    dlg.set_response_appearance("connect", adw::ResponseAppearance::Suggested);
    dlg.set_default_response(Some("connect"));

    dlg.connect_response(None, move |_, resp| {
        if resp == "connect" {
            let uri = entry.text().trim().to_string();
            if !uri.is_empty() {
                on_connect(uri);
            }
        }
    });
    dlg.present(Some(parent));
}

pub fn show_pdf_dialog(
    parent: &adw::ApplicationWindow,
    pdfs: Vec<PathBuf>,
    on_done: impl Fn() + 'static,
) {
    let win = adw::Dialog::builder()
                .title("Narzędzia PDF")
        .content_width(440)
        .content_height(280)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());
    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let on_done = Rc::new(on_done);

    if let Some(first) = pdfs.first().cloned() {
        let r_comp = adw::ActionRow::builder()
            .title("Kompresuj PDF (ebook)")
            .subtitle("Zapisz lżejszą kopię przez Ghostscript")
            .activatable(true)
            .build();
        let f1 = first.clone();
        let win_c = win.clone();
        let cb1 = on_done.clone();
        r_comp.connect_activated(move |_| {
            let stem = f1.file_stem().and_then(|s| s.to_str()).unwrap_or("doc").to_string();
            let out = f1.parent().unwrap_or(Path::new("/tmp")).join(format!("{stem}_compressed.pdf"));
            let f_c = f1.clone();
            let win_cc = win_c.clone();
            let cb = cb1.clone();
            glib::MainContext::default().spawn_local(async move {
                let _ = gio::spawn_blocking(move || tools::compress_pdf(&f_c, &out, "ebook")).await;
                send_island_toast("PDF skompresowany", &stem, "application-pdf-symbolic");
                cb();
                win_cc.close();
            });
        });
        list.append(&r_comp);

        let r_img = adw::ActionRow::builder()
            .title("Eksportuj strony do PNG")
            .subtitle("Zapisz każdą stronę jako obraz PNG (pdftoppm)")
            .activatable(true)
            .build();
        let f2 = first.clone();
        let win_c = win.clone();
        let cb2 = on_done.clone();
        r_img.connect_activated(move |_| {
            let stem = f2.file_stem().and_then(|s| s.to_str()).unwrap_or("pages").to_string();
            let dest = f2.parent().unwrap_or(Path::new("/tmp")).join(format!("{stem}_pages"));
            let f_c = f2.clone();
            let win_cc = win_c.clone();
            let cb = cb2.clone();
            glib::MainContext::default().spawn_local(async move {
                let _ = gio::spawn_blocking(move || tools::pdf_to_images(&f_c, &dest)).await;
                send_island_toast("Strony PDF wyeksportowane", &stem, "image-x-generic-symbolic");
                cb();
                win_cc.close();
            });
        });
        list.append(&r_img);
    }

    if pdfs.len() >= 2 {
        let r_merge = adw::ActionRow::builder()
            .title(&format!("Scal {} plików PDF w jeden", pdfs.len()))
            .subtitle("Połącz zaznaczone PDF-y w jeden dokument")
            .activatable(true)
            .build();
        let pdfs_c = pdfs.clone();
        let win_c = win.clone();
        let cb3 = on_done.clone();
        r_merge.connect_activated(move |_| {
            let out = pdfs_c[0].parent().unwrap_or(Path::new("/tmp")).join("merged.pdf");
            let p_c = pdfs_c.clone();
            let win_cc = win_c.clone();
            let cb = cb3.clone();
            glib::MainContext::default().spawn_local(async move {
                let _ = gio::spawn_blocking(move || tools::merge_pdfs(&p_c, &out)).await;
                send_island_toast("Pliki PDF scalone", "merged.pdf", "application-pdf-symbolic");
                cb();
                win_cc.close();
            });
        });
        list.append(&r_merge);
    }

    tv.set_content(Some(&list));
    win.set_child(Some(&tv));
    win.present(Some(parent));
}

pub fn show_image_tools_dialog(
    parent: &adw::ApplicationWindow,
    image_path: &Path,
    on_done: impl Fn() + 'static,
) {
    let win = adw::Dialog::builder()
                .title(&format!(
            "Narzędzia obrazu — {}",
            image_path.file_name().and_then(|n| n.to_str()).unwrap_or("")
        ))
        .content_width(440)
        .content_height(340)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    let hb = adw::HeaderBar::new();
    let apply_btn = gtk4::Button::builder()
        .label("Zastosuj")
        .css_classes(["suggested-action"])
        .build();
    hb.pack_end(&apply_btn);
    tv.add_top_bar(&hb);

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let fmts = gtk4::StringList::new(&["png", "jpg", "webp"]);
    let fmt_row = adw::ComboRow::builder()
        .title("Format docelowy")
        .model(&fmts)
        .build();

    let rots = gtk4::StringList::new(&["Bez obrotu (0°)", "90° w prawo", "180°", "90° w lewo (270°)"]);
    let rot_row = adw::ComboRow::builder().title("Obrót").model(&rots).build();

    let width_row = adw::EntryRow::builder()
        .title("Maks. szerokość px (opcjonalnie)")
        .build();

    list.append(&fmt_row);
    list.append(&rot_row);
    list.append(&width_row);
    tv.set_content(Some(&list));
    win.set_child(Some(&tv));

    let p = image_path.to_path_buf();
    let win_c = win.clone();
    let on_done = Rc::new(on_done);
    apply_btn.connect_clicked(move |_| {
        let fmt = match fmt_row.selected() {
            1 => "jpg",
            2 => "webp",
            _ => "png",
        };
        let rot = match rot_row.selected() {
            1 => 90,
            2 => 180,
            3 => 270,
            _ => 0,
        };
        let max_w: Option<u32> = width_row.text().trim().parse().ok();
        let p_c = p.clone();
        let win_cc = win_c.clone();
        let cb = on_done.clone();
        glib::MainContext::default().spawn_local(async move {
            let res = gio::spawn_blocking(move || tools::convert_image(&p_c, fmt, max_w, rot)).await;
            if let Ok(Ok(out)) = res {
                let name = out.file_name().and_then(|n| n.to_str()).unwrap_or("obraz");
                send_island_toast("Przetworzono obraz", name, "image-x-generic-symbolic");
            }
            cb();
            win_cc.close();
        });
    });

    win.present(Some(parent));
}

pub fn show_deep_search_dialog(
    parent: &adw::ApplicationWindow,
    root_dir: PathBuf,
    on_select: impl Fn(PathBuf) + 'static,
) {
    let win = adw::Dialog::builder()
                .title(&format!("Szukaj głęboko — {}", root_dir.display()))
        .content_width(640)
        .content_height(480)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(16)
        .margin_end(16)
        .build();

    let hbox = gtk4::Box::builder().spacing(8).build();
    let entry = gtk4::SearchEntry::builder()
        .placeholder_text("Szukaj w nazwach lub treści (ripgrep)…")
        .hexpand(true)
        .build();
    let content_chk = gtk4::CheckButton::builder()
        .label("W treści plików")
        .active(false)
        .build();
    hbox.append(&entry);
    hbox.append(&content_chk);
    vbox.append(&hbox);

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::Single)
        .build();
    let sw = gtk4::ScrolledWindow::builder().child(&list).vexpand(true).build();
    vbox.append(&sw);
    tv.set_content(Some(&vbox));
    win.set_child(Some(&tv));

    let run_search = {
        let root_dir = root_dir.clone();
        let entry = entry.clone();
        let content_chk = content_chk.clone();
        let list = list.clone();
        move || {
            let q = entry.text().to_string();
            let in_c = content_chk.is_active();
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            if q.trim().is_empty() {
                return;
            }
            let r_c = root_dir.clone();
            let list_c = list.clone();
            glib::MainContext::default().spawn_local(async move {
                let Ok(paths) = gio::spawn_blocking(move || tools::deep_search(&r_c, &q, in_c)).await else {
                    return;
                };
                for p in paths {
                    let title = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    let sub = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
                    let row = adw::ActionRow::builder()
                        .title(title)
                        .subtitle(&sub)
                        .activatable(true)
                        .build();
                    unsafe { row.set_data("path", p) };
                    list_c.append(&row);
                }
            });
        }
    };

    let rs = run_search.clone();
    entry.connect_activate(move |_| rs());
    let rs = run_search.clone();
    content_chk.connect_toggled(move |_| rs());

    let win_c = win.clone();
    list.connect_row_activated(move |_, row| {
        let p = unsafe { row.data::<PathBuf>("path").map(|x| x.as_ref().clone()) };
        if let Some(path) = p {
            on_select(path);
            win_c.close();
        }
    });

    win.present(Some(parent));
    entry.grab_focus();
}

pub fn show_open_with_dialog(parent: &adw::ApplicationWindow, entry: &FileEntry) {
    let win = adw::Dialog::builder()
                .title(&format!("Otwórz za pomocą — {}", entry.name))
        .content_width(440)
        .content_height(460)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(16)
        .margin_end(16)
        .build();

    let def_chk = gtk4::CheckButton::builder()
        .label("Ustaw wybraną aplikację jako domyślną dla tego typu")
        .active(false)
        .build();
    vbox.append(&def_chk);

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::Single)
        .build();

    let apps = gio::AppInfo::all_for_type(&entry.content_type);
    for app in &apps {
        let row = adw::ActionRow::builder()
            .title(app.display_name())
            .subtitle(app.description().as_deref().unwrap_or(""))
            .activatable(true)
            .build();
        if let Some(icon) = app.icon() {
            row.add_prefix(&gtk4::Image::from_gicon(&icon));
        }
        unsafe { row.set_data("app_info", app.clone()) };
        list.append(&row);
    }
    if apps.is_empty() {
        list.append(&adw::ActionRow::builder().title("Brak zarejestrowanych aplikacji").build());
    }

    let sw = gtk4::ScrolledWindow::builder().child(&list).vexpand(true).build();
    vbox.append(&sw);
    tv.set_content(Some(&vbox));
    win.set_child(Some(&tv));

    let gfile = gio::File::for_path(&entry.path);
    let ctype = entry.content_type.clone();
    let win_c = win.clone();
    list.connect_row_activated(move |_, row| {
        let opt_app = unsafe { row.data::<gio::AppInfo>("app_info").map(|a| a.as_ref().clone()) };
        if let Some(app) = opt_app {
            if def_chk.is_active() {
                let _ = app.set_as_default_for_type(&ctype);
            }
            let _ = app.launch(&[gfile.clone()], gio::AppLaunchContext::NONE);
            win_c.close();
        }
    });

    win.present(Some(parent));
}

pub fn show_shortcuts_dialog(parent: &adw::ApplicationWindow) {
    let win = adw::Dialog::builder()
                .title("Skróty klawiszowe — LFiles")
        .content_width(520)
        .content_height(520)
                .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let shortcuts = [
        ("Spacja", "Quick Look — szybki podgląd pliku / PDF"),
        ("Ctrl+1 / 2 / 3 / 4", "Widok: Lista / Siatka / Kolumny / Galeria"),
        ("Ctrl+T / Ctrl+W", "Nowa karta / Zamknij kartę"),
        ("Środkowy klik", "Otwórz folder w nowej karcie"),
        ("F3", "Podwójny panel"),
        ("Ctrl+Tab", "Przełącz aktywny panel"),
        ("F6 / Shift+F6", "Kopiuj / Przenieś do drugiego panelu"),
        ("Ctrl+F / Ctrl+Shift+F", "Filtruj folder / Szukaj głęboko (ripgrep)"),
        ("Ctrl+C / Ctrl+X / Ctrl+V", "Kopiuj / Wytnij / Wklej (także między oknami)"),
        ("Ctrl+Z / Ctrl+Shift+Z", "Cofnij / Ponów operację"),
        ("Ctrl+D", "Dodaj lub usuń zakładkę bieżącego folderu"),
        ("Ctrl+H", "Pokaż / ukryj pliki ukryte"),
        ("Ctrl+Shift+N", "Nowy folder"),
        ("F2", "Zmień nazwę (lub Masowa zmiana nazw dla wielu plików)"),
        ("Delete / Shift+Delete", "Przenieś do kosza / Usuń trwale"),
        ("Alt+← / Alt+→", "Wstecz / Dalej"),
        ("F1 / Ctrl+?", "Okno skrótów klawiszowych"),
    ];

    for (key, desc) in shortcuts {
        let row = adw::ActionRow::builder().title(desc).build();
        let lbl = gtk4::Label::builder()
            .label(key)
            .css_classes(["keycap"])
            .valign(gtk4::Align::Center)
            .build();
        row.add_suffix(&lbl);
        list.append(&row);
    }

    tv.set_content(Some(&gtk4::ScrolledWindow::builder().child(&list).vexpand(true).build()));
    win.set_child(Some(&tv));
    win.present(Some(parent));
}

pub fn show_drive_properties_dialog(
    parent: &adw::ApplicationWindow,
    name: &str,
    mount_path: &Path,
) {
    let f = gio::File::for_path(mount_path);
    let info = f
        .query_filesystem_info("filesystem::size,filesystem::free", gio::Cancellable::NONE)
        .ok();
    let total = info
        .as_ref()
        .map(|i| i.attribute_uint64("filesystem::size"))
        .unwrap_or(0);
    let free = info
        .as_ref()
        .map(|i| i.attribute_uint64("filesystem::free"))
        .unwrap_or(0);
    let used = total.saturating_sub(free);
    let frac = if total > 0 {
        (used as f64 / total as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let win = adw::Dialog::builder()
        .title(&format!("Dysk — {name}"))
        .content_width(440)
        .content_height(460)
        .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(14)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .build();

    // Animated Cairo Donut/Pie Chart
    let progress = Rc::new(std::cell::Cell::new(0.0_f64));
    let chart = gtk4::DrawingArea::builder()
        .width_request(180)
        .height_request(180)
        .halign(gtk4::Align::Center)
        .build();

    let prog_draw = progress.clone();
    chart.set_draw_func(move |_, cr, w, h| {
        let cx = w as f64 / 2.0;
        let cy = h as f64 / 2.0;
        let r = (w.min(h) as f64 / 2.0) - 14.0;
        let p = prog_draw.get();
        let start = -std::f64::consts::FRAC_PI_2;
        let used_angle = start + std::f64::consts::TAU * frac * p;

        // Free space ring (background)
        cr.set_line_width(22.0);
        cr.set_source_rgba(0.55, 0.58, 0.65, 0.25);
        cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();

        // Used space arc (accent indigo/orange if >85%)
        if frac * p > 0.001 {
            if frac > 0.85 {
                cr.set_source_rgba(0.95, 0.35, 0.25, 0.95);
            } else {
                cr.set_source_rgba(0.39, 0.40, 0.95, 0.95);
            }
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.arc(cx, cy, r, start, used_angle);
            let _ = cr.stroke();
        }

        // Center percentage text
        let pct_txt = format!("{:.0}%", frac * p * 100.0);
        cr.set_source_rgba(0.9, 0.9, 0.95, 0.95);
        cr.select_font_face(
            "Sans",
            gtk4::cairo::FontSlant::Normal,
            gtk4::cairo::FontWeight::Bold,
        );
        cr.set_font_size(24.0);
        if let Ok(ext) = cr.text_extents(&pct_txt) {
            cr.move_to(cx - ext.width() / 2.0, cy + ext.height() / 2.0);
            let _ = cr.show_text(&pct_txt);
        }
    });
    vbox.append(&chart);

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .build();
    let add_row = |k: &str, v: &str| {
        list.append(&adw::ActionRow::builder().title(k).subtitle(v).build());
    };
    add_row("Punkt montowania", &mount_path.to_string_lossy());
    add_row("Pojemność całkowita", &human_size(total));
    add_row("Zajęte miejsce", &format!("{} ({:.1}%)", human_size(used), frac * 100.0));
    add_row("Wolne miejsce", &human_size(free));
    vbox.append(&list);

    tv.set_content(Some(&vbox));
    win.set_child(Some(&tv));
    win.present(Some(parent));

    // Smooth spring-like sweep animation 0.0 -> 1.0 over 650ms
    let prog_c = progress.clone();
    let chart_c = chart.clone();
    let target = adw::CallbackAnimationTarget::new(move |val| {
        prog_c.set(val);
        chart_c.queue_draw();
    });
    let anim = adw::TimedAnimation::new(&chart, 0.0, 1.0, 650, target);
    anim.set_easing(adw::Easing::EaseOutCubic);
    anim.play();
}
