use crate::apps;
use crate::ui::apps_page;
use crate::crystalde;
use crate::fileops;
use crate::folder_colors;
use crate::scanner::{self, FileEntry, SortKey};
use crate::settings::{self, AppSettings};
use crate::tags;
use crate::thumbs;
use crate::tools;
use crate::ui::dialogs;
use crate::ui::preview::PreviewPane;
use crate::ui::quicklook::QuickLook;
use crate::ui::sidebar::Sidebar;
use crate::ui::views::{FileViews, ViewCallbacks, ViewMode};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use calcite::segmented::{Item as Segment, Segmented};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const APP_ID: &str = "dev.crystalde.LFiles";
pub const APP_NAME: &str = "LFiles";

const KINDS: [&str; 6] = ["Wszystko", "Foldery", "Obrazy", "Filmy", "Dokumenty", "Archiwa"];

const SORT_CHOICES: [(&str, SortKey, bool); 5] = [
    ("Nazwa A–Z", SortKey::Name, false),
    ("Najnowsze", SortKey::Date, true),
    ("Najstarsze", SortKey::Date, false),
    ("Największe", SortKey::Size, true),
    ("Typ", SortKey::Type, false),
];

/// Czy wpis pasuje do filtra o numerze z `KINDS`.
fn kind_matches(kind: usize, e: &FileEntry) -> bool {
    let t = e.content_type.as_str();
    let archive = ["zip", "tar", "7z", "rar", "compressed", "gzip", "zstd", "-xz", "bzip"]
        .iter()
        .any(|part| t.contains(part));
    match kind {
        1 => e.is_dir,
        2 => t.starts_with("image/"),
        3 => t.starts_with("video/"),
        4 => !archive && (t.starts_with("text/") || ["pdf", "document", "msword", "sheet", "presentation"].iter().any(|p| t.contains(p))),
        5 => archive && !t.contains("document"),
        _ => true,
    }
}

#[derive(Clone)]
struct ClipboardState {
    paths: Vec<PathBuf>,
    is_cut: bool,
}

#[derive(Clone)]
pub enum UndoOp {
    Rename { old: PathBuf, new: PathBuf },
    Moved { pairs: Vec<(PathBuf, PathBuf)> },
    Created { paths: Vec<PathBuf>, trashed: Vec<(PathBuf, Option<PathBuf>)> },
    Trashed { items: Vec<(PathBuf, Option<PathBuf>)> },
}

pub struct PaneState {
    pub views: Rc<FileViews>,
    pub loc: RefCell<String>,
    pub back_stack: RefCell<Vec<String>>,
    pub forward_stack: RefCell<Vec<String>>,
    pub all_entries: RefCell<Vec<FileEntry>>,
    pub monitor: RefCell<Option<gio::FileMonitor>>,
}

pub struct TabWorkspace {
    pub page: adw::TabPage,
    pub paned: gtk4::Paned,
    pub panes: [PaneState; 2],
    pub active_idx: Cell<usize>,
    pub dual_mode: Cell<bool>,
}

pub fn data_dir() -> PathBuf {
    if let Ok(exe) = env::current_exe() {
        if let Some(prefix) = exe.parent().and_then(|p| p.parent()) {
            let share_data = prefix.join("share").join("lfiles").join("data");
            if share_data.is_dir() {
                return share_data;
            }
        }
        if let Some(root) = exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent()) {
            let repo_data = root.join("data");
            if repo_data.is_dir() {
                return repo_data;
            }
        }
    }
    PathBuf::from("data")
}

