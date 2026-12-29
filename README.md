<div align="center">
  <img src="data/icons/dev.crystalde.LFiles.svg" width="112" height="112" alt="LFiles Icon" />

  <h1>LFiles</h1>

  <p>
    <strong>A native Rust (GTK4 / Calcite) clone of <a href="https://github.com/ToFpon/Odysseus">Odysseus</a> — rebuilt from the ground up to be faster, lighter, smoother, and more capable.</strong><br/>
    <em>Natywny klon <a href="https://github.com/ToFpon/Odysseus">Odysseusa</a> napisany w języku Rust (GTK4 / Calcite) — szybszy, lżejszy, płynniejszy i bardziej rozbudowany.</em>
  </p>

  <p>
    <img src="https://img.shields.io/badge/Language-Rust%202024-orange?logo=rust" alt="Rust 2024" />
    <img src="https://img.shields.io/badge/UI-GTK4%20%2B%20Calcite-blue?logo=gnome" alt="GTK4 + Calcite" />
    <img src="https://img.shields.io/badge/Desktop-CrystalDE%20%2F%20Wayland-purple" alt="CrystalDE / Wayland" />
    <img src="https://img.shields.io/badge/License-GPL--3.0--or--later-green" alt="GPL-3.0-or-later" />
  </p>

  <p>
    <a href="#english">English</a> · <a href="#polski">Polski</a> · <a href="#-installation">Installation</a> · <a href="#-keyboard-shortcuts">Shortcuts</a>
  </p>
</div>

---

## Why LFiles? (Odysseus in Rust, Only Better)

**LFiles** (`dev.crystalde.LFiles`) started as a fork of **Odysseus** and evolved into a **complete native Rust rewrite** (`gtk4-rs` + the CrystalDE `calcite` UI crate) tailored for **CrystalDE** and modern Wayland desktops.

Compared to the original Python Odysseus:
- **Zero Python runtime & zero GIL**: Single ~1.6 MB native binary with instant startup, lower RAM footprint, and true multi-threaded scanning/thumbnailing.
- **GPU-Accelerated Renderer Fallback**: Automatically configures GSK rendering (`vulkan` → `gl` → `cairo` fallback) so textures and animations stay smooth in VRAM without CPU bloat.
- **CrystalDE look**: Calcite theme, sidebar, menus and spring motion; no libadwaita.
- **Cleaner, Smarter UX**:
  - Non-scrolling, two-column **icon-rich context menu** with **highlighted file-specific actions** at the top (e.g. *Play / Edit Audio Tags* for `.mp3`, *Browse / Extract* for `.zip`/`.7z`, *Run in Java* for `.jar`, *PDF Tools* for `.pdf`, *Set as Wallpaper / Image Tools* for images).
  - **Smart Selection vs. Drag & Drop**: Rubberband selection works naturally on unselected items and list columns; Drag & Drop activates when dragging selected items, including dropping directly onto **PathBar breadcrumbs** and **tabs**.
  - **Custom Folder Colors**: Right-click any folder to tint its icon (`WhiteSur-dark` palette: blue, green, orange, red, yellow, grey, black).
  - **Windows-Style Preview Pane (`F4`) & Archive Explorer**: Inspect images, PDFs, and text snippets in a right-hand pane, and search/multi-select/extract `.zip`, `.7z`, `.tar.*`, `.rar` archives like a folder.

---

## Screenshots

![LFiles File Browser](docs/captures/accueil.png)

| Dual Panel (`F3`) | Video Converter (GPU/CPU) | Rich Video Properties |
|---|---|---|
| ![Dual panel](docs/captures/double-panneau.png) | ![Video Converter](docs/captures/video-converter.png) | ![Properties](docs/captures/proprietes.png) |

| Archive Explorer (`F7`) | Animated Drive Usage Chart | Miller Columns |
|---|---|---|
| ![Archive](docs/captures/archive.png) | ![Drive chart](docs/captures/drive-chart.png) | ![Columns](docs/captures/colonnes.png) |

---

## English

