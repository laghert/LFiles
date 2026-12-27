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

/// Rozpakowuje w tle; pyta o hasło, gdy archiwum go wymaga, i pokazuje błąd.
pub fn extract_with_prompt(
    parent: &gtk4::Widget,
    archive: PathBuf,
    dest: PathBuf,
    items: Vec<String>,
    password: Option<String>,
    // Obiekt cechy, bo funkcja woła samą siebie przy ponownym pytaniu o hasło.
    on_done: Rc<dyn Fn()>,
) {
    let parent = parent.clone();
    glib::MainContext::default().spawn_local(async move {
        let job = (archive.clone(), dest.clone(), items.clone(), password.clone());
        let result = gio::spawn_blocking(move || {
            tools::extract_items(&job.0, &job.1, &job.2, job.3.as_deref())
        })
        .await
        .unwrap_or_else(|_| Err("Rozpakowywanie przerwane".to_string()));
        match result {
            Ok(()) => on_done(),
            Err(e) if e == tools::NEEDS_PASSWORD => {
                let dialog = adw::AlertDialog::builder()
                    .heading(if password.is_some() { "Złe hasło" } else { "Archiwum jest zaszyfrowane" })
                    .body("Podaj hasło do archiwum.")
                    .build();
                let entry = gtk4::PasswordEntry::builder()
                    .show_peek_icon(true)
                    .activates_default(true)
                    .build();
                dialog.set_extra_child(Some(&entry));
                dialog.add_response("cancel", "Anuluj");
                dialog.add_response("ok", "Rozpakuj");
                dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
                dialog.set_default_response(Some("ok"));
                let target = parent.clone();
                dialog.connect_response(None, move |_, response| {
                    if response != "ok" {
                        return;
                    }
                    let on_done = on_done.clone();
                    extract_with_prompt(
                        &target,
                        archive.clone(),
                        dest.clone(),
                        items.clone(),
                        Some(entry.text().to_string()),
                        on_done.clone(),
                    );
                });
                dialog.present(Some(&parent));
            }
            Err(e) => {
                let dialog = adw::AlertDialog::builder()
                    .heading("Nie udało się rozpakować")
                    .body(e)
                    .build();
                dialog.add_response("ok", "Zamknij");
                dialog.present(Some(&parent));
            }
        }
    });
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
            let parent = win_cc.parent().unwrap_or_else(|| win_cc.clone().upcast());
            win_cc.close();
            extract_with_prompt(&parent, ap_c, dest, chosen, None, Rc::new(move || {
                send_island_toast("Wypakowano wybrane", &format!("{n} elem."), "package-x-generic-symbolic");
                cb();
            }));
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
            let parent = win_cc.parent().unwrap_or_else(|| win_cc.clone().upcast());
            win_cc.close();
            let (stem, cb) = (stem.clone(), cb.clone());
            extract_with_prompt(&parent, ap_c, dest, Vec::new(), None, Rc::new(move || {
                send_island_toast("Archiwum wypakowane", &stem, "package-x-generic-symbolic");
                cb();
            }));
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
            match gio::spawn_blocking(move || tools::create_archive(&srcs, &out)).await {
                Ok(Ok(())) => send_island_toast("Utworzono archiwum", &fname, "package-x-generic-symbolic"),
                Ok(Err(e)) => send_island_toast("Nie utworzono archiwum", &e, "dialog-error-symbolic"),
                Err(_) => {}
            }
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
        .content_width(540)
        .content_height(620)
        .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());

    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let ext = entry
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_video = !entry.is_dir
        && (entry.content_type.starts_with("video/")
            || matches!(ext.as_str(), "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "flv" | "wmv" | "ts"));
    let is_image = !entry.is_dir
        && (entry.content_type.starts_with("image/")
            || matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tiff" | "tif" | "svg" | "heic" | "avif"));
    let is_audio = !entry.is_dir
        && (entry.content_type.starts_with("audio/")
            || matches!(ext.as_str(), "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" | "aiff"));
    let is_pdf = !entry.is_dir && (ext == "pdf" || entry.content_type == "application/pdf");
    let is_archive = !entry.is_dir && tools::is_archive(&entry.path);

    // 1. Visual hero card (thumbnail / video frame / PDF page / cover / icon)
    let hero = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .css_classes(["prop-hero"])
        .build();

    let preview_wrap = gtk4::Box::builder()
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .build();
    let pic = gtk4::Picture::builder()
        .can_shrink(true)
        .content_fit(gtk4::ContentFit::Contain)
        .height_request(180)
        .css_classes(["prop-thumb"])
        .visible(false)
        .build();
    let hero_icon = gtk4::Image::from_gicon(&crate::ui::quicklook::icon_for_entry(entry));
    hero_icon.set_pixel_size(72);
    preview_wrap.append(&pic);
    preview_wrap.append(&hero_icon);

    let title_lbl = gtk4::Label::builder()
        .label(&entry.name)
        .halign(gtk4::Align::Center)
        .wrap(true)
        .css_classes(["title-3"])
        .build();
    let sub_lbl = gtk4::Label::builder()
        .label(if entry.is_dir { "Folder" } else { &entry.content_type })
        .halign(gtk4::Align::Center)
        .css_classes(["dim-label", "caption"])
        .build();
    hero.append(&preview_wrap);
    hero.append(&title_lbl);
    hero.append(&sub_lbl);

    // Highlighted stat cards row
    let stats_flow = gtk4::FlowBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .homogeneous(false)
        .column_spacing(8)
        .row_spacing(8)
        .max_children_per_line(4)
        .halign(gtk4::Align::Center)
        .build();
    let add_stat = |flow: &gtk4::FlowBox, label: &str, val: &str| -> gtk4::Label {
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .css_classes(["prop-stat-card"])
            .build();
        let v_lbl = gtk4::Label::builder()
            .label(val)
            .halign(gtk4::Align::Start)
            .css_classes(["prop-stat-value"])
            .build();
        let k_lbl = gtk4::Label::builder()
            .label(label)
            .halign(gtk4::Align::Start)
            .css_classes(["prop-stat-label"])
            .build();
        card.append(&v_lbl);
        card.append(&k_lbl);
        flow.insert(&card, -1);
        v_lbl
    };
    hero.append(&stats_flow);
    outer.append(&hero);

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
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

    if entry.is_dir {
        let stat_cnt = add_stat(&stats_flow, "Elementy", "…");
        let stat_size = add_stat(&stats_flow, "Rozmiar", "…");
        if let Some(free) = crate::fileops::free_space(&entry.path) {
            add_stat(&stats_flow, "Wolne miejsce", &human_size(free));
            add_row("Wolne miejsce", &human_size(free));
        }
        let contents_row = add_row("Zawartość", "Obliczanie…");
        let dir_path = entry.path.clone();
        let row_c = contents_row.clone();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_close = cancel.clone();
        win.connect_closed(move |_| {
            cancel_close.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let (tx, rx) = std::sync::mpsc::channel::<(usize, u64, bool)>();
        let c_bg = cancel.clone();
        std::thread::spawn(move || {
            let tx_p = tx.clone();
            let res = crate::scanner::dir_size_progress(&dir_path, &c_bg, |cnt, bytes| {
                let _ = tx_p.send((cnt, bytes, false));
            });
            if let Some((cnt, bytes)) = res {
                let _ = tx.send((cnt, bytes, true));
            }
        });
        glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return glib::ControlFlow::Break;
            }
            let mut latest = None;
            let mut disconnected = false;
            loop {
                match rx.try_recv() {
                    Ok(msg) => latest = Some(msg),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if let Some((count, bytes, done)) = latest {
                let items = crate::scanner::format_items_pl(count);
                let sz = human_size(bytes);
                if done {
                    row_c.set_subtitle(&format!("{items}, łącznie {sz}"));
                    stat_cnt.set_text(&count.to_string());
                    stat_size.set_text(&sz);
                } else {
                    row_c.set_subtitle(&format!("Obliczanie: {items}, {sz}…"));
                    stat_cnt.set_text(&format!("{count}…"));
                    stat_size.set_text(&format!("{sz}…"));
                }
            }
            if disconnected {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    } else {
        add_stat(&stats_flow, "Rozmiar", &human_size(entry.size));
        add_row("Rozmiar", &format!("{} ({} B)", human_size(entry.size), entry.size));
    }

    // Type-specific rich inspection
    if is_image {
        pic.set_filename(Some(&entry.path));
        pic.set_visible(true);
        hero_icon.set_visible(false);
        let fmt_name = ext.to_ascii_uppercase();
        add_stat(&stats_flow, "Format", if fmt_name.is_empty() { "IMG" } else { &fmt_name });
        if let Some((fmt, w, h)) = gtk4::gdk_pixbuf::Pixbuf::file_info(&entry.path) {
            let dim = format!("{w} × {h} px");
            add_stat(&stats_flow, "Rozdzielczość", &dim);
            add_row("Wymiary obrazu", &dim);
            if let Some(fname) = fmt.name() {
                add_row("Format obrazu", &fname);
            }
        }
    } else if is_video {
        let stat_res = add_stat(&stats_flow, "Rozdzielczość", "…");
        let stat_codec = add_stat(&stats_flow, "Kodek", "…");
        let stat_fps = add_stat(&stats_flow, "Klatkaż", "…");
        let stat_dur = add_stat(&stats_flow, "Czas", "…");

        let vp = entry.path.clone();
        let pic_c = pic.clone();
        let icon_c = hero_icon.clone();
        let list_c = list.clone();
        glib::MainContext::default().spawn_local(async move {
            let vp2 = vp.clone();
            let Ok((frame, info_opt)) = gio::spawn_blocking(move || {
                (tools::extract_video_frame(&vp2), tools::probe_video_info(&vp2))
            })
            .await
            else {
                return;
            };
            if let Some(frame_path) = frame {
                pic_c.set_filename(Some(&frame_path));
                pic_c.set_visible(true);
                icon_c.set_visible(false);
            }
            if let Some(info) = info_opt {
                if info.width > 0 && info.height > 0 {
                    stat_res.set_text(&format!("{}×{}", info.width, info.height));
                }
                if !info.v_codec.is_empty() {
                    stat_codec.set_text(&info.v_codec.to_ascii_uppercase());
                }
                if !info.fps_str.is_empty() {
                    stat_fps.set_text(&info.fps_str);
                }
                if !info.duration_str.is_empty() {
                    stat_dur.set_text(&info.duration_str);
                }
                if !info.format_name.is_empty() {
                    list_c.append(&adw::ActionRow::builder().title("Kontener").subtitle(&info.format_name).subtitle_selectable(true).build());
                }
                if info.bitrate_kbps > 0 {
                    list_c.append(&adw::ActionRow::builder().title("Bitrate całkowity").subtitle(&format!("{} kbps", info.bitrate_kbps)).build());
                }
                if !info.v_profile.is_empty() || !info.pix_fmt.is_empty() {
                    list_c.append(&adw::ActionRow::builder().title("Profil / Przestrzeń barw").subtitle(&format!("{} · {}", info.v_profile, info.pix_fmt)).build());
                }
                if !info.a_codec.is_empty() {
                    list_c.append(&adw::ActionRow::builder().title("Strumień audio").subtitle(&format!("{} · {} ch · {}", info.a_codec.to_ascii_uppercase(), info.a_channels, info.a_sample_rate)).build());
                }
            }
        });
    } else if is_audio {
        let stat_dur = add_stat(&stats_flow, "Czas", "…");
        let stat_codec = add_stat(&stats_flow, "Kodek", "…");
        let stat_sr = add_stat(&stats_flow, "Próbkowanie", "…");

        let ap = entry.path.clone();
        let pic_c = pic.clone();
        let icon_c = hero_icon.clone();
        let list_c = list.clone();
        glib::MainContext::default().spawn_local(async move {
            let ap2 = ap.clone();
            let Ok((cover, info_opt, tags)) = gio::spawn_blocking(move || {
                (tools::extract_audio_cover(&ap2), tools::probe_video_info(&ap2), tools::read_audio_tags(&ap2))
            })
            .await
            else {
                return;
            };
            if let Some(cp) = cover {
                pic_c.set_filename(Some(&cp));
                pic_c.set_visible(true);
                icon_c.set_visible(false);
            }
            if let Some(info) = info_opt {
                if !info.duration_str.is_empty() {
                    stat_dur.set_text(&info.duration_str);
                }
                if !info.a_codec.is_empty() {
                    stat_codec.set_text(&info.a_codec.to_ascii_uppercase());
                }
                if !info.a_sample_rate.is_empty() {
                    stat_sr.set_text(&info.a_sample_rate);
                }
                if info.bitrate_kbps > 0 {
                    list_c.append(&adw::ActionRow::builder().title("Bitrate").subtitle(&format!("{} kbps", info.bitrate_kbps)).build());
                }
            }
            if !tags.title.is_empty() {
                list_c.append(&adw::ActionRow::builder().title("Tytuł utworu").subtitle(&tags.title).subtitle_selectable(true).build());
            }
            if !tags.artist.is_empty() {
                list_c.append(&adw::ActionRow::builder().title("Artysta").subtitle(&tags.artist).subtitle_selectable(true).build());
            }
            if !tags.album.is_empty() {
                list_c.append(&adw::ActionRow::builder().title("Album").subtitle(&tags.album).subtitle_selectable(true).build());
            }
        });
    } else if is_pdf {
        let stat_pages = add_stat(&stats_flow, "Strony", "…");
        let stat_ver = add_stat(&stats_flow, "PDF", "…");
        let pp = entry.path.clone();
        let pic_c = pic.clone();
        let icon_c = hero_icon.clone();
        let list_c = list.clone();
        glib::MainContext::default().spawn_local(async move {
            let pp2 = pp.clone();
            let Ok((img_res, details)) = gio::spawn_blocking(move || {
                (tools::render_pdf_preview(&pp2), tools::probe_pdf_details(&pp2))
            })
            .await
            else {
                return;
            };
            if let Ok(p) = img_res {
                pic_c.set_filename(Some(&p));
                pic_c.set_visible(true);
                icon_c.set_visible(false);
            }
            for (k, v) in details {
                if k == "Liczba stron" {
                    stat_pages.set_text(&v);
                } else if k == "Wersja PDF" {
                    stat_ver.set_text(&v);
                }
                list_c.append(&adw::ActionRow::builder().title(&k).subtitle(&v).subtitle_selectable(true).build());
            }
        });
    } else if is_archive {
        let stat_cnt = add_stat(&stats_flow, "Pliki", "…");
        let stat_unpacked = add_stat(&stats_flow, "Po wypakowaniu", "…");
        let ap = entry.path.clone();
        let raw_size = entry.size;
        let list_c = list.clone();
        glib::MainContext::default().spawn_local(async move {
            let Ok(Ok(items)) = gio::spawn_blocking(move || tools::list_archive(&ap)).await else {
                return;
            };
            let files_only: Vec<_> = items.iter().filter(|i| !i.is_dir).collect();
            let unpacked: u64 = files_only.iter().map(|i| i.size).sum();
            stat_cnt.set_text(&files_only.len().to_string());
            stat_unpacked.set_text(&human_size(unpacked));
            if unpacked > 0 && raw_size > 0 {
                let ratio = (raw_size as f64 / unpacked as f64) * 100.0;
                list_c.append(&adw::ActionRow::builder().title("Stopień kompresji").subtitle(&format!("{ratio:.1}% oryginalnego rozmiaru")).build());
            }
        });
    } else if !entry.is_dir && entry.size <= 2 * 1024 * 1024 && (entry.content_type.starts_with("text/") || matches!(ext.as_str(), "rs" | "py" | "js" | "ts" | "toml" | "json" | "md" | "sh" | "css" | "html" | "txt" | "yml" | "yaml")) {
        if let Ok(txt) = fs::read_to_string(&entry.path) {
            let lines = txt.lines().count();
            add_stat(&stats_flow, "Linie kodu", &lines.to_string());
            add_stat(&stats_flow, "Znaki", &txt.chars().count().to_string());
        }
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

    outer.append(&list);
    tv.set_content(Some(&gtk4::ScrolledWindow::builder().child(&outer).vexpand(true).build()));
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
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel_close = cancel.clone();
    win.connect_closed(move |_| {
        cancel_close.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let (tx, rx) = std::sync::mpsc::channel::<(usize, u64, bool)>();
    let c_bg = cancel.clone();
    std::thread::spawn(move || {
        let mut cnt = 0usize;
        let mut total = 0u64;
        let mut seen = 0usize;
        let mut last_report = std::time::Instant::now();
        let mut stack = paths;
        while let Some(p) = stack.pop() {
            if c_bg.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            if let Ok(m) = fs::symlink_metadata(&p) {
                if m.is_dir() {
                    if let Ok(rd) = fs::read_dir(&p) {
                        for item in rd.flatten() {
                            seen += 1;
                            if seen & 255 == 0 {
                                if c_bg.load(std::sync::atomic::Ordering::Relaxed) {
                                    return;
                                }
                                if last_report.elapsed() >= std::time::Duration::from_millis(120) {
                                    let _ = tx.send((cnt, total, false));
                                    last_report = std::time::Instant::now();
                                }
                            }
                            stack.push(item.path());
                        }
                    }
                } else {
                    cnt += 1;
                    total = total.saturating_add(m.len());
                }
            }
        }
        let _ = tx.send((cnt, total, true));
    });
    glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return glib::ControlFlow::Break;
        }
        let mut latest = None;
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(msg) => latest = Some(msg),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if let Some((total_items, total_bytes, done)) = latest {
            let sz = human_size(total_bytes);
            if done {
                sr.set_subtitle(&format!("{sz} ({total_bytes} B, {total_items} plików)"));
            } else {
                sr.set_subtitle(&format!("Obliczanie: {sz} ({total_items} plików)…"));
            }
        }
        if disconnected {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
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
                let (tx, rx) = std::sync::mpsc::channel::<Vec<PathBuf>>();
                let list_poll = list_c.clone();
                let tid = glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
                    while let Ok(batch) = rx.try_recv() {
                        for p in batch {
                            let title = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                            let sub = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
                            let row = adw::ActionRow::builder()
                                .title(title)
                                .subtitle(&sub)
                                .activatable(true)
                                .build();
                            unsafe { row.set_data("path", p) };
                            list_poll.append(&row);
                        }
                    }
                    glib::ControlFlow::Continue
                });
                let _ = gio::spawn_blocking(move || {
                    tools::deep_search_streaming(&r_c, &q, in_c, |batch| {
                        let _ = tx.send(batch);
                    });
                })
                .await;
                tid.remove();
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
        .content_width(480)
        .content_height(560)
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

    let search = gtk4::SearchEntry::builder()
        .placeholder_text("Szukaj aplikacji (np. LVideos, LMusic, edytor…)")
        .build();
    vbox.append(&search);

    let def_chk = gtk4::CheckButton::builder()
        .label("Ustaw wybraną aplikację jako domyślną dla tego typu")
        .active(false)
        .build();
    vbox.append(&def_chk);

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::Single)
        .build();

    let all_installed = gio::AppInfo::all();
    let rec_apps = gio::AppInfo::all_for_type(&entry.content_type);

    let mut seen = std::collections::HashSet::<String>::new();
    let app_key = |a: &gio::AppInfo| -> String {
        a.id()
            .map(|s| s.to_string())
            .unwrap_or_else(|| a.display_name().to_string())
    };
    let is_priority_crystal = |a: &gio::AppInfo| -> bool {
        let id = a.id().map(|s| s.to_ascii_lowercase()).unwrap_or_default();
        let dn = a.display_name().to_ascii_lowercase();
        id.contains("lvideos")
            || id.contains("lmusic")
            || dn == "lvideos"
            || dn == "lmusic"
    };

    let mut ordered: Vec<(gio::AppInfo, &'static str)> = Vec::new();
    // 1. CrystalDE priority media apps (LVideos, LMusic)
    for app in &all_installed {
        if is_priority_crystal(app) {
            let k = app_key(app);
            if seen.insert(k) {
                ordered.push((app.clone(), "CrystalDE"));
            }
        }
    }
    // 2. Recommended apps for this MIME type
    for app in &rec_apps {
        let k = app_key(app);
        if seen.insert(k) {
            ordered.push((app.clone(), "Zalecana"));
        }
    }
    // 3. Every other installed GUI application
    let mut others: Vec<gio::AppInfo> = all_installed
        .into_iter()
        .filter(|a| a.should_show() && !seen.contains(&app_key(a)))
        .collect();
    others.sort_by_key(|a| a.display_name().to_ascii_lowercase());
    for app in others {
        let k = app_key(&app);
        if seen.insert(k) {
            ordered.push((app, ""));
        }
    }

    let mut row_entries: Vec<(adw::ActionRow, String)> = Vec::with_capacity(ordered.len());
    for (app, badge) in ordered {
        let name = app.display_name().to_string();
        let desc = app.description().map(|s| s.to_string()).unwrap_or_default();
        let row = adw::ActionRow::builder()
            .title(&name)
            .subtitle(&desc)
            .activatable(true)
            .build();
        if let Some(icon) = app.icon() {
            row.add_prefix(&gtk4::Image::from_gicon(&icon));
        }
        if !badge.is_empty() {
            let pill = gtk4::Label::builder()
                .label(badge)
                .valign(gtk4::Align::Center)
                .css_classes([if badge == "CrystalDE" { "gpu-badge-ok" } else { "gpu-badge-cpu" }])
                .build();
            row.add_suffix(&pill);
        }
        unsafe { row.set_data("app_info", app) };
        list.append(&row);
        let search_blob = format!("{} {}", name.to_ascii_lowercase(), desc.to_ascii_lowercase());
        row_entries.push((row, search_blob));
    }

    search.connect_search_changed(move |s| {
        let q = s.text().trim().to_ascii_lowercase();
        for (row, blob) in &row_entries {
            row.set_visible(q.is_empty() || blob.contains(&q));
        }
    });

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
    search.grab_focus();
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
        ("Ctrl+L", "Edytuj / kopiuj ścieżkę w pasku lokalizacji"),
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
    let f = gio::File::for_path(crate::fileops::data_mount(mount_path));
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

pub fn show_video_convert_dialog(
    parent: &adw::ApplicationWindow,
    path: &Path,
    on_done: impl Fn(PathBuf) + 'static,
) {
    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("wideo");
    let win = adw::Dialog::builder()
        .title(&format!("Konwerter i kompresja wideo — {fname}"))
        .content_width(580)
        .content_height(640)
        .build();

    let tv = adw::ToolbarView::new();
    tv.add_css_class("lfiles-popup-body");
    tv.add_top_bar(&adw::HeaderBar::new());

    let gpu = Rc::new(tools::detect_gpu_video_support());
    let vinfo = tools::probe_video_info(path);
    let duration_secs = vinfo.as_ref().map(|i| i.duration_secs).unwrap_or(0.0);

    let vbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    // Source summary + GPU badge
    let info_line = if let Some(ref i) = vinfo {
        format!(
            "{}×{} · {} · {} · {} · {} kbps",
            i.width,
            i.height,
            i.v_codec.to_ascii_uppercase(),
            if i.fps_str.is_empty() { "—" } else { &i.fps_str },
            i.duration_str,
            i.bitrate_kbps
        )
    } else {
        "Plik wideo".to_string()
    };
    let top_row = gtk4::Box::builder().spacing(8).build();
    let src_lbl = gtk4::Label::builder()
        .label(&info_line)
        .hexpand(true)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    let hw_badge = gtk4::Label::builder()
        .label(&gpu.gpu_label)
        .css_classes([if gpu.has_nvenc || gpu.has_vaapi { "gpu-badge-ok" } else { "gpu-badge-cpu" }])
        .build();
    top_row.append(&src_lbl);
    top_row.append(&hw_badge);
    vbox.append(&top_row);

    let list = gtk4::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk4::SelectionMode::None)
        .build();

    let codec_keys = ["h264", "h265", "prores", "vp9", "av1"];
    let codec_labels: Vec<String> = [
        ("h264", "H.264 / AVC"),
        ("h265", "H.265 / HEVC"),
        ("prores", "Apple ProRes"),
        ("vp9", "VP9 (WebM)"),
        ("av1", "AV1"),
    ]
    .iter()
    .map(|(k, name)| {
        if let Some(hw) = gpu.supports_gpu_for(k) {
            format!("{name}  [GPU: {hw}]")
        } else {
            format!("{name}  [CPU]")
        }
    })
    .collect();
    let codec_refs: Vec<&str> = codec_labels.iter().map(|s| s.as_str()).collect();
    let codec_row = adw::ComboRow::builder()
        .title("Kodek wideo")
        .model(&gtk4::StringList::new(&codec_refs))
        .selected(0)
        .build();
    list.append(&codec_row);

    let engine_row = adw::ComboRow::builder()
        .title("Silnik kodowania")
        .model(&gtk4::StringList::new(&["Karta graficzna (GPU)", "Procesor (CPU)"]))
        .selected(if gpu.has_nvenc || gpu.has_vaapi { 0 } else { 1 })
        .build();
    list.append(&engine_row);

    let profile_row = adw::ComboRow::builder()
        .title("Profil kodeka")
        .model(&gtk4::StringList::new(&["High (zalecany)", "Main", "Baseline"]))
        .selected(0)
        .build();
    list.append(&profile_row);

    let container_row = adw::ComboRow::builder()
        .title("Kontener wyjściowy")
        .model(&gtk4::StringList::new(&["mp4", "mkv", "mov", "webm"]))
        .selected(0)
        .build();
    list.append(&container_row);

    let res_row = adw::ComboRow::builder()
        .title("Rozdzielczość (Skalowanie)")
        .model(&gtk4::StringList::new(&[
            "Oryginał",
            "2160p (4K)",
            "1440p (2K)",
            "1080p (Full HD)",
            "720p (HD)",
            "480p",
            "360p",
        ]))
        .selected(0)
        .build();
    list.append(&res_row);

    let fps_row = adw::ComboRow::builder()
        .title("Klatkaż (FPS)")
        .model(&gtk4::StringList::new(&["Oryginał", "60 fps", "30 fps", "24 fps", "15 fps"]))
        .selected(0)
        .build();
    list.append(&fps_row);

    let quality_row = adw::SpinRow::with_range(14.0, 40.0, 1.0);
    quality_row.set_title("Jakość / Kompresja (CRF / CQ)");
    quality_row.set_subtitle("Niższa wartość = lepsza jakość, większy plik (23 = balans, 28 = mocna kompresja)");
    quality_row.set_value(24.0);
    list.append(&quality_row);

    let audio_row = adw::ComboRow::builder()
        .title("Ścieżka audio")
        .model(&gtk4::StringList::new(&[
            "Kopiuj bez zmian",
            "AAC 192 kbps",
            "Opus 128 kbps",
            "PCM 16-bit (ProRes/MOV)",
            "Usuń dźwięk",
        ]))
        .selected(0)
        .build();
    list.append(&audio_row);

    vbox.append(&list);

    // Sync profile/container/GPU hint when codec or engine changes
    let update_hints = {
        let gpu_c = gpu.clone();
        let codec_r = codec_row.clone();
        let eng_r = engine_row.clone();
        let prof_r = profile_row.clone();
        let cont_r = container_row.clone();
        let aud_r = audio_row.clone();
        move |sync_defaults: bool| {
            let ck = codec_keys[codec_r.selected() as usize];
            let use_gpu = eng_r.selected() == 0;
            if let Some(hw) = gpu_c.supports_gpu_for(ck) {
                if use_gpu {
                    eng_r.set_subtitle(&format!("Aktywny enkoder sprzętowy: {hw}"));
                } else {
                    eng_r.set_subtitle(&format!("Wybrano CPU (karta wspiera: {hw})"));
                }
            } else {
                eng_r.set_subtitle("Ten kodek / sprzęt użyje kodowania programowego (CPU)");
            }
            if sync_defaults {
                match ck {
                    "prores" => {
                        prof_r.set_model(Some(&gtk4::StringList::new(&[
                            "422 Standard (profil 2)",
                            "422 HQ (profil 3)",
                            "422 LT (profil 1)",
                            "422 Proxy (profil 0)",
                        ])));
                        cont_r.set_selected(2); // mov
                        aud_r.set_selected(3); // pcm
                    }
                    "h265" => {
                        prof_r.set_model(Some(&gtk4::StringList::new(&["Main (8-bit)", "Main 10-bit"])));
                        cont_r.set_selected(0);
                    }
                    "vp9" => {
                        prof_r.set_model(Some(&gtk4::StringList::new(&["Standard"])));
                        cont_r.set_selected(3); // webm
                    }
                    "av1" => {
                        prof_r.set_model(Some(&gtk4::StringList::new(&["Main"])));
                        cont_r.set_selected(1); // mkv
                    }
                    _ => {
                        prof_r.set_model(Some(&gtk4::StringList::new(&["High (zalecany)", "Main", "Baseline"])));
                        cont_r.set_selected(0);
                    }
                }
            }
        }
    };
    update_hints(false);
    let uh1 = update_hints.clone();
    codec_row.connect_selected_notify(move |_| uh1(true));
    let uh2 = update_hints;
    engine_row.connect_selected_notify(move |_| uh2(false));

    // Live progress area
    let prog_box = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .css_classes(["prop-hero"])
        .build();
    let prog_bar = gtk4::ProgressBar::builder()
        .show_text(true)
        .text("Gotowy do konwersji")
        .build();
    let prog_status = gtk4::Label::builder()
        .label("Wybierz parametry i kliknij Kompresuj / Konwertuj.")
        .xalign(0.0)
        .wrap(true)
        .css_classes(["dim-label", "caption", "numeric"])
        .build();
    prog_box.append(&prog_bar);
    prog_box.append(&prog_status);
    vbox.append(&prog_box);

    let act_row = gtk4::Box::builder()
        .spacing(8)
        .halign(gtk4::Align::End)
        .build();
    let cancel_b = gtk4::Button::builder().label("Zamknij").build();
    let w_c = win.clone();
    cancel_b.connect_clicked(move |_| {
        w_c.close();
    });

    let go_b = gtk4::Button::builder()
        .label("Kompresuj / Konwertuj")
        .css_classes(["suggested-action"])
        .build();
    act_row.append(&cancel_b);
    act_row.append(&go_b);
    vbox.append(&act_row);

    let p_in = path.to_path_buf();
    let on_done_rc = Rc::new(on_done);
    let gpu_run = gpu.clone();
    let go_c = go_b.clone();
    let w_done = win.clone();
    let pb_c = prog_bar.clone();
    let ps_c = prog_status.clone();

    go_b.connect_clicked(move |_| {
        let ck = codec_keys[codec_row.selected() as usize].to_string();
        let use_gpu = engine_row.selected() == 0;
        let prof_idx = profile_row.selected();
        let profile = match ck.as_str() {
            "prores" => match prof_idx {
                0 => "2",
                1 => "3",
                2 => "1",
                _ => "0",
            },
            "h265" => if prof_idx == 1 { "main10" } else { "main" },
            "h264" => match prof_idx {
                1 => "main",
                2 => "baseline",
                _ => "high",
            },
            _ => "main",
        }
        .to_string();
        let container = ["mp4", "mkv", "mov", "webm"][container_row.selected() as usize].to_string();
        let target_height = [None, Some(2160), Some(1440), Some(1080), Some(720), Some(480), Some(360)]
            [res_row.selected() as usize];
        let target_fps = [None, Some(60), Some(30), Some(24), Some(15)][fps_row.selected() as usize];
        let quality = quality_row.value().round() as u32;
        let audio_mode = ["copy", "aac_192", "opus_128", "pcm", "none"][audio_row.selected() as usize].to_string();

        let stem = p_in.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
        let parent_dir = p_in.parent().unwrap_or(Path::new("/tmp"));
        let mut out_path = parent_dir.join(format!("{stem}_{ck}.{container}"));
        let mut idx = 2usize;
        while out_path.exists() {
            out_path = parent_dir.join(format!("{stem}_{ck}_{idx}.{container}"));
            idx += 1;
        }

        let opts = tools::VideoConvertOptions {
            codec: ck,
            profile,
            use_gpu,
            container,
            quality,
            target_fps,
            target_height,
            audio_mode,
        };

        go_c.set_sensitive(false);
        pb_c.set_fraction(0.02);
        pb_c.set_text(Some("2%"));
        ps_c.set_text("Przygotowywanie potoku ffmpeg…");

        let p_src = p_in.clone();
        let p_dst = out_path.clone();
        let gpu_bg = (*gpu_run).clone();
        let pb_ui = pb_c.clone();
        let ps_ui = ps_c.clone();
        let go_ui = go_c.clone();
        let w_ui = w_done.clone();
        let cb_done = on_done_rc.clone();

        glib::MainContext::default().spawn_local(async move {
            let (tx, rx) = std::sync::mpsc::channel::<(f64, String)>();
            let pb_poll = pb_ui.clone();
            let ps_poll = ps_ui.clone();
            let source_id = glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
                let mut last: Option<(f64, String)> = None;
                while let Ok(item) = rx.try_recv() {
                    last = Some(item);
                }
                if let Some((frac, msg)) = last {
                    pb_poll.set_fraction(frac.clamp(0.0, 1.0));
                    pb_poll.set_text(Some(&format!("{:.0}%", (frac * 100.0).clamp(0.0, 100.0))));
                    ps_poll.set_text(&msg);
                }
                glib::ControlFlow::Continue
            });

            let res = gio::spawn_blocking(move || {
                tools::convert_video_with_progress(&p_src, &p_dst, &opts, &gpu_bg, duration_secs, |frac, msg| {
                    let _ = tx.send((frac, msg));
                })
            })
            .await;

            source_id.remove();
            go_ui.set_sensitive(true);
            match res {
                Ok(Ok(saved)) => {
                    pb_ui.set_fraction(1.0);
                    pb_ui.set_text(Some("100%"));
                    send_island_toast(
                        "Konwersja wideo zakończona",
                        saved.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                        "video-x-generic-symbolic",
                    );
                    cb_done(saved);
                    w_ui.close();
                }
                Ok(Err(e)) => {
                    ps_ui.set_text(&format!("Błąd: {e}"));
                }
                Err(_) => {
                    ps_ui.set_text("Błąd wątku konwersji");
                }
            }
        });
    });

    tv.set_content(Some(&gtk4::ScrolledWindow::builder().child(&vbox).vexpand(true).build()));
    win.set_child(Some(&tv));
    win.present(Some(parent));
}