pub fn apply_theme_and_css() {
    let cd = crystalde::read_theme(None);
    if let Some(gs) = gtk4::Settings::default() {
        gs.set_gtk_enable_animations(true);
        if !cd.icon_theme.is_empty() {
            gs.set_gtk_icon_theme_name(Some(&cd.icon_theme));
        }
    }
    let Some(display) = gdk::Display::default() else { return };
    calcite::style::install(&display);
    let ddir = data_dir();

    let base_css = gtk4::CssProvider::new();
    let base_path = ddir.join("base.css");
    if base_path.is_file() {
        base_css.load_from_path(&base_path);
        gtk4::style_context_add_provider_for_display(
            &display,
            &base_css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let icons_dir = ddir.join("icons");
    if icons_dir.is_dir() {
        gtk4::IconTheme::for_display(&display).add_search_path(&icons_dir);
    }

    let sm = adw::StyleManager::default();
    match cd.color_scheme.as_str() {
        "dark" => sm.set_color_scheme(adw::ColorScheme::ForceDark),
        "light" => sm.set_color_scheme(adw::ColorScheme::ForceLight),
        _ => sm.set_color_scheme(adw::ColorScheme::Default),
    }

    let mut css_lines = Vec::new();
    if let Some(hex) = crystalde::accent_hex(&cd.accent) {
        css_lines.push(format!("@define-color accent_bg_color {hex};"));
        css_lines.push(format!("@define-color accent_color {hex};"));
    }
    if cd.renderer_profile == "glass" {
        let sidebar_alpha = cd.tint_alpha.clamp(0.65, 0.90);
        css_lines.push(
            "window.odysseus-window, .file-pane { background-color: @window_bg_color; }".to_string(),
        );
        css_lines.push(format!(
            ".sidebar-pane {{ background-color: alpha(@sidebar_bg_color, {sidebar_alpha:.2}); }}"
        ));
    }
    if !css_lines.is_empty() {
        let dyn_css = gtk4::CssProvider::new();
        dyn_css.load_from_string(&css_lines.join("\n"));
        gtk4::style_context_add_provider_for_display(
            &display,
            &dyn_css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }
}

fn color_dot(hex: &str) -> gtk4::DrawingArea {
    let dot = gtk4::DrawingArea::builder().width_request(12).height_request(12).build();
    let channel = |i: usize| f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(128)) / 255.0;
    let (r, g, b) = (channel(1), channel(3), channel(5));
    dot.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgb(r, g, b);
        cr.arc(f64::from(w) / 2.0, f64::from(h) / 2.0, 5.5, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    });
    dot
}

pub struct AppWindow {
    pub win: adw::ApplicationWindow,
    toast_overlay: adw::ToastOverlay,
    sidebar: Rc<Sidebar>,
    tab_view: adw::TabView,
    tabs: Rc<RefCell<Vec<Rc<TabWorkspace>>>>,
    preview_pane: Rc<PreviewPane>,
    preview_btn: gtk4::ToggleButton,
    dual_bar: gtk4::Revealer,
    top_path_stack: gtk4::Stack,
    top_path_box: gtk4::Box,
    top_path_entry: gtk4::Entry,
    bottom_status: gtk4::Label,
    batch_rev: gtk4::Revealer,
    batch_lbl: gtk4::Label,
    progress_rev: gtk4::Revealer,
    progress_lbl: gtk4::Label,
    progress_bar: gtk4::ProgressBar,
    transfer_cancel: Rc<RefCell<Option<Arc<AtomicBool>>>>,
    search_entry: gtk4::SearchEntry,
    kind_filter: Segmented,
    sort_label: gtk4::Label,
    /// Sortowanie katalogu domowego: zwykłe, niezależne od reszty.
    home_sort: Cell<(SortKey, bool)>,
    /// Numer ostatniego szukania: wyniki starszych są porzucane.
    search_seq: Cell<u64>,
    dual_btn: gtk4::ToggleButton,
    cfg: Rc<RefCell<AppSettings>>,
    clipboard: Rc<RefCell<Option<ClipboardState>>>,
    undo_stack: Rc<RefCell<Vec<UndoOp>>>,
    redo_stack: Rc<RefCell<Vec<UndoOp>>>,
    quicklook: Rc<RefCell<Option<Rc<QuickLook>>>>,
}

impl AppWindow {
    pub fn new(app: &adw::Application, initial_loc: &str) -> Rc<Self> {
        let cfg = settings::load();
        let win = adw::ApplicationWindow::builder()
            .application(app)
            .title(APP_NAME)
            .default_width(cfg.window_width.max(480))
            .default_height(cfg.window_height.max(360))
            .width_request(420)
            .height_request(360)
            .build();
        win.add_css_class("odysseus-window");

        let toast_overlay = adw::ToastOverlay::new();
        let split = adw::OverlaySplitView::builder()
            .sidebar_width_fraction(0.21)
            .min_sidebar_width(210.0)
            .max_sidebar_width(300.0)
            .show_sidebar(true)
            .build();

        let sb_tv = adw::ToolbarView::new();
        sb_tv.add_css_class("sidebar-pane");
        let sb_hb = adw::HeaderBar::builder().show_end_title_buttons(false).build();
        let brand = gtk4::Box::builder().spacing(10).margin_start(14).build();
        brand.append(&gtk4::Image::builder().icon_name(APP_ID).pixel_size(20).build());
        brand.append(&gtk4::Label::builder().label(APP_NAME).css_classes(["heading"]).build());
        sb_hb.pack_start(&brand);
        sb_hb.set_title_widget(Some(&gtk4::Box::new(gtk4::Orientation::Horizontal, 0)));
        sb_tv.add_top_bar(&sb_hb);

        let main_tv = adw::ToolbarView::new();
        main_tv.set_top_bar_style(adw::ToolbarStyle::Flat);
        let hb = adw::HeaderBar::builder()
            .css_classes(["main-header"])
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();
        let bar = gtk4::Box::builder().spacing(5).hexpand(true).build();
        hb.set_title_widget(Some(&bar));

        let sb_btn = gtk4::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .active(true)
            .tooltip_text("Pasek boczny (Ctrl+F9)")
            .build();
        sb_btn
            .bind_property("active", &split, "show-sidebar")
            .bidirectional()
            .build();
        bar.append(&sb_btn);

        let back_btn = gtk4::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text("Wstecz (Alt+←)")
            .build();
        let fwd_btn = gtk4::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text("Dalej (Alt+→)")
            .build();
        bar.append(&back_btn);
        bar.append(&fwd_btn);

        let top_path_stack = gtk4::Stack::builder()
            .hexpand(true)
            .transition_type(gtk4::StackTransitionType::None)
            .build();
        let top_path_pill = gtk4::Box::builder()
            .hexpand(true)
            .spacing(2)
            .css_classes(["path-crumbs-frame"])
            .build();
        let top_path_box = gtk4::Box::builder()
            .spacing(2)
            .hexpand(true)
            .build();
        let top_copy_btn = gtk4::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text("Kopiuj ścieżkę")
            .valign(gtk4::Align::Center)
            .focusable(false)
            .css_classes(["flat", "path-copy-btn"])
            .build();
        let path_scroll = gtk4::ScrolledWindow::builder()
            .child(&top_path_box)
            .hexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        // Po przeliczeniu układu, inaczej GTK nadpisuje pozycję.
        path_scroll.hadjustment().connect_changed(|a| {
            let a = a.clone();
            glib::idle_add_local_once(move || a.set_value(a.upper() - a.page_size()));
        });
        top_path_pill.append(&path_scroll);
        top_path_pill.append(&top_copy_btn);
        let search_entry = gtk4::SearchEntry::builder()
            .placeholder_text("Szukaj tu i w podfolderach")
            .width_chars(18)
            .search_delay(180)
            .css_classes(["path-search"])
            .build();
        top_path_pill.append(&search_entry);
        top_path_stack.add_named(&top_path_pill, Some("crumbs"));

        let top_path_entry = gtk4::Entry::builder()
            .hexpand(true)
            .css_classes(["path-entry"])
            .placeholder_text("Wpisz ścieżkę…")
            .secondary_icon_name("edit-copy-symbolic")
            .secondary_icon_tooltip_text("Kopiuj ścieżkę")
            .build();
        top_path_stack.add_named(&top_path_entry, Some("entry"));
        top_path_stack.set_visible_child_name("crumbs");
        bar.append(&top_path_stack);

        let initial_mode = ViewMode::from_str(&cfg.view_mode);
        let btn_list = gtk4::ToggleButton::builder()
            .icon_name("view-list-symbolic")
            .tooltip_text("Lista (Ctrl+1)")
            .active(initial_mode == ViewMode::List)
            .build();
        let btn_grid = gtk4::ToggleButton::builder()
            .icon_name("view-grid-symbolic")
            .tooltip_text("Siatka (Ctrl+2)")
            .group(&btn_list)
            .active(initial_mode == ViewMode::Grid)
            .build();
        // Ikona motywu ma pierwszeństwo: własna ginie, gdy lokalny `hicolor` nie zna katalogu `actions`.
        let columns_icon = if gdk::Display::default()
            .is_some_and(|d| gtk4::IconTheme::for_display(&d).has_icon("view-column-symbolic"))
        {
            "view-column-symbolic"
        } else {
            "odysseus-view-columns-symbolic"
        };
        let btn_cols = gtk4::ToggleButton::builder()
            .icon_name(columns_icon)
            .tooltip_text("Kolumny (Ctrl+3)")
            .group(&btn_list)
            .active(initial_mode == ViewMode::Columns)
            .build();
        let btn_gal = gtk4::ToggleButton::builder()
            .icon_name("folder-pictures-symbolic")
            .tooltip_text("Galeria (Ctrl+4)")
            .group(&btn_list)
            .active(initial_mode == ViewMode::Gallery)
            .build();
        let modes = [&btn_list, &btn_grid, &btn_cols, &btn_gal];
        let view_switch = Segmented::new(34, 13.0);
        view_switch.set_items(
            ["Lista (Ctrl+1)", "Siatka (Ctrl+2)", "Kolumny (Ctrl+3)", "Galeria (Ctrl+4)"]
                .map(|t| Segment { label: String::new(), tooltip: t.into() })
                .to_vec(),
            modes.iter().position(|b| b.is_active()).unwrap_or(0),
        );
        view_switch.set_icons(&[
            "view-list-symbolic",
            "view-grid-symbolic",
            columns_icon,
            "folder-pictures-symbolic",
        ]);
        view_switch.set_size_request(152, -1);
        view_switch.set_valign(gtk4::Align::Center);
        for (i, b) in modes.iter().enumerate() {
            let sw = view_switch.clone();
            b.connect_toggled(move |b| {
                if b.is_active() {
                    sw.select(i);
                }
            });
        }
        let picks = modes.map(|b| b.clone());
        view_switch.connect_picked(move |i| picks[i].set_active(true));

        let menu_toggle = |icon: &str, label: &str| {
            gtk4::ToggleButton::builder()
                .child(&adw::ButtonContent::builder().icon_name(icon).label(label).halign(gtk4::Align::Start).build())
                .css_classes(["flat", "calcite-menu-item"])
                .build()
        };
        let dual_btn = menu_toggle("view-dual-symbolic", "Dwa panele (F3)");
        let preview_btn = menu_toggle("sidebar-show-right-symbolic", "Panel podglądu (F4)");
        let hidden_btn = menu_toggle("view-reveal-symbolic", "Ukryte pliki (Ctrl+H)");
        hidden_btn.set_active(cfg.show_hidden);
        let shortcuts_btn = gtk4::Button::builder()
            .child(&adw::ButtonContent::builder().icon_name("input-keyboard-symbolic").label("Skróty klawiszowe (F1)").halign(gtk4::Align::Start).build())
            .css_classes(["flat", "calcite-menu-item"])
            .build();
        let more_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .build();
        more_box.append(&dual_btn);
        more_box.append(&preview_btn);
        more_box.append(&hidden_btn);
        more_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        more_box.append(&shortcuts_btn);
        let more_pop = gtk4::Popover::builder().child(&more_box).build();
        let pop = more_pop.clone();
        shortcuts_btn.connect_clicked(move |_| pop.popdown());

        bar.append(&view_switch);

        let new_menu = gio::Menu::new();
        new_menu.append(Some("Nowy folder"), Some("win.new-folder"));
        new_menu.append(Some("Nowy plik…"), Some("win.new-file"));
        new_menu.append(Some("Nowa karta"), Some("win.new-tab"));
        bar.append(
            &gtk4::MenuButton::builder()
                .icon_name("list-add-symbolic")
                .tooltip_text("Nowy")
                .menu_model(&new_menu)
                .build(),
        );
        bar.append(
            &gtk4::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .tooltip_text("Więcej")
                .popover(&more_pop)
                .build(),
        );
        bar.append(&gtk4::WindowControls::new(gtk4::PackType::End));
        main_tv.add_top_bar(&hb);

        // Pasek filtrów i sortowania pod ścieżką
        let kind_filter = Segmented::new(30, 12.0);
        kind_filter.set_items(
            KINDS.iter().map(|k| Segment { label: k.to_string(), tooltip: String::new() }).collect(),
            0,
        );
        kind_filter.set_size_request(520, -1);
        kind_filter.set_halign(gtk4::Align::Start);
        kind_filter.set_hexpand(true);
        let sort_label = gtk4::Label::new(None);
        let sort_box = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(2).build();
        let sort_pop = gtk4::Popover::builder().child(&sort_box).build();
        let sort_btn = gtk4::MenuButton::builder()
            .child(&sort_label)
            .popover(&sort_pop)
            .css_classes(["flat", "sort-button"])
            .build();
        let filter_row = gtk4::Box::builder().spacing(12).css_classes(["filter-row"]).build();
        filter_row.append(&kind_filter);
        filter_row.append(&sort_btn);
        main_tv.add_top_bar(&filter_row);
        // Pisanie gdziekolwiek nad listą plików trafia do szukania.
        search_entry.set_key_capture_widget(Some(&main_tv));

        // TabBar with + button & context menu
        let tab_menu = gio::Menu::new();
        tab_menu.append(Some("Nowa karta"), Some("win.new-tab"));
        tab_menu.append(Some("Duplikuj kartę"), Some("win.duplicate-tab"));
        tab_menu.append(Some("Zamknij kartę"), Some("win.close-tab"));

        let tab_view = adw::TabView::builder()
            .vexpand(true)
            .hexpand(true)
            .menu_model(&tab_menu)
            .build();
        let tab_add_btn = gtk4::Button::builder()
            .icon_name("tab-new-symbolic")
            .tooltip_text("Nowa karta (Ctrl+T)")
            .css_classes(["flat"])
            .build();
        let tab_bar = adw::TabBar::builder()
            .view(&tab_view)
            .autohide(true)
            .expand_tabs(true)
            .end_action_widget(&tab_add_btn)
            .build();
        main_tv.add_top_bar(&tab_bar);

        // Dual-panel action bar (shown when F3 split is active)
        let dual_act_bar = gtk4::ActionBar::builder().css_classes(["dual-bar"]).build();
        let copy_other_btn = gtk4::Button::builder()
            .label("Kopiuj do drugiego panelu (F6)")
            .css_classes(["suggested-action"])
            .build();
        let move_other_btn = gtk4::Button::builder()
            .label("Przenieś do drugiego panelu (Shift+F6)")
            .build();
        let switch_pane_btn = gtk4::Button::builder()
            .label("Przełącz panel (Ctrl+Tab)")
            .build();
        let dual_term_btn = gtk4::Button::builder()
            .icon_name("utilities-terminal-symbolic")
            .tooltip_text("Otwórz w terminalu")
            .build();
        let dual_center = gtk4::Box::builder().spacing(8).build();
        dual_center.append(&copy_other_btn);
        dual_center.append(&move_other_btn);
        dual_center.append(&switch_pane_btn);
        dual_act_bar.set_center_widget(Some(&dual_center));
        dual_act_bar.pack_end(&dual_term_btn);
        let dual_bar = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideUp)
            .transition_duration(180)
            .reveal_child(false)
            .child(&dual_act_bar)
            .build();
        main_tv.add_bottom_bar(&dual_bar);

        let bottom_bar = gtk4::Box::builder()
            .spacing(12)
            .css_classes(["finder-bottom-bar"])
            .build();
        let bottom_status = gtk4::Label::builder()
            .xalign(1.0)
            .hexpand(true)
            .css_classes(["dim-label", "numeric"])
            .build();
        bottom_bar.append(&bottom_status);
        main_tv.add_bottom_bar(&bottom_bar);

        let aw_slot: Rc<RefCell<Option<Rc<Self>>>> = Rc::new(RefCell::new(None));

        let aw_for_sb = aw_slot.clone();
        let aw_for_sb_drop = aw_slot.clone();
        let aw_for_drive = aw_slot.clone();
        let sidebar = Sidebar::new(
            move |target| {
                if let Some(aw) = aw_for_sb.borrow().as_ref() {
                    if target == "connect:///" {
                        let aw_c = aw.clone();
                        dialogs::show_connect_dialog(&aw.win, move |uri| aw_c.navigate(&uri, true));
                    } else {
                        aw.navigate(target, true);
                    }
                }
            },
            move |sources, dest, is_move| {
                if let Some(aw) = aw_for_sb_drop.borrow().as_ref() {
                    aw.run_transfer(sources, dest, is_move);
                }
            },
            move |d_name, d_path| {
                if let Some(aw) = aw_for_drive.borrow().as_ref() {
                    dialogs::show_drive_properties_dialog(&aw.win, &d_name, &d_path);
                }
            },
        );
        sb_tv.set_content(Some(&sidebar.root));
        split.set_sidebar(Some(&sb_tv));

        let aw_pv_open = aw_slot.clone();
        let aw_pv_ql = aw_slot.clone();
        let preview_pane = PreviewPane::new(
            move |e| {
                if let Some(aw) = aw_pv_open.borrow().as_ref() {
                    aw.activate_entry(e);
                }
            },
            move || {
                if let Some(aw) = aw_pv_ql.borrow().as_ref() {
                    aw.toggle_quicklook();
                }
            },
        );

        let center_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        center_box.append(&tab_view);
        center_box.append(&preview_pane.revealer);

        let batch_lbl = gtk4::Label::builder()
            .label("0 zazn.")
            .css_classes(["caption", "heading"])
            .margin_start(6)
            .margin_end(4)
            .build();
        let batch_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .css_classes(["calcite-bar", "batch-pill"])
            .build();
        batch_box.append(&batch_lbl);
        for (icon, label, act) in [
            ("edit-copy-symbolic", "Kopiuj", "win.copy"),
            ("edit-cut-symbolic", "Wytnij", "win.cut"),
            ("package-x-generic-symbolic", "Spakuj", "win.compress"),
            ("user-trash-symbolic", "Do kosza", "win.trash"),
        ] {
            let b = gtk4::Button::builder()
                .child(&adw::ButtonContent::builder().icon_name(icon).label(label).build())
                .action_name(act)
                .css_classes(["flat"])
                .build();
            if act == "win.trash" {
                b.add_css_class("trash-action");
            }
            batch_box.append(&b);
        }
        let batch_rev = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideUp)
            .transition_duration(180)
            .reveal_child(false)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::End)
            .child(&batch_box)
            .build();

        let progress_lbl = gtk4::Label::builder()
            .label("Kopiowanie…")
            .css_classes(["caption"])
            .ellipsize(pango::EllipsizeMode::Middle)
            .xalign(0.0)
            .hexpand(true)
            .build();
        let progress_bar = gtk4::ProgressBar::builder()
            .width_request(200)
            .valign(gtk4::Align::Center)
            .build();
        let cancel_btn = gtk4::Button::builder()
            .label("Anuluj")
            .css_classes(["flat", "destructive-action", "caption"])
            .build();
        let progress_row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["calcite-bar", "batch-pill", "transfer-progress-pill"])
            .build();
        progress_row.append(&progress_lbl);
        progress_row.append(&progress_bar);
        progress_row.append(&cancel_btn);
        let progress_rev = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(180)
            .reveal_child(false)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Start)
            .margin_top(10)
            .child(&progress_row)
            .build();

        let center_overlay = gtk4::Overlay::new();
        center_overlay.set_child(Some(&center_box));
        center_overlay.add_overlay(&batch_rev);
        center_overlay.add_overlay(&progress_rev);

        main_tv.set_content(Some(&center_overlay));
        split.set_content(Some(&main_tv));
        toast_overlay.set_child(Some(&split));
        win.set_content(Some(&toast_overlay));

        let transfer_cancel: Rc<RefCell<Option<Arc<AtomicBool>>>> = Rc::new(RefCell::new(None));
        let tc_click = transfer_cancel.clone();
        cancel_btn.connect_clicked(move |_| {
            if let Some(flag) = tc_click.borrow().as_ref() {
                flag.store(true, Ordering::Relaxed);
            }
        });

        let aw = Rc::new(Self {
            win: win.clone(),
            toast_overlay,
            sidebar,
            tab_view: tab_view.clone(),
            tabs: Rc::new(RefCell::new(Vec::new())),
            preview_pane: preview_pane.clone(),
            preview_btn: preview_btn.clone(),
            dual_bar,
            top_path_stack,
            top_path_box,
            top_path_entry,
            bottom_status,
            batch_rev,
            batch_lbl,
            progress_rev,
            progress_lbl,
            progress_bar,
            transfer_cancel,
            search_entry,
            kind_filter,
            sort_label,
            home_sort: Cell::new((SortKey::Name, false)),
            search_seq: Cell::new(0),
            dual_btn: dual_btn.clone(),
            cfg: Rc::new(RefCell::new(cfg)),
            clipboard: Rc::new(RefCell::new(None)),
            undo_stack: Rc::new(RefCell::new(Vec::new())),
            redo_stack: Rc::new(RefCell::new(Vec::new())),
            quicklook: Rc::new(RefCell::new(None)),
        });
        *aw_slot.borrow_mut() = Some(aw.clone());

        let aw_tab = aw.clone();
        tab_view.connect_selected_page_notify(move |_| {
            aw_tab.on_tab_switched();
        });

        let aw_cp = aw.clone();
        top_copy_btn.connect_clicked(move |_| {
            aw_cp.copy_current_location();
        });

        let path_click = gtk4::GestureClick::builder()
            .button(1)
            .propagation_phase(gtk4::PropagationPhase::Bubble)
            .build();
        let aw_pc = aw.clone();
        path_click.connect_released(move |g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            aw_pc.begin_path_edit();
        });
        top_path_pill.add_controller(path_click);

        let aw_pe_icon = aw.clone();
        aw.top_path_entry.connect_icon_release(move |entry, pos| {
            if pos == gtk4::EntryIconPosition::Secondary {
                let text = entry.text().to_string();
                if let Some(d) = gdk::Display::default() {
                    d.clipboard().set_text(&text);
                    aw_pe_icon.toast("Skopiowano ścieżkę");
                }
            }
        });

        let aw_pe_act = aw.clone();
        aw.top_path_entry.connect_activate(move |entry| {
            let raw = entry.text().to_string();
            aw_pe_act.commit_path_edit(&raw);
        });

        let aw_kind = aw.clone();
        aw.kind_filter.connect_picked(move |i| {
            aw_kind.kind_filter.select(i);
            aw_kind.apply_filter();
        });
        for (text, key, desc) in SORT_CHOICES {
            let item = gtk4::Button::builder()
                .label(text)
                .css_classes(["flat", "calcite-menu-item"])
                .build();
            let aw_sort = aw.clone();
            let pop = sort_pop.clone();
            item.connect_clicked(move |_| {
                pop.popdown();
                aw_sort.set_sort(key, desc);
            });
            sort_box.append(&item);
        }

        let pe_focus = gtk4::EventControllerFocus::new();
        let aw_pe_blur = aw.clone();
        pe_focus.connect_leave(move |_| {
            let aw_idle = aw_pe_blur.clone();
            glib::idle_add_local_once(move || {
                if aw_idle.top_path_stack.visible_child_name().as_deref() != Some("entry") {
                    return;
                }
                let still_in_entry =
                    gtk4::prelude::GtkWindowExt::focus(&aw_idle.win).is_some_and(|w| {
                        w == *aw_idle.top_path_entry.upcast_ref::<gtk4::Widget>()
                            || w.is_ancestor(&aw_idle.top_path_entry)
                    });
                if !still_in_entry {
                    aw_idle.end_path_edit();
                }
            });
        });
        aw.top_path_entry.add_controller(pe_focus);

        let aw_close_tab = aw.clone();
        tab_view.connect_close_page(move |tv, page| {
            let close = tv.n_pages() > 1;
            if close {
                aw_close_tab.tabs.borrow_mut().retain(|t| t.page != *page);
            }
            tv.close_page_finish(page, close);
            glib::Propagation::Stop
        });

        let aw_nt2 = aw.clone();
        tab_add_btn.connect_clicked(move |_| {
            let loc = aw_nt2.active_pane_loc();
            aw_nt2.new_tab(&loc);
        });
        let aw_sc = aw.clone();
        shortcuts_btn.connect_clicked(move |_| dialogs::show_shortcuts_dialog(&aw_sc.win));

        let aw_co = aw.clone();
        copy_other_btn.connect_clicked(move |_| aw_co.transfer_to_other_pane(false));
        let aw_mo = aw.clone();
        move_other_btn.connect_clicked(move |_| aw_mo.transfer_to_other_pane(true));
        let aw_sp = aw.clone();
        switch_pane_btn.connect_clicked(move |_| {
            let tw = aw_sp.current_tab();
            if tw.dual_mode.get() {
                aw_sp.set_active_pane_in(&tw, 1 - tw.active_idx.get());
            }
        });
        let aw_dt = aw.clone();
        dual_term_btn.connect_clicked(move |_| {
            let p = PathBuf::from(aw_dt.active_pane_loc());
            let _ = crystalde::open_in_terminal(&p);
        });

        let aw_pv = aw.clone();
        preview_btn.connect_toggled(move |b| {
            aw_pv.preview_pane.revealer.set_reveal_child(b.is_active());
            if b.is_active() {
                let first = aw_pv.active_views().selected_entries().into_iter().next();
                aw_pv.preview_pane.show_entry(first.as_ref());
            }
        });

        let cfg_save = aw.cfg.clone();
        win.connect_close_request(move |w| {
            let mut c = cfg_save.borrow_mut();
            c.window_width = w.width();
            c.window_height = w.height();
            settings::save(&c);
            glib::Propagation::Proceed
        });

        aw.wire_controls(
            &back_btn,
            &fwd_btn,
            &btn_list,
            &btn_grid,
            &btn_cols,
            &btn_gal,
            &dual_btn,
            &hidden_btn,
        );
        aw.setup_actions();

        aw.new_tab(initial_loc);
        if let Ok(mode) = std::env::var("LFILES_DEMO_MODE") {
            let aw_demo = aw.clone();
            let loc_demo = initial_loc.to_string();
            glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || {
                let demo_dir = PathBuf::from(&loc_demo);
                match mode.as_str() {
                    "grid" => {
                        aw_demo.active_views().set_mode(ViewMode::Grid);
                        aw_demo.preview_pane.revealer.set_reveal_child(true);
                        if let Ok(entries) = crate::scanner::scan_dir(&demo_dir, false, crate::scanner::SortKey::Name, false) {
                            if let Some(entry) = entries.into_iter().find(|e| e.name == "render_crystal_ui.png") {
                                aw_demo.preview_pane.show_entry(Some(&entry));
                            }
                        }
                    }
                    "split" => {
                        aw_demo.toggle_dual(true);
                    }
                    "columns" => {
                        aw_demo.active_views().set_mode(ViewMode::Columns);
                    }
                    "video" => {
                        let vp = demo_dir.join("trailer_4k_demo.mp4");
                        dialogs::show_video_convert_dialog(&aw_demo.win, &vp, |_| {});
                    }
                    "props_video" => {
                        if let Ok(entries) = crate::scanner::scan_dir(&demo_dir, false, crate::scanner::SortKey::Name, false) {
                            if let Some(entry) = entries.into_iter().find(|e| e.name == "trailer_4k_demo.mp4") {
                                dialogs::show_properties_dialog(&aw_demo.win, &entry);
                            }
                        }
                    }
                    "archive" => {
                        let ap = demo_dir.join("backup_projektu.zip");
                        dialogs::show_archive_dialog(&aw_demo.win, &ap, || {});
                    }
                    "drive" => {
                        dialogs::show_drive_properties_dialog(&aw_demo.win, "System NVMe (256 GB)", std::path::Path::new("/"));
                    }
                    _ => {}
                }
            });
        }
        aw
    }

    pub fn new_tab(self: &Rc<Self>, loc: &str) {
        let make_pane_views = |idx: usize, tab_holder: Rc<RefCell<Option<Rc<TabWorkspace>>>>| -> PaneState {
            let aw_act = self.clone();
            let aw_sel = self.clone();
            let aw_ctx = self.clone();
            let aw_drop = self.clone();
            let aw_col = self.clone();
            let aw_tab = self.clone();
            let aw_sort = self.clone();

            let th1 = tab_holder.clone();
            let th2 = tab_holder.clone();
            let th3 = tab_holder.clone();
            let th4 = tab_holder.clone();

            let views = FileViews::new(ViewCallbacks {
                on_activate: Rc::new(move |entry| {
                    if let Some(t) = th1.borrow().as_ref() {
                        aw_act.set_active_pane_in(t, idx);
                    }
                    aw_act.activate_entry(entry);
                }),
                on_selection_changed: Rc::new(move || {
                    if let Some(t) = th2.borrow().as_ref() {
                        aw_sel.set_active_pane_in(t, idx);
                    }
                    aw_sel.on_selection_changed();
                }),
                on_context_menu: Rc::new(move |x, y, on_item| {
                    if let Some(t) = th3.borrow().as_ref() {
                        aw_ctx.set_active_pane_in(t, idx);
                    }
                    aw_ctx.show_context_menu(x, y, on_item);
                }),
                on_drop: Rc::new(move |sources, dest, is_move| {
                    aw_drop.run_transfer(sources, dest, is_move);
                }),
                on_columns_nav: Rc::new(move |dir| {
                    if let Some(t) = th4.borrow().as_ref() {
                        aw_col.set_active_pane_in(t, idx);
                        let s = dir.to_string_lossy().to_string();
                        *t.panes[idx].loc.borrow_mut() = s.clone();
                        aw_col.win.set_title(Some(&format!("{s} — {APP_NAME}")));
                        aw_col.update_path_bars(&s);
                        aw_col.update_status(&s);
                    }
                }),
                on_open_tab: Rc::new(move |dir| {
                    aw_tab.new_tab(&dir.to_string_lossy());
                }),
                on_sort: Rc::new(move |key, descending| {
                    aw_sort.sort_by(key, descending);
                }),
            });

            let mode = ViewMode::from_str(&self.cfg.borrow().view_mode);
            views.set_mode(mode);
            views.stack.add_css_class("file-pane");
            if idx == 0 {
                views.stack.add_css_class("active-pane");
            }

            let click = gtk4::GestureClick::builder()
                .button(0)
                .propagation_phase(gtk4::PropagationPhase::Capture)
                .build();
            let aw_focus = self.clone();
            let th_focus = tab_holder.clone();
            click.connect_pressed(move |_, _, _, _| {
                if let Some(t) = th_focus.borrow().as_ref() {
                    aw_focus.set_active_pane_in(t, idx);
                }
            });
            views.stack.add_controller(click);

            PaneState {
                views,
                loc: RefCell::new(String::new()),
                back_stack: RefCell::new(Vec::new()),
                forward_stack: RefCell::new(Vec::new()),
                all_entries: RefCell::new(Vec::new()),
                monitor: RefCell::new(None),
            }
        };

        let tab_holder: Rc<RefCell<Option<Rc<TabWorkspace>>>> = Rc::new(RefCell::new(None));
        let left_pane = make_pane_views(0, tab_holder.clone());
        let right_pane = make_pane_views(1, tab_holder.clone());
        right_pane.views.stack.set_visible(false);

        let paned = gtk4::Paned::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .wide_handle(false)
            .resize_start_child(true)
            .resize_end_child(true)
            .start_child(&left_pane.views.stack)
            .end_child(&right_pane.views.stack)
            .build();

        let page = self.tab_view.append(&paned);
        let tw = Rc::new(TabWorkspace {
            page: page.clone(),
            paned,
            panes: [left_pane, right_pane],
            active_idx: Cell::new(0),
            dual_mode: Cell::new(false),
        });
        *tab_holder.borrow_mut() = Some(tw.clone());
        self.tabs.borrow_mut().push(tw.clone());
        self.tab_view.set_selected_page(&page);
        self.load_location_into(&tw, 0, loc);
        self.sidebar.select_target(loc);
    }

    fn current_tab(&self) -> Rc<TabWorkspace> {
        if let Some(page) = self.tab_view.selected_page() {
            if let Some(tw) = self.tabs.borrow().iter().find(|t| t.page == page) {
                return tw.clone();
            }
        }
        self.tabs.borrow()[0].clone()
    }

    fn active_pane_loc(&self) -> String {
        let tw = self.current_tab();
        tw.panes[tw.active_idx.get()].loc.borrow().clone()
    }

    fn active_views(&self) -> Rc<FileViews> {
        let tw = self.current_tab();
        tw.panes[tw.active_idx.get()].views.clone()
    }

    fn set_active_pane_in(self: &Rc<Self>, tw: &Rc<TabWorkspace>, idx: usize) {
        if tw.active_idx.get() == idx {
            return;
        }
        tw.panes[tw.active_idx.get()]
            .views
            .stack
            .remove_css_class("active-pane");
        tw.active_idx.set(idx);
        tw.panes[idx].views.stack.add_css_class("active-pane");
        let loc = tw.panes[idx].loc.borrow().clone();
        if !loc.is_empty() {
            self.sidebar.select_target(&loc);
            self.update_path_bars(&loc);
            self.update_status(&loc);
        }
    }

    fn on_tab_switched(self: &Rc<Self>) {
        if self.tabs.borrow().is_empty() {
            return;
        }
        let tw = self.current_tab();
        self.dual_btn.set_active(tw.dual_mode.get());
        self.dual_bar.set_reveal_child(tw.dual_mode.get());
        let loc = tw.panes[tw.active_idx.get()].loc.borrow().clone();
        if !loc.is_empty() {
            self.sidebar.select_target(&loc);
            self.update_path_bars(&loc);
            self.update_status(&loc);
        }
    }

    fn toggle_dual(self: &Rc<Self>, on: bool) {
        if on {
            self.win.add_css_class("dual");
        } else {
            self.win.remove_css_class("dual");
        }
        let tw = self.current_tab();
        tw.dual_mode.set(on);
        tw.panes[1].views.stack.set_visible(on);
        self.dual_bar.set_reveal_child(on);
        if on {
            if tw.panes[1].loc.borrow().is_empty() {
                let loc = tw.panes[0].loc.borrow().clone();
                self.load_location_into(&tw, 1, &loc);
            }
            let w = tw.paned.width();
            if w > 0 {
                tw.paned.set_position(w / 2);
            }
        } else {
            self.set_active_pane_in(&tw, 0);
        }
    }

    /// Kliknięcie nagłówka: nowa kolumna zaczyna od najbardziej przydatnego kierunku.
    fn sort_by(self: &Rc<Self>, key: SortKey, descending: bool) {
        let same = self.sort_for(&self.active_pane_loc()).0 == key;
        let descending = if same { descending } else { matches!(key, SortKey::Date | SortKey::Size) };
        self.set_sort(key, descending);
    }

    fn sort_for(&self, loc: &str) -> (SortKey, bool) {
        if Path::new(loc) == glib::home_dir() {
            return self.home_sort.get();
        }
        let c = self.cfg.borrow();
        (c.sort_key_enum(), c.sort_reverse)
    }

    fn set_sort(self: &Rc<Self>, key: SortKey, descending: bool) {
        if Path::new(&self.active_pane_loc()) == glib::home_dir() {
            self.home_sort.set((key, descending));
        } else {
            let mut c = self.cfg.borrow_mut();
            c.set_sort_key(key);
            c.sort_reverse = descending;
            settings::save(&c);
        }
        self.reload();
        self.update_sort_label();
    }

    fn update_sort_label(&self) {
        let current = self.sort_for(&self.active_pane_loc());
        let text = SORT_CHOICES
            .iter()
            .find(|(_, k, d)| (*k, *d) == current)
            .map(|(t, ..)| *t)
            .unwrap_or("Własne");
        self.sort_label.set_text(&format!("Sortuj: {text}"));
    }

    fn wire_controls(
        self: &Rc<Self>,
        back_btn: &gtk4::Button,
        fwd_btn: &gtk4::Button,
        btn_list: &gtk4::ToggleButton,
        btn_grid: &gtk4::ToggleButton,
        btn_cols: &gtk4::ToggleButton,
        btn_gal: &gtk4::ToggleButton,
        dual_btn: &gtk4::ToggleButton,
        hidden_btn: &gtk4::ToggleButton,
    ) {
        let aw_c = self.clone();
        back_btn.connect_clicked(move |_| aw_c.go_back());
        let aw_c = self.clone();
        fwd_btn.connect_clicked(move |_| aw_c.go_forward());

        for (btn, mode) in [
            (btn_list, ViewMode::List),
            (btn_grid, ViewMode::Grid),
            (btn_cols, ViewMode::Columns),
            (btn_gal, ViewMode::Gallery),
        ] {
            let aw_c = self.clone();
            btn.connect_toggled(move |b| {
                if b.is_active() {
                    aw_c.active_views().set_mode(mode);
                    let mut c = aw_c.cfg.borrow_mut();
                    c.view_mode = mode.as_str().to_string();
                    settings::save(&c);
                }
            });
        }

        let aw_c = self.clone();
        dual_btn.connect_toggled(move |b| aw_c.toggle_dual(b.is_active()));

        let aw_c = self.clone();
        hidden_btn.connect_toggled(move |b| {
            let active = b.is_active();
            {
                let mut c = aw_c.cfg.borrow_mut();
                c.show_hidden = active;
                settings::save(&c);
            }
            aw_c.reload();
        });

        let aw_c = self.clone();
        self.search_entry.connect_search_changed(move |_| aw_c.apply_filter());
        let aw_c = self.clone();
        self.search_entry.connect_stop_search(move |e| {
            e.set_text("");
            aw_c.active_views().list_view.grab_focus();
        });

        let keys = gtk4::EventControllerKey::builder()
            .propagation_phase(gtk4::PropagationPhase::Capture)
            .build();
        let aw_k = self.clone();
        let bl = btn_list.clone();
        let bg = btn_grid.clone();
        let bc = btn_cols.clone();
        let bga = btn_gal.clone();
        let db = dual_btn.clone();
        let pb = self.preview_btn.clone();
        let hb = hidden_btn.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let alt = state.contains(gdk::ModifierType::ALT_MASK);
            let shift = state.contains(gdk::ModifierType::SHIFT_MASK);

            if ctrl && (key == gdk::Key::l || key == gdk::Key::L) {
                aw_k.begin_path_edit();
                return glib::Propagation::Stop;
            }
            let path_entry_focused = aw_k.top_path_stack.visible_child_name().as_deref()
                == Some("entry")
                && (aw_k.top_path_entry.has_focus()
                    || gtk4::prelude::GtkWindowExt::focus(&aw_k.win)
                        .is_some_and(|w| w.is_ancestor(&aw_k.top_path_entry)));
            if path_entry_focused {
                if key == gdk::Key::Escape {
                    aw_k.end_path_edit();
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }

            let searching = gtk4::prelude::GtkWindowExt::focus(&aw_k.win)
                .is_some_and(|w| w.is_ancestor(&aw_k.search_entry) || w == *aw_k.search_entry.upcast_ref::<gtk4::Widget>());
            // W polu szukania klawisze edycji należą do tekstu, nie do plików.
            if searching && (ctrl && matches!(key.to_lower(), gdk::Key::c | gdk::Key::x | gdk::Key::v | gdk::Key::z | gdk::Key::a) || matches!(key, gdk::Key::Delete | gdk::Key::BackSpace | gdk::Key::space)) {
                return glib::Propagation::Proceed;
            }
            if !ctrl && !alt && !shift && key == gdk::Key::space {
                aw_k.toggle_quicklook();
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::t || key == gdk::Key::T) {
                let loc = aw_k.active_pane_loc();
                aw_k.new_tab(&loc);
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::w || key == gdk::Key::W) {
                if aw_k.tab_view.n_pages() > 1 {
                    if let Some(p) = aw_k.tab_view.selected_page() {
                        aw_k.tab_view.close_page(&p);
                    }
                }
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::F3 {
                db.set_active(!db.is_active());
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::F4 {
                pb.set_active(!pb.is_active());
                return glib::Propagation::Stop;
            }
            if ctrl && key == gdk::Key::Tab {
                let tw = aw_k.current_tab();
                if tw.dual_mode.get() {
                    aw_k.set_active_pane_in(&tw, 1 - tw.active_idx.get());
                    return glib::Propagation::Stop;
                }
            }
            if key == gdk::Key::F6 {
                let tw = aw_k.current_tab();
                if tw.dual_mode.get() {
                    aw_k.transfer_to_other_pane(shift);
                    return glib::Propagation::Stop;
                }
            }
            if ctrl && key == gdk::Key::_1 {
                bl.set_active(true);
                return glib::Propagation::Stop;
            }
            if ctrl && key == gdk::Key::_2 {
                bg.set_active(true);
                return glib::Propagation::Stop;
            }
            if ctrl && key == gdk::Key::_3 {
                bc.set_active(true);
                return glib::Propagation::Stop;
            }
            if ctrl && key == gdk::Key::_4 {
                bga.set_active(true);
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::h || key == gdk::Key::H) {
                hb.set_active(!hb.is_active());
                return glib::Propagation::Stop;
            }
            if ctrl && shift && (key == gdk::Key::f || key == gdk::Key::F) {
                aw_k.open_deep_search();
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::f || key == gdk::Key::F) {
                aw_k.search_entry.grab_focus();
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::c || key == gdk::Key::C) && !shift {
                aw_k.clip_copy(false);
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::x || key == gdk::Key::X) {
                aw_k.clip_copy(true);
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::v || key == gdk::Key::V) {
                aw_k.clip_paste();
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::z || key == gdk::Key::Z) {
                if shift {
                    aw_k.redo_last();
                } else {
                    aw_k.undo_last();
                }
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::d || key == gdk::Key::D) {
                aw_k.toggle_current_bookmark();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::F1 || (ctrl && (key == gdk::Key::question || (key == gdk::Key::slash && shift))) {
                dialogs::show_shortcuts_dialog(&aw_k.win);
                return glib::Propagation::Stop;
            }
            if ctrl && shift && (key == gdk::Key::n || key == gdk::Key::N) {
                aw_k.prompt_new_folder();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Delete || key == gdk::Key::KP_Delete {
                if shift {
                    aw_k.delete_selected_permanent();
                } else {
                    aw_k.trash_selected();
                }
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::F2 {
                aw_k.prompt_rename();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::F5 {
                aw_k.reload();
                return glib::Propagation::Stop;
            }
            if alt && key == gdk::Key::Left {
                aw_k.go_back();
                return glib::Propagation::Stop;
            }
            if alt && key == gdk::Key::Right {
                aw_k.go_forward();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.win.add_controller(keys);

        let zoom_scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        zoom_scroll.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let aw_z = self.clone();
        zoom_scroll.connect_scroll(move |ctrl, _dx, dy| {
            if ctrl.current_event_state().contains(gdk::ModifierType::ALT_MASK) && dy != 0.0 {
                let delta = if dy < 0.0 { 10 } else { -10 };
                let pct = crate::ui::views::adjust_zoom(delta);
                aw_z.reload();
                aw_z.toast(&format!("Powiększenie: {pct}%"));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.win.add_controller(zoom_scroll);
    }

    fn setup_actions(self: &Rc<Self>) {
        let add = |name: &str, param: Option<&glib::VariantTy>, cb: Box<dyn Fn(Option<&glib::Variant>)>| {
            let act = gio::SimpleAction::new(name, param);
            act.connect_activate(move |_, v| cb(v));
            self.win.add_action(&act);
        };

        let aw = self.clone();
        add("new-tab", None, Box::new(move |_| {
            let loc = aw.active_pane_loc();
            aw.new_tab(&loc);
        }));

        let aw = self.clone();
        add("duplicate-tab", None, Box::new(move |_| {
            let loc = aw.active_pane_loc();
            aw.new_tab(&loc);
        }));

        let aw = self.clone();
        add("close-tab", None, Box::new(move |_| {
            if aw.tab_view.n_pages() > 1 {
                if let Some(p) = aw.tab_view.selected_page() {
                    aw.tab_view.close_page(&p);
                }
            }
        }));

        let aw = self.clone();
        add("open", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                aw.activate_entry(&e);
            }
        }));

        let aw = self.clone();
        add("run-jar", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                if tools::is_jar(&e.path) {
                    if let Err(err) = tools::run_jar(&e.path) {
                        aw.toast(&format!("Błąd Java: {err}"));
                    } else {
                        aw.toast(&format!("Uruchomiono {}", e.name));
                    }
                }
            }
        }));

        let aw = self.clone();
        add("open-with", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                if !e.is_dir {
                    dialogs::show_open_with_dialog(&aw.win, &e);
                }
            }
        }));

        let aw = self.clone();
        add("bookmark-toggle", None, Box::new(move |_| {
            aw.toggle_selected_or_current_bookmark();
        }));

        let aw = self.clone();
        add("shortcuts", None, Box::new(move |_| {
            dialogs::show_shortcuts_dialog(&aw.win);
        }));

        let aw = self.clone();
        add("open-new-tab", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().find(|e| e.is_dir) {
                aw.new_tab(&e.path.to_string_lossy());
            }
        }));

        let aw = self.clone();
        add("crystal-terminal", None, Box::new(move |_| {
            let target = aw
                .active_views()
                .selected_entries()
                .into_iter()
                .find(|e| e.is_dir)
                .map(|e| e.path)
                .unwrap_or_else(|| PathBuf::from(aw.active_pane_loc()));
            if !crystalde::open_in_terminal(&target) {
                aw.toast("Nie znaleziono crystal-term ani kitty");
            }
        }));

        let aw = self.clone();
        add("set-wallpaper", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                if !e.is_dir && crystalde::is_wallpaper_image(&e.path) {
                    if crystalde::set_wallpaper(&e.path, None) {
                        aw.toast("Tapeta CrystalDE została ustawiona");
                    } else {
                        aw.toast("Nie udało się zapisać konfiguracji tapety");
                    }
                }
            }
        }));

        let aw = self.clone();
        add("image-tools", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                if !e.is_dir && thumbs::is_image_mime(&e.content_type) {
                    let aw_c = aw.clone();
                    dialogs::show_image_tools_dialog(&aw.win, &e.path, move || aw_c.reload());
                }
            }
        }));

        let aw = self.clone();
        add("open-editor", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                if !e.is_dir && !crystalde::open_in_editor(&e.path) {
                    aw.toast("Nie znaleziono edytora tekstu");
                }
            }
        }));

        let aw = self.clone();
        add("copy-path", None, Box::new(move |_| {
            let paths: Vec<String> = aw
                .active_views()
                .selected_entries()
                .into_iter()
                .map(|e| e.path.to_string_lossy().to_string())
                .collect();
            let text = if paths.is_empty() {
                aw.active_pane_loc()
            } else {
                paths.join("\n")
            };
            if let Some(d) = gdk::Display::default() {
                d.clipboard().set_text(&text);
                aw.toast("Skopiowano ścieżkę");
            }
        }));

        let aw = self.clone();
        add("cut", None, Box::new(move |_| aw.clip_copy(true)));
        let aw = self.clone();
        add("copy", None, Box::new(move |_| aw.clip_copy(false)));
        let aw = self.clone();
        add("paste", None, Box::new(move |_| aw.clip_paste()));
        let aw = self.clone();
        add("copy-to-other", None, Box::new(move |_| aw.transfer_to_other_pane(false)));
        let aw = self.clone();
        add("move-to-other", None, Box::new(move |_| aw.transfer_to_other_pane(true)));
        let aw = self.clone();
        add("rename", None, Box::new(move |_| aw.prompt_rename()));
        let aw = self.clone();
        add("trash", None, Box::new(move |_| aw.trash_selected()));
        let aw = self.clone();
        add("new-folder", None, Box::new(move |_| aw.prompt_new_folder()));
        let aw = self.clone();
        add("new-file", None, Box::new(move |_| aw.prompt_new_file()));
        let aw = self.clone();
        add("refresh", None, Box::new(move |_| aw.reload()));

        let aw = self.clone();
        add("checksum", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                if !e.is_dir {
                    dialogs::show_checksum_dialog(&aw.win, &e);
                }
            }
        }));

        let aw = self.clone();
        add("properties", None, Box::new(move |_| {
            let sel = aw.active_views().selected_entries();
            if sel.len() > 1 {
                dialogs::show_multi_properties_dialog(&aw.win, sel);
            } else if let Some(e) = sel
                .into_iter()
                .next()
                .or_else(|| scanner::entry_from_path(Path::new(&aw.active_pane_loc())))
            {
                dialogs::show_properties_dialog(&aw.win, &e);
            }
        }));

        let aw = self.clone();
        add("browse-archive", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                if tools::is_archive(&e.path) {
                    let aw_c = aw.clone();
                    dialogs::show_archive_dialog(&aw.win, &e.path, move || aw_c.reload());
                }
            }
        }));

        let aw = self.clone();
        add("extract-here", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                if tools::is_archive(&e.path) {
                    let dest = e.path.parent().unwrap_or(Path::new("/tmp")).to_path_buf();
                    let ap = e.path.clone();
                    let aw_c = aw.clone();
                    let parent = aw.win.clone().upcast::<gtk4::Widget>();
                    dialogs::extract_with_prompt(&parent, ap, dest, Vec::new(), None, std::rc::Rc::new(move || {
                        aw_c.reload();
                        aw_c.toast("Rozpakowano archiwum");
                    }));
                }
            }
        }));

        let aw = self.clone();
        add("compress", None, Box::new(move |_| {
            let srcs: Vec<PathBuf> = aw.active_views().selected_entries().into_iter().map(|e| e.path).collect();
            let dest = PathBuf::from(aw.active_pane_loc());
            if !srcs.is_empty() && dest.is_dir() {
                let aw_c = aw.clone();
                dialogs::show_compress_dialog(&aw.win, srcs, dest, move || aw_c.reload());
            }
        }));

        let aw = self.clone();
        add("pdf-tools", None, Box::new(move |_| {
            let pdfs: Vec<PathBuf> = aw
                .active_views()
                .selected_entries()
                .into_iter()
                .filter(|e| tools::is_pdf(&e.path))
                .map(|e| e.path)
                .collect();
            if !pdfs.is_empty() {
                let aw_c = aw.clone();
                dialogs::show_pdf_dialog(&aw.win, pdfs, move || aw_c.reload());
            }
        }));

        let aw = self.clone();
        add("audio-tags", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                if tools::is_audio(&e.path) {
                    dialogs::show_audio_tags_dialog(&aw.win, &e.path);
                }
            }
        }));

        let aw = self.clone();
        add("video-convert", None, Box::new(move |_| {
            if let Some(e) = aw.active_views().selected_entries().into_iter().next() {
                let aw_c = aw.clone();
                dialogs::show_video_convert_dialog(&aw.win, &e.path, move |_| aw_c.reload());
            }
        }));

        let aw = self.clone();
        add(
            "file-tag",
            Some(glib::VariantTy::STRING),
            Box::new(move |v| {
                let Some(key) = v.and_then(|x| x.str()) else { return };
                let paths: Vec<PathBuf> = aw.active_views().selected_entries().into_iter().map(|e| e.path).collect();
                if !paths.is_empty() {
                    tags::toggle_tag(&paths, key);
                    aw.reload();
                }
            }),
        );

        let aw = self.clone();
        add("file-tag-clear", None, Box::new(move |_| {
            let paths: Vec<PathBuf> = aw.active_views().selected_entries().into_iter().map(|e| e.path).collect();
            if !paths.is_empty() {
                tags::clear_tags(&paths);
                aw.reload();
            }
        }));

        let aw = self.clone();
        add(
            "folder-color",
            Some(glib::VariantTy::STRING),
            Box::new(move |v| {
                let Some(color) = v.and_then(|x| x.str()) else { return };
                let paths: Vec<PathBuf> = aw
                    .active_views()
                    .selected_entries()
                    .into_iter()
                    .filter(|e| e.is_dir)
                    .map(|e| e.path)
                    .collect();
                if !paths.is_empty() {
                    if color == "default" {
                        folder_colors::set_color(&paths, None);
                        tags::clear_tags(&paths);
                    } else {
                        folder_colors::set_color(&paths, Some(color));
                        tags::clear_tags(&paths);
                        let tag_key = match color {
                            "grey" => "gray",
                            "black" => "gray",
                            other => other,
                        };
                        tags::toggle_tag(&paths, tag_key);
                    }
                    aw.reload();
                }
            }),
        );
    }

    pub fn toast(&self, msg: &str) {
        self.toast_overlay.add_toast(adw::Toast::new(msg));
    }

    pub fn navigate_and_select(
        self: &Rc<Self>,
        parent_uri: &str,
        item_paths: Vec<PathBuf>,
        open_properties: bool,
    ) {
        self.navigate(parent_uri, true);
        let aw_c = self.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(180), move || {
            let matched = aw_c.active_views().select_paths(&item_paths);
            if open_properties {
                if matched.len() > 1 {
                    dialogs::show_multi_properties_dialog(&aw_c.win, matched);
                } else if let Some(entry) = matched
                    .into_iter()
                    .next()
                    .or_else(|| item_paths.first().and_then(|p| scanner::entry_from_path(p)))
                {
                    dialogs::show_properties_dialog(&aw_c.win, &entry);
                }
            }
        });
    }

    pub fn navigate(self: &Rc<Self>, loc: &str, push_history: bool) {
        let tw = self.current_tab();
        let idx = tw.active_idx.get();
        let loc_str = if loc == "~" {
            env::var("HOME").unwrap_or_else(|_| "/".to_string())
        } else {
            loc.to_string()
        };
        if push_history {
            let cur = tw.panes[idx].loc.borrow().clone();
            if !cur.is_empty() && cur != loc_str {
                tw.panes[idx].back_stack.borrow_mut().push(cur);
                tw.panes[idx].forward_stack.borrow_mut().clear();
            }
        }
        self.reset_filters();
        *tw.panes[idx].loc.borrow_mut() = loc_str.clone();
        self.sidebar.select_target(&loc_str);
        self.load_location_into(&tw, idx, &loc_str);
    }

    pub fn reload(self: &Rc<Self>) {
        let tw = self.current_tab();
        let idx = tw.active_idx.get();
        let loc = tw.panes[idx].loc.borrow().clone();
        if !loc.is_empty() {
            self.load_location_into(&tw, idx, &loc);
        }
        if tw.dual_mode.get() {
            let oidx = 1 - idx;
            let oloc = tw.panes[oidx].loc.borrow().clone();
            if !oloc.is_empty() {
                self.load_location_into(&tw, oidx, &oloc);
            }
        }
    }

    fn load_location_into(self: &Rc<Self>, tw: &Rc<TabWorkspace>, idx: usize, loc: &str) {
        *tw.panes[idx].loc.borrow_mut() = loc.to_string();
        let show_hidden = self.cfg.borrow().show_hidden;
        let (sort_key, sort_rev) = self.sort_for(loc);
        tw.panes[idx].views.set_sort_settings(show_hidden, sort_key, sort_rev);

        let tab_title: String;
        if loc == apps::LOCATION {
            tab_title = "Aplikacje".to_string();
            tw.panes[idx].all_entries.borrow_mut().clear();
            let aw = Rc::downgrade(self);
            let page = apps_page::build(Rc::new(move |paths| {
                if let Some(aw) = aw.upgrade() {
                    aw.install_apps(paths);
                }
            }));
            tw.panes[idx].views.show_apps(&page);
            self.watch_apps(tw, idx);
        } else if let Some(tag_key) = loc.strip_prefix("tag://") {
            let label = tags::tag_info(tag_key).map(|(l, _)| l).unwrap_or(tag_key);
            tab_title = format!("Tag: {label}");
            let mut combined = tags::paths_with_tag(tag_key);
            for fp in folder_colors::paths_with_color(tag_key) {
                if !combined.contains(&fp) {
                    combined.push(fp);
                }
            }
            let entries: Vec<FileEntry> = combined
                .iter()
                .filter_map(|p| scanner::entry_from_path(p))
                .collect();
            *tw.panes[idx].all_entries.borrow_mut() = entries.clone();
            tw.panes[idx].views.set_entries(Path::new("/"), entries);
        } else if loc == "trash:///" {
            tab_title = "Kosz".to_string();
            let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
            let trash_files = home.join(".local/share/Trash/files");
            let loc_s = loc.to_string();
            let aw_load = self.clone();
            let tw_load = tw.clone();
            glib::MainContext::default().spawn_local(async move {
                let tf_bg = trash_files.clone();
                let Ok(entries) = gio::spawn_blocking(move || {
                    scanner::scan_dir(&tf_bg, true, sort_key, sort_rev).unwrap_or_default()
                })
                .await
                else {
                    return;
                };
                if tw_load.panes[idx].loc.borrow().as_str() != loc_s {
                    return;
                }
                *tw_load.panes[idx].all_entries.borrow_mut() = entries.clone();
                tw_load.panes[idx].views.set_entries(&trash_files, entries);
                if idx == tw_load.active_idx.get() && tw_load.page == aw_load.current_tab().page {
                    aw_load.update_status(&loc_s);
                }
            });
        } else if loc.contains("://") {
            tab_title = loc.to_string();
            let loc_s = loc.to_string();
            let loc_bg = loc.to_string();
            let aw_load = self.clone();
            let tw_load = tw.clone();
            glib::MainContext::default().spawn_local(async move {
                let Ok(res) = gio::spawn_blocking(move || {
                    scanner::scan_gio_uri(&loc_bg, show_hidden, sort_key, sort_rev)
                })
                .await
                else {
                    return;
                };
                if tw_load.panes[idx].loc.borrow().as_str() != loc_s {
                    return;
                }
                let entries = match res {
                    Ok(e) => e,
                    Err(err) => {
                        aw_load.toast(&format!("Błąd sieci: {err}"));
                        Vec::new()
                    }
                };
                *tw_load.panes[idx].all_entries.borrow_mut() = entries.clone();
                tw_load.panes[idx].views.set_entries(Path::new(&loc_s), entries);
                if idx == tw_load.active_idx.get() && tw_load.page == aw_load.current_tab().page {
                    aw_load.update_status(&loc_s);
                }
            });
        } else {
            let dir = Path::new(loc);
            tab_title = dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(loc)
                .to_string();

            let dir_bg = dir.to_path_buf();
            let loc_s = loc.to_string();
            let aw_load = self.clone();
            let tw_load = tw.clone();
            glib::MainContext::default().spawn_local(async move {
                let Ok(entries) = gio::spawn_blocking(move || {
                    scanner::scan_dir(&dir_bg, show_hidden, sort_key, sort_rev).unwrap_or_default()
                })
                .await
                else {
                    return;
                };
                if tw_load.panes[idx].loc.borrow().as_str() != loc_s {
                    return;
                }
                *tw_load.panes[idx].all_entries.borrow_mut() = entries.clone();
                if idx == tw_load.active_idx.get() && tw_load.page == aw_load.current_tab().page && aw_load.filtering() {
                    aw_load.apply_filter();
                    return;
                }
                tw_load.panes[idx].views.set_entries(Path::new(&loc_s), entries);
                if idx == tw_load.active_idx.get() && tw_load.page == aw_load.current_tab().page {
                    aw_load.update_status(&loc_s);
                }
            });

            *tw.panes[idx].monitor.borrow_mut() = None;
            if let Ok(mon) = gio::File::for_path(dir)
                .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            {
                let aw_m = Rc::downgrade(self);
                let pending = Rc::new(Cell::new(false));
                mon.connect_changed(move |_, _, _, _| {
                    if pending.get() {
                        return;
                    }
                    pending.set(true);
                    let aw_c = aw_m.clone();
                    let p_c = pending.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                        p_c.set(false);
                        if let Some(aw) = aw_c.upgrade() {
                            aw.reload();
                        }
                    });
                });
                *tw.panes[idx].monitor.borrow_mut() = Some(mon);
            }
        }

        if idx == tw.active_idx.get() {
            tw.page.set_title(&tab_title);
            if tw.page == self.current_tab().page {
                self.win.set_title(Some(&format!("{tab_title} — {APP_NAME}")));
                self.update_path_bars(loc);
                self.update_status(loc);
                self.update_sort_label();
            }
        }
    }

    /// Filtr typu i szukany tekst: najpierw ten folder, potem dochodzą wyniki z podfolderów.
    fn apply_filter(self: &Rc<Self>) {
        let query = self.search_entry.text().to_lowercase();
        let kind = self.kind_filter.selected();
        let tw = self.current_tab();
        let idx = tw.active_idx.get();
        let pane = &tw.panes[idx];
        let loc = pane.loc.borrow().clone();
        let dir = PathBuf::from(&loc);
        let found: Vec<FileEntry> = pane
            .all_entries
            .borrow()
            .iter()
            .filter(|e| e.name_lower.contains(&query) && kind_matches(kind, e))
            .cloned()
            .collect();
        pane.views.set_entries(&dir, found.clone());
        self.update_status(&loc);

        let seq = self.search_seq.get().wrapping_add(1);
        self.search_seq.set(seq);
        if query.chars().count() < 2 || !dir.is_dir() {
            return;
        }
        let (key, reverse) = self.sort_for(&loc);
        let aw = self.clone();
        let tw = tw.clone();
        glib::MainContext::default().spawn_local(async move {
            let (root, q) = (dir.clone(), query.clone());
            let Ok(paths) = gio::spawn_blocking(move || {
                let hits = std::cell::RefCell::new(Vec::new());
                tools::deep_search_streaming(&root, &q, false, |batch| hits.borrow_mut().extend(batch));
                hits.into_inner()
                    .into_iter()
                    .filter(|p: &PathBuf| p.parent() != Some(root.as_path()))
                    .filter_map(|p| scanner::entry_from_path(&p))
                    .collect::<Vec<_>>()
            })
            .await
            else {
                return;
            };
            let pane = &tw.panes[idx];
            if aw.search_seq.get() != seq || *pane.loc.borrow() != loc {
                return;
            }
            let mut all = found;
            all.extend(paths.into_iter().filter(|e| kind_matches(kind, e)));
            scanner::sort_entries(&mut all, key, reverse);
            pane.views.set_entries(&dir, all);
            aw.update_status(&loc);
        });
    }

    /// Po wejściu w inny folder filtry wracają do stanu wyjściowego.
    fn reset_filters(&self) {
        self.search_seq.set(self.search_seq.get().wrapping_add(1));
        self.search_entry.set_text("");
        self.kind_filter.select(0);
    }

    fn filtering(&self) -> bool {
        !self.search_entry.text().is_empty() || self.kind_filter.selected() != 0
    }

    fn open_deep_search(self: &Rc<Self>) {
        let dir = PathBuf::from(self.active_pane_loc());
        if !dir.is_dir() {
            return;
        }
        let aw_c = self.clone();
        dialogs::show_deep_search_dialog(&self.win, dir, move |path| {
            if path.is_dir() {
                aw_c.navigate(&path.to_string_lossy(), true);
            } else if let Some(parent) = path.parent() {
                aw_c.navigate(&parent.to_string_lossy(), true);
            }
        });
    }

    fn go_back(self: &Rc<Self>) {
        let tw = self.current_tab();
        let idx = tw.active_idx.get();
        let Some(prev) = tw.panes[idx].back_stack.borrow_mut().pop() else { return };
        let cur = tw.panes[idx].loc.borrow().clone();
        if !cur.is_empty() {
            tw.panes[idx].forward_stack.borrow_mut().push(cur);
        }
        self.navigate(&prev, false);
    }

    fn go_forward(self: &Rc<Self>) {
        let tw = self.current_tab();
        let idx = tw.active_idx.get();
        let Some(next) = tw.panes[idx].forward_stack.borrow_mut().pop() else { return };
        let cur = tw.panes[idx].loc.borrow().clone();
        if !cur.is_empty() {
            tw.panes[idx].back_stack.borrow_mut().push(cur);
        }
        self.navigate(&next, false);
    }

    /// Lista programów odświeża się, gdy coś dojdzie albo zniknie z menu.
    fn watch_apps(self: &Rc<Self>, tw: &Rc<TabWorkspace>, idx: usize) {
        *tw.panes[idx].monitor.borrow_mut() = None;
        let dir = glib::user_data_dir().join("applications");
        let Ok(monitor) = gio::File::for_path(dir).monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) else {
            return;
        };
        let aw = Rc::downgrade(self);
        let pending = Rc::new(Cell::new(false));
        monitor.connect_changed(move |_, _, _, _| {
            if pending.replace(true) {
                return;
            }
            let (aw, pending) = (aw.clone(), pending.clone());
            glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || {
                pending.set(false);
                if let Some(aw) = aw.upgrade() {
                    aw.reload();
                }
            });
        });
        *tw.panes[idx].monitor.borrow_mut() = Some(monitor);
    }

    /// AppImage instaluje się od razu (przeciągnięcie jest zgodą); resztę pokazuje Amethyst.
    fn install_apps(self: &Rc<Self>, paths: Vec<PathBuf>) {
        for path in paths {
            if !apps::is_package(&path) {
                self.toast("Do Aplikacji można przeciągnąć tylko program");
                continue;
            }
            if !apps::is_appimage(&path) {
                match std::process::Command::new("amethyst").arg(&path).spawn() {
                    Ok(mut child) => {
                        std::thread::spawn(move || child.wait());
                    }
                    Err(e) => self.toast(&format!("Nie można otworzyć Amethyst: {e}")),
                }
                continue;
            }
            self.toast("Instaluję…");
            let aw = Rc::downgrade(self);
            glib::MainContext::default().spawn_local(async move {
                let result = gio::spawn_blocking(move || apps::install(&path)).await;
                let Some(aw) = aw.upgrade() else { return };
                match result {
                    Ok(Ok(name)) => aw.toast(&format!("{name} jest w Aplikacjach")),
                    Ok(Err(e)) => aw.toast(&format!("Nie udało się zainstalować: {e}")),
                    Err(_) => aw.toast("Nie udało się zainstalować"),
                }
                aw.reload();
            });
        }
    }

    fn activate_entry(self: &Rc<Self>, entry: &FileEntry) {
        if entry.is_dir {
            self.navigate(&entry.path.to_string_lossy(), true);
        } else if apps::is_installed(&entry.path) {
            if let Err(e) = apps::run(&entry.path) {
                self.toast(&format!("Nie udało się uruchomić: {e}"));
            }
        } else if tools::is_jar(&entry.path) {
            if let Err(err) = tools::run_jar(&entry.path) {
                self.toast(&format!("Błąd Java: {err}"));
            } else {
                self.toast(&format!("Uruchomiono {}", entry.name));
            }
        } else if tools::is_archive(&entry.path) {
            let aw_c = self.clone();
            dialogs::show_archive_dialog(&self.win, &entry.path, move || aw_c.reload());
        } else {
            let uri = gio::File::for_path(&entry.path).uri();
            let context = gdk::Display::default().map(|d| d.app_launch_context());
            if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, context.as_ref()) {
                self.toast(&format!("Nie można otworzyć: {e}"));
            }
        }
    }

    fn on_selection_changed(self: &Rc<Self>) {
        let loc = self.active_pane_loc();
        self.update_status(&loc);
        let selected = self.active_views().selected_entries();
        let count = selected.len();
        if count >= 2 {
            let bytes: u64 = selected.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
            self.batch_lbl
                .set_text(&format!("Zaznaczone: {count} · {}", scanner::human_size(bytes)));
            self.batch_rev.set_reveal_child(true);
        } else {
            self.batch_rev.set_reveal_child(false);
        }
        let first = selected.into_iter().next();
        if self.preview_btn.is_active() {
            self.preview_pane.show_entry(first.as_ref());
        }
        if let Some(ql) = self.quicklook.borrow().as_ref() {
            if ql.win.is_visible() {
                if let Some(e) = first {
                    ql.show_entry(&e);
                }
            }
        }
    }

    fn toggle_quicklook(self: &Rc<Self>) {
        let Some(first) = self.active_views().selected_entries().into_iter().next() else { return };
        let mut ql_slot = self.quicklook.borrow_mut();
        if ql_slot.is_none() {
            let aw_open = self.clone();
            let aw_step = self.clone();
            *ql_slot = Some(QuickLook::new(
                &self.win,
                move |e| aw_open.activate_entry(e),
                move |delta| aw_step.active_views().step_selection(delta),
            ));
        }
        if let Some(ql) = ql_slot.as_ref() {
            if ql.win.is_visible() {
                ql.win.set_visible(false);
            } else {
                ql.show_entry(&first);
                ql.win.present();
            }
        }
    }

    fn attach_path_drop(self: &Rc<Self>, btn: &gtk4::Button, dest_path: &str) {
        let dest = PathBuf::from(dest_path);
        if !dest.is_dir() {
            return;
        }
        let drop = gtk4::DropTarget::new(
            gdk::FileList::static_type(),
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        let btn_c = btn.clone();
        drop.connect_enter(move |_, _, _| {
            btn_c.add_css_class("drop-row");
            gdk::DragAction::MOVE
        });
        let btn_c = btn.clone();
        drop.connect_leave(move |_| {
            btn_c.remove_css_class("drop-row");
        });
        let btn_c = btn.clone();
        let aw_c = self.clone();
        drop.connect_drop(move |t, val, _, _| {
            btn_c.remove_css_class("drop-row");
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
            aw_c.run_transfer(paths, dest.clone(), is_move);
            true
        });
        btn.add_controller(drop);
    }

    fn copy_current_location(&self) {
        let loc = self.active_pane_loc();
        if let Some(d) = gdk::Display::default() {
            d.clipboard().set_text(&loc);
            self.toast("Skopiowano ścieżkę");
        }
    }

    fn begin_path_edit(&self) {
        let loc = self.active_pane_loc();
        self.top_path_entry.set_text(&loc);
        self.top_path_stack.set_visible_child_name("entry");
        self.top_path_entry.grab_focus();
        self.top_path_entry.select_region(0, -1);
    }

    fn end_path_edit(&self) {
        self.top_path_stack.set_visible_child_name("crumbs");
    }

    fn commit_path_edit(self: &Rc<Self>, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.end_path_edit();
            return;
        }
        let target = if trimmed == "~" {
            env::var("HOME").unwrap_or_else(|_| "/".to_string())
        } else if let Some(rest) = trimmed.strip_prefix("~/") {
            let home = env::var("HOME").unwrap_or_else(|_| "/".to_string());
            PathBuf::from(home).join(rest).to_string_lossy().to_string()
        } else {
            trimmed.to_string()
        };
        if target.contains("://") {
            self.end_path_edit();
            self.navigate(&target, true);
            return;
        }
        let p = Path::new(&target);
        if p.is_dir() {
            self.end_path_edit();
            self.navigate(&target, true);
        } else if p.is_file() {
            if let Some(parent) = p.parent() {
                let ps = parent.to_string_lossy().to_string();
                self.end_path_edit();
                self.navigate(&ps, true);
            } else {
                self.toast("Ścieżka nie istnieje");
            }
        } else {
            self.toast("Ścieżka nie istnieje");
        }
    }

    fn update_path_bars(self: &Rc<Self>, loc: &str) {
        while let Some(c) = self.top_path_box.first_child() {
            self.top_path_box.remove(&c);
        }

        if loc.starts_with("tag://") || loc == "trash:///" || loc.contains("://") {
            let title = if loc == apps::LOCATION {
                "Aplikacje".to_string()
            } else if loc == "trash:///" {
                "Kosz".to_string()
            } else if let Some(k) = loc.strip_prefix("tag://") {
                format!("Tag: {}", tags::tag_info(k).map(|(l, _)| l).unwrap_or(k))
            } else {
                loc.to_string()
            };
            self.top_path_box.append(
                &gtk4::Label::builder()
                    .label(&title)
                    .margin_start(8)
                    .css_classes(["heading"])
                    .build(),
            );
            return;
        }

        let home = env::var("HOME").unwrap_or_default();
        let mut segments: Vec<(String, String)> = Vec::new();
        let cur_path = PathBuf::from(loc);
        if !home.is_empty() && cur_path.starts_with(&home) {
            let home_p = PathBuf::from(&home);
            let hname = home_p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Home")
                .to_string();
            segments.push((home.clone(), hname));
            if let Ok(rel) = cur_path.strip_prefix(&home_p) {
                let mut acc = home_p;
                for comp in rel.components() {
                    acc = acc.join(comp);
                    segments.push((
                        acc.to_string_lossy().to_string(),
                        comp.as_os_str().to_string_lossy().to_string(),
                    ));
                }
            }
        } else {
            segments.push(("/".to_string(), "/".to_string()));
            let mut acc = PathBuf::from("/");
            for comp in cur_path.components() {
                if comp == std::path::Component::RootDir {
                    continue;
                }
                acc = acc.join(comp);
                segments.push((
                    acc.to_string_lossy().to_string(),
                    comp.as_os_str().to_string_lossy().to_string(),
                ));
            }
        }

        let start = segments.len().saturating_sub(6);
        let tail = &segments[start..];

        for (idx, (target, label)) in tail.iter().enumerate() {
            if idx > 0 {
                self.top_path_box
                    .append(&gtk4::Label::builder().label("/").css_classes(["path-sep"]).build());
            }

            let is_last = idx + 1 == tail.len();
            let top_btn = gtk4::Button::builder()
                .label(label)
                .css_classes(if is_last {
                    vec!["flat", "path-button", "current"]
                } else {
                    vec!["flat", "path-button"]
                })
                .build();
            let aw_t = self.clone();
            let tgt = target.clone();
            top_btn.connect_clicked(move |_| aw_t.navigate(&tgt, true));
            self.attach_path_drop(&top_btn, target);
            self.top_path_box.append(&top_btn);

        }
    }

    fn update_status(&self, loc: &str) {
        if loc == apps::LOCATION {
            self.bottom_status.set_text("");
            return;
        }
        let views = self.active_views();
        let total = views.store.n_items();
        let sel_n = views.selected_entries().len();
        let mut parts = vec![if total == 1 {
            "1 elem.".to_string()
        } else {
            format!("{total} elem.")
        }];
        if sel_n > 0 {
            parts.push(format!("zaznaczono: {sel_n}"));
        }
        let dir = Path::new(loc);
        if dir.is_dir() {
            if let Some(free) = fileops::free_space(dir) {
                parts.push(format!("wolne: {}", scanner::human_size(free)));
            }
        }
        self.bottom_status.set_text(&parts.join("  ·  "));
    }

    fn show_context_menu(self: &Rc<Self>, x: f64, y: f64, on_item: bool) {
        let pop = gtk4::Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .css_classes(["lfiles-ctx-pop"])
            .build();
        pop.set_parent(&self.active_views().stack);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));

        let root_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .width_request(290)
            .build();

        let make_btn = |icon: &str, label: &str, action: &str, highlight: bool| -> gtk4::Button {
            let b = gtk4::Button::builder()
                .css_classes(if highlight {
                    vec!["flat", "ctx-row-btn", "ctx-highlight"]
                } else {
                    vec!["flat", "ctx-row-btn"]
                })
                .build();
            let hb = gtk4::Box::builder().spacing(10).build();
            hb.append(&gtk4::Image::builder().icon_name(icon).pixel_size(16).build());
            hb.append(
                &gtk4::Label::builder()
                    .label(label)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(pango::EllipsizeMode::End)
                    .build(),
            );
            b.set_child(Some(&hb));
            let pop_c = pop.clone();
            let act = action.to_string();
            let win_c = self.win.clone();
            b.connect_clicked(move |_| {
                pop_c.popdown();
                gtk4::gio::prelude::ActionGroupExt::activate_action(&win_c, &act.trim_start_matches("win."), None);
            });
            b
        };

        let sel = if on_item {
            self.active_views().selected_entries()
        } else {
            Vec::new()
        };
        let one = if sel.len() == 1 { sel.first() } else { None };

        if !sel.is_empty() {
            // 1. Highlighted file-specific actions at top!
            if let Some(entry) = one {
                if entry.is_dir {
                    root_box.append(&make_btn("folder-open-symbolic", "Otwórz", "win.open", true));
                    root_box.append(&make_btn("tab-new-symbolic", "Otwórz w nowej karcie", "win.open-new-tab", false));
                    root_box.append(&make_btn("utilities-terminal-symbolic", "Otwórz w terminalu (crystal-term)", "win.crystal-terminal", false));
                    root_box.append(&make_btn("bookmark-new-symbolic", "Dodaj / usuń zakładkę", "win.bookmark-toggle", false));
                } else if tools::is_jar(&entry.path) {
                    root_box.append(&make_btn("application-x-executable-symbolic", "Uruchom (.jar) w Java", "win.run-jar", true));
                } else if tools::is_archive(&entry.path) {
                    root_box.append(&make_btn("package-x-generic-symbolic", "Przeglądaj archiwum (7-Zip)…", "win.browse-archive", true));
                    root_box.append(&make_btn("folder-download-symbolic", "Wypakuj tutaj", "win.extract-here", true));
                } else if entry.content_type.starts_with("video/")
                    || matches!(
                        entry.path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str(),
                        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "flv" | "wmv" | "ts"
                    )
                {
                    root_box.append(&make_btn("media-playback-start-symbolic", "Odtwórz wideo", "win.open", true));
                    root_box.append(&make_btn(
                        "video-x-generic-symbolic",
                        "Konwertuj / Kompresuj wideo (GPU/CPU)…",
                        "win.video-convert",
                        true,
                    ));
                } else if tools::is_audio(&entry.path) {
                    root_box.append(&make_btn("media-playback-start-symbolic", "Odtwórz", "win.open", true));
                    root_box.append(&make_btn("audio-x-generic-symbolic", "Edytuj tagi audio…", "win.audio-tags", true));
                } else if tools::is_pdf(&entry.path) {
                    root_box.append(&make_btn("document-open-symbolic", "Otwórz PDF", "win.open", true));
                    root_box.append(&make_btn("application-pdf-symbolic", "Narzędzia PDF…", "win.pdf-tools", true));
                } else if thumbs::is_image_mime(&entry.content_type) {
                    root_box.append(&make_btn("image-x-generic-symbolic", "Otwórz obraz", "win.open", true));
                    if crystalde::is_wallpaper_image(&entry.path) {
                        root_box.append(&make_btn("preferences-desktop-wallpaper-symbolic", "Ustaw jako tapetę CrystalDE", "win.set-wallpaper", true));
                    }
                    root_box.append(&make_btn("applications-graphics-symbolic", "Narzędzia obrazu…", "win.image-tools", false));
                } else {
                    root_box.append(&make_btn("document-open-symbolic", "Otwórz", "win.open", true));
                    root_box.append(&make_btn("accessories-text-editor-symbolic", "Otwórz w edytorze", "win.open-editor", false));
                }
                if !entry.is_dir {
                    root_box.append(&make_btn("application-x-addon-symbolic", "Otwórz za pomocą…", "win.open-with", false));
                }
            } else if sel.iter().all(|e| tools::is_pdf(&e.path)) {
                root_box.append(&make_btn("application-pdf-symbolic", "Scal / Narzędzia PDF…", "win.pdf-tools", true));
            }

            root_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));

            // 2. Compact 2-column grid for standard operations (zero scrolling!)
            let grid = gtk4::Grid::builder()
                .column_spacing(4)
                .row_spacing(2)
                .column_homogeneous(true)
                .build();
            let items: Vec<(&str, &str, &str)> = vec![
                ("edit-cut-symbolic", "Wytnij", "win.cut"),
                ("edit-copy-symbolic", "Kopiuj", "win.copy"),
                ("edit-find-replace-symbolic", if sel.len() > 1 { "Zmień nazwy…" } else { "Zmień nazwę…" }, "win.rename"),
                ("user-trash-symbolic", "Do kosza", "win.trash"),
                ("edit-copy-symbolic", "Kopiuj ścieżkę", "win.copy-path"),
                ("package-x-generic-symbolic", "Kompresuj…", "win.compress"),
                ("emblem-ok-symbolic", "Sumy kontrolne…", "win.checksum"),
            ];
            for (i, (ic, lbl, act)) in items.into_iter().enumerate() {
                if act == "win.checksum" && (sel.len() > 1 || one.is_some_and(|e| e.is_dir)) {
                    continue;
                }
                grid.attach(&make_btn(ic, lbl, act, false), (i % 2) as i32, (i / 2) as i32, 1, 1);
            }
            root_box.append(&grid);

            if self.current_tab().dual_mode.get() {
                root_box.append(&make_btn("go-next-symbolic", "Kopiuj do drugiego panelu (F6)", "win.copy-to-other", false));
                root_box.append(&make_btn("go-jump-symbolic", "Przenieś do drugiego panelu (Shift+F6)", "win.move-to-other", false));
            }

            // 3. Unified Folder Color + Tag OR File Tags
            if sel.iter().all(|e| e.is_dir) {
                root_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
                let col_row = gtk4::Box::builder().spacing(4).margin_start(6).margin_end(6).build();
                col_row.append(&gtk4::Label::builder().label("Kolor / Tag:").css_classes(["dim-label", "caption"]).build());
                for (key, label, _) in folder_colors::FOLDER_COLORS {
                    let cb = gtk4::Button::builder()
                        .tooltip_text(label)
                        .css_classes(["flat", "ctx-color-dot"])
                        .build();
                    // Ikon folder-<kolor> brakuje w wielu motywach, więc rysujemy kropkę.
                    let hex = match key {
                        "grey" => "#8e8e93",
                        "black" => "#48484a",
                        other => tags::tag_info(other).map_or("#8e8e93", |(_, c)| c),
                    };
                    cb.set_child(Some(&color_dot(hex)));
                    let pop_c = pop.clone();
                    let win_c = self.win.clone();
                    let k = key.to_string();
                    cb.connect_clicked(move |_| {
                        pop_c.popdown();
                        gtk4::gio::prelude::ActionGroupExt::activate_action(&win_c, "folder-color", Some(&k.to_variant()));
                    });
                    col_row.append(&cb);
                }
                let def_b = gtk4::Button::builder()
                    .icon_name("edit-clear-symbolic")
                    .tooltip_text("Wyczyść kolor i tag")
                    .css_classes(["flat", "ctx-color-dot"])
                    .build();
                let pop_c = pop.clone();
                let win_c = self.win.clone();
                def_b.connect_clicked(move |_| {
                    pop_c.popdown();
                    gtk4::gio::prelude::ActionGroupExt::activate_action(&win_c, "folder-color", Some(&"default".to_variant()));
                });
                col_row.append(&def_b);
                root_box.append(&col_row);
            } else {
                // 4. Inline macOS Finder Tag dots (files)
                root_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
                let tag_row = gtk4::Box::builder().spacing(6).margin_start(6).margin_end(6).build();
                tag_row.append(&gtk4::Label::builder().label("Tagi:").css_classes(["dim-label", "caption"]).build());
                for (key, label, hex) in tags::TAGS {
                    let tb = gtk4::Button::builder()
                        .tooltip_text(label)
                        .css_classes(["flat", "ctx-color-dot"])
                        .build();
                    let dot = color_dot(hex);
                    tb.set_child(Some(&dot));
                    let pop_c = pop.clone();
                    let win_c = self.win.clone();
                    let k = key.to_string();
                    tb.connect_clicked(move |_| {
                        pop_c.popdown();
                        gtk4::gio::prelude::ActionGroupExt::activate_action(&win_c, "file-tag", Some(&k.to_variant()));
                    });
                    tag_row.append(&tb);
                }
                let clr_b = gtk4::Button::builder()
                    .icon_name("edit-clear-symbolic")
                    .tooltip_text("Wyczyść tagi")
                    .css_classes(["flat", "ctx-color-dot"])
                    .build();
                let pop_c = pop.clone();
                let win_c = self.win.clone();
                clr_b.connect_clicked(move |_| {
                    pop_c.popdown();
                    gtk4::gio::prelude::ActionGroupExt::activate_action(&win_c, "file-tag-clear", None);
                });
                tag_row.append(&clr_b);
                root_box.append(&tag_row);
            }
            root_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
            root_box.append(&make_btn("dialog-information-symbolic", "Właściwości…", "win.properties", false));
        } else {
            root_box.append(&make_btn("folder-new-symbolic", "Nowy folder…", "win.new-folder", true));
            root_box.append(&make_btn("document-new-symbolic", "Nowy plik…", "win.new-file", true));
            if self.clipboard.borrow().is_some() {
                root_box.append(&make_btn("edit-paste-symbolic", "Wklej", "win.paste", false));
            }
            root_box.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
            root_box.append(&make_btn("utilities-terminal-symbolic", "Otwórz w terminalu (crystal-term)", "win.crystal-terminal", false));
            root_box.append(&make_btn("bookmark-new-symbolic", "Dodaj/usuń zakładkę (Ctrl+D)", "win.bookmark-toggle", false));
            root_box.append(&make_btn("view-refresh-symbolic", "Odśwież (F5)", "win.refresh", false));
            root_box.append(&make_btn("dialog-information-symbolic", "Właściwości folderu…", "win.properties", false));
        }

        pop.set_child(Some(&root_box));
        pop.connect_closed(move |p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();

        let pop_anim = pop.clone();
        let target = adw::CallbackAnimationTarget::new(move |val| {
            pop_anim.set_opacity(val);
        });
        let anim = adw::TimedAnimation::new(&pop, 0.0, 1.0, 160, target);
        anim.set_easing(adw::Easing::EaseOutCubic);
        anim.play();
    }

    fn clip_copy(&self, is_cut: bool) {
        let paths: Vec<PathBuf> = self.active_views().selected_entries().into_iter().map(|e| e.path).collect();
        if paths.is_empty() {
            return;
        }
        *self.clipboard.borrow_mut() = Some(ClipboardState {
            paths: paths.clone(),
            is_cut,
        });
        if let Some(d) = gdk::Display::default() {
            let files: Vec<gio::File> = paths.iter().map(|p| gio::File::for_path(p)).collect();
            let fl = gdk::FileList::from_array(&files);
            let file_provider = gdk::ContentProvider::for_value(&fl.to_value());

            let prefix = if is_cut { "cut" } else { "copy" };
            let mut gnome_buf = String::from(prefix);
            for f in &files {
                gnome_buf.push('\n');
                gnome_buf.push_str(f.uri().as_str());
            }
            let gnome_bytes = glib::Bytes::from_owned(gnome_buf.into_bytes());
            let gnome_provider =
                gdk::ContentProvider::for_bytes("x-special/gnome-copied-files", &gnome_bytes);

            let union = gdk::ContentProvider::new_union(&[gnome_provider, file_provider]);
            let _ = d.clipboard().set_content(Some(&union));
        }
        let verb = if is_cut { "Wycięto" } else { "Skopiowano" };
        self.toast(&format!("{verb}: {} elem.", paths.len()));
    }

    fn clip_paste(self: &Rc<Self>) {
        let dest = PathBuf::from(self.active_pane_loc());
        if !dest.is_dir() {
            return;
        }
        let cb_opt = self.clipboard.borrow().clone();
        if let Some(cb) = cb_opt {
            // Do not clear clipboard until a cut transfer completes successfully
            self.run_transfer(cb.paths, dest, cb.is_cut);
            return;
        }
        if let Some(d) = gdk::Display::default() {
            let aw_c = self.clone();
            d.clipboard().read_value_async(
                gdk::FileList::static_type(),
                glib::Priority::DEFAULT,
                gio::Cancellable::NONE,
                move |res| {
                    if let Ok(val) = res {
                        if let Ok(fl) = val.get::<gdk::FileList>() {
                            let paths: Vec<PathBuf> = fl.files().into_iter().filter_map(|f| f.path()).collect();
                            if !paths.is_empty() {
                                aw_c.run_transfer(paths, dest, false);
                            }
                        }
                    }
                },
            );
        }
    }

    fn transfer_to_other_pane(self: &Rc<Self>, is_move: bool) {
        let tw = self.current_tab();
        if !tw.dual_mode.get() {
            return;
        }
        let sources: Vec<PathBuf> = self.active_views().selected_entries().into_iter().map(|e| e.path).collect();
        let dest = PathBuf::from(tw.panes[1 - tw.active_idx.get()].loc.borrow().as_str());
        if sources.is_empty() || !dest.is_dir() {
            return;
        }
        self.run_transfer(sources, dest, is_move);
    }

    fn run_transfer(self: &Rc<Self>, mut sources: Vec<PathBuf>, dest_dir: PathBuf, is_move: bool) {
        let to_apps = dest_dir.to_string_lossy().starts_with("apps:");
        if to_apps || dest_dir == apps::folder() {
            // programy instalują się zamiast zwykłego kopiowania
            let (programs, rest): (Vec<PathBuf>, Vec<PathBuf>) =
                sources.into_iter().partition(|s| apps::is_appimage(s) || (to_apps && apps::is_package(s)));
            if !programs.is_empty() {
                self.install_apps(programs);
            }
            if to_apps && !rest.is_empty() {
                self.toast("Do Aplikacji można przeciągnąć tylko program");
                return;
            }
            if rest.is_empty() {
                return;
            }
            sources = rest;
        }
        let dest_canon = fs::canonicalize(&dest_dir).ok();
        if let Some(bad_dir) = sources.iter().find(|s| {
            let Ok(lm) = fs::symlink_metadata(s.as_path()) else { return false };
            if lm.file_type().is_symlink() || !lm.file_type().is_dir() {
                return false;
            }
            match (&dest_canon, fs::canonicalize(s.as_path()).ok()) {
                (Some(d), Some(sc)) => d.starts_with(&sc),
                _ => dest_dir.starts_with(s.as_path()),
            }
        }) {
            let name = bad_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("folder");
            let dlg = adw::AlertDialog::builder()
                .heading("Nie można skopiować folderu")
                .body(&format!(
                    "Folder „{name}” nie może zostać skopiowany ani przeniesiony do samego siebie."
                ))
                .build();
            dlg.add_response("ok", "OK");
            dlg.set_default_response(Some("ok"));
            dlg.present(Some(&self.win));
            return;
        }

        let conflicts: Vec<String> = sources
            .iter()
            .filter_map(|s| {
                let n = s.file_name()?.to_str()?;
                let same_parent = s.parent() == Some(dest_dir.as_path());
                if same_parent && is_move {
                    return None;
                }
                if fs::symlink_metadata(dest_dir.join(n)).is_ok() {
                    Some(n.to_string())
                } else {
                    None
                }
            })
            .collect();

        if let Some(first_name) = conflicts.first() {
            let body = if conflicts.len() == 1 {
                format!(
                    "W folderze docelowym istnieje już „{first_name}”. Wybierz akcję:"
                )
            } else {
                format!(
                    "W folderze docelowym istnieje już {} kolidujących elementów (m.in. „{first_name}”). Wybrana akcja zostanie zastosowana do wszystkich:",
                    conflicts.len()
                )
            };
            let dlg = adw::AlertDialog::builder()
                .heading("Konflikt plików")
                .body(&body)
                .build();
            dlg.add_response("cancel", "Anuluj");
            dlg.add_response("skip", "Pomiń");
            dlg.add_response("rename", "Zmień nazwę");
            dlg.add_response("overwrite", "Zastąp");
            dlg.set_response_appearance("overwrite", adw::ResponseAppearance::Destructive);
            dlg.set_default_response(Some("rename"));
            dlg.set_close_response("cancel");
            let aw = self.clone();
            dlg.connect_response(None, move |_, resp| {
                let policy = match resp {
                    "overwrite" => fileops::ConflictPolicy::Overwrite,
                    "skip" => fileops::ConflictPolicy::Skip,
                    "rename" => fileops::ConflictPolicy::Rename,
                    _ => return,
                };
                aw.execute_transfer(sources.clone(), dest_dir.clone(), is_move, policy);
            });
            dlg.present(Some(&self.win));
            return;
        }

        self.execute_transfer(sources, dest_dir, is_move, fileops::ConflictPolicy::Rename);
    }

    fn execute_transfer(
        self: &Rc<Self>,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        is_move: bool,
        conflict: fileops::ConflictPolicy,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        *self.transfer_cancel.borrow_mut() = Some(cancel.clone());

        let verb = if is_move { "Przenoszenie" } else { "Kopiowanie" };
        self.progress_lbl.set_text(&format!("{verb}…"));
        self.progress_bar.set_fraction(0.0);
        self.progress_rev.set_reveal_child(true);

        let latest_progress: Arc<Mutex<Option<fileops::ProgressInfo>>> =
            Arc::new(Mutex::new(None));
        let finished = Arc::new(AtomicBool::new(false));

        let lp_poll = latest_progress.clone();
        let fin_poll = finished.clone();
        let aw_poll = Rc::downgrade(self);
        let verb_s = verb.to_string();
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            let Some(aw) = aw_poll.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if let Ok(mut guard) = lp_poll.lock() {
                if let Some(info) = guard.take() {
                    let frac = if info.total_bytes > 0 {
                        (info.done_bytes as f64 / info.total_bytes as f64).clamp(0.0, 1.0)
                    } else if info.total_files > 0 {
                        (info.done_files as f64 / info.total_files as f64).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    aw.progress_bar.set_fraction(frac);
                    aw.progress_lbl.set_text(&format!(
                        "{verb_s}: {} ({}/{})",
                        info.name,
                        (info.done_files + 1).min(info.total_files),
                        info.total_files
                    ));
                }
            }
            if fin_poll.load(Ordering::Relaxed) {
                aw.progress_rev.set_reveal_child(false);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });

        let aw_weak = Rc::downgrade(self);
        let lp_bg = latest_progress;
        let fin_bg = finished;
        let cancel_bg = cancel;
        let sources_cmp = sources.clone();
        glib::MainContext::default().spawn_local(async move {
            let Ok(res) = gio::spawn_blocking(move || {
                let r = fileops::transfer_sync_with_options(
                    &sources,
                    &dest_dir,
                    is_move,
                    conflict,
                    &cancel_bg,
                    |info| {
                        if let Ok(mut g) = lp_bg.lock() {
                            *g = Some(info);
                        }
                    },
                );
                fin_bg.store(true, Ordering::Relaxed);
                r
            })
            .await
            else {
                if let Some(aw) = aw_weak.upgrade() {
                    aw.progress_rev.set_reveal_child(false);
                    *aw.transfer_cancel.borrow_mut() = None;
                }
                return;
            };
            let Some(aw) = aw_weak.upgrade() else { return };
            aw.progress_rev.set_reveal_child(false);
            *aw.transfer_cancel.borrow_mut() = None;

            if !res.moved.is_empty() {
                for (old_p, new_p) in &res.moved {
                    folder_colors::on_rename(old_p, new_p);
                    tags::on_rename(old_p, new_p);
                }
                aw.undo_stack.borrow_mut().push(UndoOp::Moved { pairs: res.moved.clone() });
                aw.redo_stack.borrow_mut().clear();
            } else if !res.created.is_empty() {
                aw.undo_stack.borrow_mut().push(UndoOp::Created {
                    paths: res.created.clone(),
                    trashed: Vec::new(),
                });
                aw.redo_stack.borrow_mut().clear();
            }

            if is_move && !res.cancelled && res.errors.is_empty() {
                let clear_clip = aw
                    .clipboard
                    .borrow()
                    .as_ref()
                    .is_some_and(|cb| cb.is_cut && cb.paths == sources_cmp);
                if clear_clip {
                    *aw.clipboard.borrow_mut() = None;
                }
            }

            aw.reload();
            if res.cancelled {
                aw.toast("Operacja została anulowana");
            } else if !res.errors.is_empty() {
                aw.toast(&format!("Błąd: {}", res.errors[0]));
            } else if !res.created.is_empty() {
                let msg = if res.is_move {
                    format!("Przeniesiono: {} elem.", res.created.len())
                } else {
                    format!("Skopiowano: {} elem.", res.created.len())
                };
                aw.toast(&msg);
            }
        });
    }

    fn trash_selected(self: &Rc<Self>) {
        let paths: Vec<PathBuf> = self.active_views().selected_entries().into_iter().map(|e| e.path).collect();
        if paths.is_empty() {
            return;
        }
        let aw_weak = Rc::downgrade(self);
        let count = paths.len();
        glib::MainContext::default().spawn_local(async move {
            let Ok((records, errs)) = gio::spawn_blocking(move || {
                fileops::trash_paths_with_records(&paths)
            })
            .await
            else {
                return;
            };
            let Some(aw) = aw_weak.upgrade() else { return };
            for (orig, _) in &records {
                folder_colors::on_remove(orig);
                tags::on_remove(orig);
                if apps::is_installed(orig) {
                    let gone = orig.clone();
                    gio::spawn_blocking(move || apps::forget(&gone));
                }
            }
            if !records.is_empty() {
                aw.undo_stack.borrow_mut().push(UndoOp::Trashed { items: records });
                aw.redo_stack.borrow_mut().clear();
            }
            aw.reload();
            if !errs.is_empty() {
                aw.toast(&format!("Błąd kosza: {}", errs[0]));
            } else {
                aw.toast(&format!("Przeniesiono do kosza: {} elem.", count));
            }
        });
    }

    fn delete_selected_permanent(self: &Rc<Self>) {
        let paths: Vec<PathBuf> = self.active_views().selected_entries().into_iter().map(|e| e.path).collect();
        if paths.is_empty() {
            return;
        }
        let dlg = adw::AlertDialog::builder()
            .heading(&format!("Trwale usunąć {} elem.?", paths.len()))
            .body("Tej operacji nie można cofnąć (pliki ominą Kosz).")
            .build();
        dlg.add_response("cancel", "Anuluj");
        dlg.add_response("delete", "Usuń trwale");
        dlg.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dlg.set_default_response(Some("cancel"));

        let aw = self.clone();
        dlg.connect_response(None, move |_, resp| {
            if resp == "delete" {
                let paths_bg = paths.clone();
                let count = paths_bg.len();
                let aw_weak = Rc::downgrade(&aw);
                glib::MainContext::default().spawn_local(async move {
                    let Ok(errs) = gio::spawn_blocking(move || {
                        let errs = fileops::delete_paths(&paths_bg);
                        for p in &paths_bg {
                            if fs::symlink_metadata(p).is_err() {
                                folder_colors::on_remove(p);
                                tags::on_remove(p);
                                if apps::is_installed(p) {
                                    apps::forget(p);
                                }
                            }
                        }
                        errs
                    })
                    .await
                    else {
                        return;
                    };
                    let Some(aw) = aw_weak.upgrade() else { return };
                    aw.reload();
                    if !errs.is_empty() {
                        aw.toast(&format!("Błąd: {}", errs[0]));
                    } else {
                        aw.toast(&format!("Usunięto trwale: {} elem.", count));
                    }
                });
            }
        });
        dlg.present(Some(&self.win));
    }

    fn toggle_current_bookmark(&self) {
        let p = PathBuf::from(self.active_pane_loc());
        if p.is_dir() {
            let added = self.sidebar.toggle_bookmark(&p);
            self.toast(if added { "Dodano zakładkę" } else { "Usunięto zakładkę" });
        }
    }

    fn toggle_selected_or_current_bookmark(&self) {
        let target = self
            .active_views()
            .selected_entries()
            .into_iter()
            .find(|e| e.is_dir)
            .map(|e| e.path)
            .unwrap_or_else(|| PathBuf::from(self.active_pane_loc()));
        if target.is_dir() {
            let added = self.sidebar.toggle_bookmark(&target);
            self.toast(if added { "Dodano zakładkę" } else { "Usunięto zakładkę" });
        }
    }

    fn undo_last(self: &Rc<Self>) {
        let Some(op) = self.undo_stack.borrow_mut().pop() else {
            self.toast("Brak operacji do cofnięcia");
            return;
        };
        match op {
            UndoOp::Rename { old, new } => match fs::rename(&new, &old) {
                Ok(()) => {
                    folder_colors::on_rename(&new, &old);
                    tags::on_rename(&new, &old);
                    self.redo_stack.borrow_mut().push(UndoOp::Rename { old, new });
                    self.reload();
                    self.toast("Cofnięto zmianę nazwy");
                }
                Err(e) => {
                    self.toast(&format!("Błąd cofania zmiany nazwy: {e}"));
                }
            },
            UndoOp::Moved { pairs } => {
                let mut undone = Vec::new();
                let mut first_err: Option<String> = None;
                for (src, dst) in pairs.iter().rev() {
                    match fileops::move_or_copy_sync(dst, src) {
                        Ok(()) => {
                            folder_colors::on_rename(dst, src);
                            tags::on_rename(dst, src);
                            undone.push((src.clone(), dst.clone()));
                        }
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(format!("{}: {e}", dst.display()));
                            }
                        }
                    }
                }
                if !undone.is_empty() {
                    undone.reverse();
                    self.redo_stack.borrow_mut().push(UndoOp::Moved { pairs: undone });
                    self.reload();
                    if let Some(err) = first_err {
                        self.toast(&format!("Częściowo cofnięto przeniesienie ({err})"));
                    } else {
                        self.toast("Cofnięto przeniesienie");
                    }
                } else if let Some(err) = first_err {
                    self.toast(&format!("Błąd cofania przeniesienia: {err}"));
                }
            }
            UndoOp::Created { paths, .. } => {
                let (trashed, errs) = fileops::trash_paths_with_records(&paths);
                for (orig, _) in &trashed {
                    folder_colors::on_remove(orig);
                    tags::on_remove(orig);
                }
                self.redo_stack.borrow_mut().push(UndoOp::Created { paths, trashed });
                self.reload();
                if !errs.is_empty() {
                    self.toast(&format!("Błąd cofania utworzenia: {}", errs[0]));
                } else {
                    self.toast("Cofnięto utworzenie (przeniesiono do kosza)");
                }
            }
            UndoOp::Trashed { items } => {
                let mut restored = Vec::new();
                let mut first_err: Option<String> = None;
                for (orig, trash_opt) in &items {
                    let Some(trash_p) = trash_opt else {
                        if first_err.is_none() {
                            first_err = Some("Nie znaleziono pliku w Koszu".to_string());
                        }
                        continue;
                    };
                    match fileops::move_or_copy_sync(trash_p, orig) {
                        Ok(()) => {
                            restored.push(orig.clone());
                        }
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(format!("{}: {e}", orig.display()));
                            }
                        }
                    }
                }
                if !restored.is_empty() {
                    self.redo_stack.borrow_mut().push(UndoOp::Trashed {
                        items: restored.into_iter().map(|p| (p, None)).collect(),
                    });
                    self.reload();
                    if let Some(err) = first_err {
                        self.toast(&format!("Częściowo przywrócono z kosza ({err})"));
                    } else {
                        self.toast("Przywrócono z kosza");
                    }
                } else if let Some(err) = first_err {
                    self.toast(&format!("Nie udało się przywrócić z kosza: {err}"));
                }
            }
        }
    }

    fn redo_last(self: &Rc<Self>) {
        let Some(op) = self.redo_stack.borrow_mut().pop() else {
            self.toast("Brak operacji do ponowienia");
            return;
        };
        match op {
            UndoOp::Rename { old, new } => match fs::rename(&old, &new) {
                Ok(()) => {
                    folder_colors::on_rename(&old, &new);
                    tags::on_rename(&old, &new);
                    self.undo_stack.borrow_mut().push(UndoOp::Rename { old, new });
                    self.reload();
                    self.toast("Ponowiono zmianę nazwy");
                }
                Err(e) => {
                    self.toast(&format!("Błąd ponawiania zmiany nazwy: {e}"));
                }
            },
            UndoOp::Moved { pairs } => {
                let mut redone = Vec::new();
                let mut first_err: Option<String> = None;
                for (src, dst) in &pairs {
                    match fileops::move_or_copy_sync(src, dst) {
                        Ok(()) => {
                            folder_colors::on_rename(src, dst);
                            tags::on_rename(src, dst);
                            redone.push((src.clone(), dst.clone()));
                        }
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(format!("{}: {e}", src.display()));
                            }
                        }
                    }
                }
                if !redone.is_empty() {
                    self.undo_stack.borrow_mut().push(UndoOp::Moved { pairs: redone });
                    self.reload();
                    if let Some(err) = first_err {
                        self.toast(&format!("Częściowo ponowiono przeniesienie ({err})"));
                    } else {
                        self.toast("Ponowiono przeniesienie");
                    }
                } else if let Some(err) = first_err {
                    self.toast(&format!("Błąd ponawiania przeniesienia: {err}"));
                }
            }
            UndoOp::Created { paths, trashed } => {
                let mut restored = Vec::new();
                let mut first_err: Option<String> = None;
                for (orig, trash_opt) in &trashed {
                    if let Some(tp) = trash_opt {
                        match fileops::move_or_copy_sync(tp, orig) {
                            Ok(()) => restored.push(orig.clone()),
                            Err(e) => {
                                if first_err.is_none() {
                                    first_err = Some(format!("{}: {e}", orig.display()));
                                }
                            }
                        }
                    }
                }
                if restored.is_empty() && !paths.is_empty() && first_err.is_none() {
                    self.toast("Brak danych do przywrócenia utworzonych plików z Kosza");
                } else if !restored.is_empty() {
                    self.undo_stack.borrow_mut().push(UndoOp::Created {
                        paths: restored,
                        trashed: Vec::new(),
                    });
                    self.reload();
                    self.toast("Ponowiono utworzenie (przywrócono z kosza)");
                } else if let Some(err) = first_err {
                    self.toast(&format!("Błąd ponawiania utworzenia: {err}"));
                }
            }
            UndoOp::Trashed { items } => {
                let paths: Vec<PathBuf> = items.into_iter().map(|(p, _)| p).collect();
                let (records, errs) = fileops::trash_paths_with_records(&paths);
                for (orig, _) in &records {
                    folder_colors::on_remove(orig);
                    tags::on_remove(orig);
                }
                if !records.is_empty() {
                    self.undo_stack.borrow_mut().push(UndoOp::Trashed { items: records });
                    self.reload();
                }
                if !errs.is_empty() {
                    self.toast(&format!("Błąd ponawiania kosza: {}", errs[0]));
                } else {
                    self.toast("Ponownie przeniesiono do kosza");
                }
            }
        }
    }

    fn prompt_new_folder(self: &Rc<Self>) {
        let loc = PathBuf::from(self.active_pane_loc());
        if !loc.is_dir() {
            return;
        }
        let dlg = adw::AlertDialog::builder().heading("Nowy folder").build();
        let entry = gtk4::Entry::builder()
            .placeholder_text("Nazwa folderu")
            .activates_default(true)
            .build();
        dlg.set_extra_child(Some(&entry));
        dlg.add_response("cancel", "Anuluj");
        dlg.add_response("create", "Utwórz");
        dlg.set_response_appearance("create", adw::ResponseAppearance::Suggested);
        dlg.set_default_response(Some("create"));

        let aw = self.clone();
        dlg.connect_response(None, move |_, resp| {
            if resp == "create" {
                let name = entry.text().to_string();
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    let new_dir = loc.join(trimmed);
                    if let Err(e) = fs::create_dir(&new_dir) {
                        aw.toast(&format!("Błąd: {e}"));
                    } else {
                        aw.undo_stack.borrow_mut().push(UndoOp::Created {
                            paths: vec![new_dir],
                            trashed: Vec::new(),
                        });
                        aw.redo_stack.borrow_mut().clear();
                        aw.reload();
                    }
                }
            }
        });
        dlg.present(Some(&self.win));
    }

    fn prompt_new_file(self: &Rc<Self>) {
        let loc = PathBuf::from(self.active_pane_loc());
        if !loc.is_dir() {
            return;
        }
        let dlg = adw::AlertDialog::builder().heading("Nowy plik").build();
        let entry = gtk4::Entry::builder()
            .placeholder_text("np. notatka.txt")
            .activates_default(true)
            .build();
        dlg.set_extra_child(Some(&entry));
        dlg.add_response("cancel", "Anuluj");
        dlg.add_response("create", "Utwórz");
        dlg.set_response_appearance("create", adw::ResponseAppearance::Suggested);
        dlg.set_default_response(Some("create"));

        let aw = self.clone();
        dlg.connect_response(None, move |_, resp| {
            if resp == "create" {
                let name = entry.text().to_string();
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    let new_file = loc.join(trimmed);
                    if let Err(e) = fs::File::create_new(&new_file) {
                        aw.toast(&format!("Błąd: {e}"));
                    } else {
                        aw.undo_stack.borrow_mut().push(UndoOp::Created {
                            paths: vec![new_file],
                            trashed: Vec::new(),
                        });
                        aw.redo_stack.borrow_mut().clear();
                        aw.reload();
                    }
                }
            }
        });
        dlg.present(Some(&self.win));
    }

    fn prompt_rename(self: &Rc<Self>) {
        let sel = self.active_views().selected_entries();
        if sel.len() > 1 {
            let aw_c = self.clone();
            dialogs::show_batch_rename_dialog(&self.win, sel, move || aw_c.reload());
            return;
        }
        let Some(target) = sel.into_iter().next() else { return };
        let dlg = adw::AlertDialog::builder().heading("Zmień nazwę").build();
        let entry = gtk4::Entry::builder()
            .text(&target.name)
            .activates_default(true)
            .build();
        dlg.set_extra_child(Some(&entry));
        dlg.add_response("cancel", "Anuluj");
        dlg.add_response("ok", "Zmień");
        dlg.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        dlg.set_default_response(Some("ok"));

        let aw = self.clone();
        let old_path = target.path;
        dlg.connect_response(None, move |_, resp| {
            if resp == "ok" {
                let new_name = entry.text().to_string();
                let trimmed = new_name.trim();
                if !trimmed.is_empty() {
                    if let Some(parent) = old_path.parent() {
                        let new_path = parent.join(trimmed);
                        if let Err(e) = fs::rename(&old_path, &new_path) {
                            aw.toast(&format!("Błąd: {e}"));
                        } else {
                            folder_colors::on_rename(&old_path, &new_path);
                            tags::on_rename(&old_path, &new_path);
                            aw.undo_stack.borrow_mut().push(UndoOp::Rename {
                                old: old_path.clone(),
                                new: new_path,
                            });
                            aw.redo_stack.borrow_mut().clear();
                            aw.reload();
                        }
                    }
                }
            }
        });
        dlg.present(Some(&self.win));
    }
}