### Key Features

#### Views & Navigation
- **4 View Modes**: Compact **List** (`ColumnView`), **Grid** (`GridView`), **Miller Columns**, and **Gallery** view, with `Ctrl+1` / `2` / `3` / `4` and `Ctrl+Scroll` zoom.
- **Dual Pane Split View (`F3`)**: Dedicated toolbar toggle and split action bar (`F5` Copy to other pane, `F6` Move to other pane, `Ctrl+Tab` switch active pane).
- **Preview Pane (`F4`)**: Slide-in right panel showing large image previews, first-page PDF previews, text file snippets, file metadata, and quick *Open* / *Quick Look* actions.
- **Quick Look (`Space`)**: Instant popup preview for images, PDFs, text/code, audio/video metadata, and folders.
- **Rich Tab Management**: `+` button directly on `AdwTabBar`, middle-click folders to open in new tab, and tab right-click menu (*New Tab*, *Duplicate Tab*, *Close Tab*).
- **Interactive PathBar & Drag & Drop**: Clickable breadcrumbs with `Ctrl+L` path entry and direct **Drag & Drop onto any breadcrumb segment** or tab.
- **Sidebar with Live Drive Bars**: Mounted drives display `GtkLevelBar` usage indicators (`% used · free space`), eject buttons, bookmark management, and an info button opening an **animated Cairo pie/donut chart** dialog.

#### File Operations & Power Tools
- **Create File & Folder**: *New Folder* (`Ctrl+Shift+N`) and *New File…* directly from the toolbar or context menu.
- **Custom Folder Colors & File Tags**: Colorize project folders (`blue`, `green`, `orange`, `red`, `yellow`, `grey`, `black`) using `WhiteSur-dark` icons, and attach color tags to any file.
- **Java `.jar` Runner**: Run executable `.jar` files directly via `java -jar` from the highlighted context menu or double-click action.
- **Batch Rename (`F2`)**: Template-based renaming (`{name}`, `{n}`, `{01n}`, `{ext}`, etc.) and find/replace with live preview.
- **Archive Explorer (`F7`)**: Browse `.zip`, `.7z`, `.tar.*`, `.rar` contents with live search filtering, item count/size summary, multi-selection, *Extract Selected*, and *Extract All*.
- **Checksums**: Compute and verify MD5, SHA-1, SHA-256, and SHA-512 hashes.
- **PDF & Media Tools**: PDF merge, split, compress, watermark; image resize/rotate/convert; **GPU/CPU Video Converter** (`ffmpeg`); audio tag editing; rich type-aware Properties dialog; wallpaper setter for CrystalDE.
- **Desktop & CrystalDE Integration**: Reads `~/.config/crystalde/config.toml` (`icon_theme`, accents, wallpaper updates), supports `org.freedesktop.FileManager1` over D-Bus, and integrates with CrystalDE Dynamic Island progress events.

> **Documentation:** See **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)** for a module-by-module architecture breakdown.

---

## Polski

**LFiles** to natywny klon menedżera plików **Odysseus** przepisany od podstaw w języku **Rust** (`gtk4-rs` + biblioteka `calcite` z CrystalDE) z myślą o środowisku **CrystalDE** (Wayland/Wayfire) — lżejszy, szybszy i wygodniejszy w codziennym użyciu.

### Co wyróżnia LFiles na tle Odysseusa?
- **Natywny kod w Rustcie**: brak narzutu Pythona i blokady GIL, błyskawiczny start, niski apetyt na RAM i wielowątkowe skanowanie katalogów oraz generowanie miniatur.
- **Akceleracja GPU (`vulkan → gl → cairo`)**: automatyczny dobór rendererów GSK z bezpiecznym fallbackiem.
- **Płynne animacje**: natywne `AdwDialog`, wysuwane panele `GtkRevealer`, animowane menu kontekstowe oraz animowany wykres kołowy zajętości dysku w Cairo.
- **Przebudowane menu kontekstowe**: dwukolumnowy układ z ikonami (bez przewijania) i wyróżnioną sekcją akcji dopasowanych do typu pliku (np. `.mp3`, `.zip`/`.7z`, `.jar`, `.pdf`, obrazy, foldery).
- **Własne kolory folderów i ikony WhiteSur-dark**: zmiana koloru ikony folderu z menu kontekstowego + tagi kolorystyczne plików.
- **Panel podglądu (`F4`) i Eksplorator Archiwów**: podgląd plików po prawej stronie jak w Windows/Finderze oraz przeglądanie, filtrowanie i częściowe wypakowywanie archiwów `.zip` / `.7z`.
- **Pasek boczny z zapełnieniem dysków**: paski postępu przy każdym dysku oraz klikalny wykres kołowy z podsumowaniem pojemności.
- **Intuicyjne zaznaczanie i Drag & Drop**: wyraźne rozdzielenie zaznaczania prostokątem (*rubberband*) od przeciągania zaznaczonych plików na foldery, karty i segmenty paska ścieżki.

---

## Architecture

```text
src/
├── main.rs            # App entry point, GSK renderer fallback (vulkan -> gl -> cairo), D-Bus setup
├── crystalde.rs       # CrystalDE theme/config integration & Dynamic Island progress reporting
├── dbus_fm.rs         # org.freedesktop.FileManager1 D-Bus service
├── fileops.rs         # Safe copy, move, trash, delete, rename & conflict handling
├── folder_colors.rs   # Persistent custom folder icon colors (~/.config/lfiles/folder_colors.json)
├── scanner.rs         # Fast directory scanning, sorting, and file metadata
├── settings.rs        # Persistent user preferences
├── tags.rs            # File color tags
├── thumbs.rs          # Asynchronous thumbnail loader
├── tools.rs           # Archives (.zip/.7z), .jar runner, PDF/image/checksum helpers
└── ui/
    ├── dialogs.rs     # AdwDialog modals, Archive Explorer, animated Drive Properties pie chart
    ├── preview.rs     # F4 right-hand Preview Pane
    ├── quicklook.rs   # Spacebar Quick Look & icon resolution
    ├── sidebar.rs     # Places, bookmarks, and drives with live LevelBar usage
    ├── views.rs       # List, Grid, Miller Columns, Gallery views & rubberband/D&D handling
    └── window.rs      # Main AdwApplicationWindow, tabs, dual pane, PathBar, context menu
```

---

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+T` / `Ctrl+W` | New tab / Close tab |
| `Ctrl+1` / `2` / `3` / `4` | Switch view (List / Grid / Columns / Gallery) |
| `F3` | Toggle Dual Pane (Split View) |
| `F4` | Toggle Preview Pane |
| `Space` | Quick Look |
| `F2` | Rename / Batch Rename |
| `F5` / `F6` | Copy / Move to other pane (dual mode; single pane: `F5` reloads) |
| `Ctrl+H` | Toggle hidden files |
| `Ctrl+L` | Focus PathBar entry |
| `Ctrl+F` / `Ctrl+Shift+F` | Search / search file contents |
| `Ctrl+Shift+N` | New folder |
| `Alt+Left` / `Alt+Right` / `Alt+Up` | Back / Forward / Parent directory |

---

## Installation

### Prerequisites
- **Rust toolchain** (`cargo`, `rustc` — Rust 2024 edition)
- **GTK4** (`>= 4.22`) development headers
- **Calcite** checked out next to this repository (`../CrystalDE/crates/calcite`)
- Optional runtime tools for extra features: `7z` / `7zip-rar`, `qpdf`, `ffmpeg`, `python3-mutagen`, `ripgrep`

### Build & Install Locally

```bash
git clone https://github.com/laghert/LFiles.git
cd LFiles
./install.sh
```

To also set **LFiles** as your default file manager:

```bash
./install.sh --default
```

Run tests:

```bash
cargo test
```

---

## License

Licensed under **GPL-3.0-or-later**. Originally forked from [Odysseus](https://github.com/ToFpon/Odysseus) and rewritten in Rust for CrystalDE.
