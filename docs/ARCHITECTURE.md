# LFiles — Architecture & Modules

**LFiles** (`dev.crystalde.LFiles`) is a native Rust rewrite of Odysseus built on `gtk4-rs` and the CrystalDE `calcite` UI crate for **CrystalDE** and modern Wayland desktops.

---

## Source Layout (`src/`)

| File / Module | Responsibility |
|---|---|
| `src/main.rs` | Application entry point, GSK renderer selection (`vulkan` -> `gl` -> `cairo` fallback), single-instance CLI handling, D-Bus service startup |
| `src/crystalde.rs` | Reads `~/.config/crystalde/config.toml` (icon theme, accent, wallpaper updates) and emits Dynamic Island progress events |
| `src/dbus_fm.rs` | Implements `org.freedesktop.FileManager1` (`ShowFolders`, `ShowItems`, `ShowItemProperties`) |
| `src/scanner.rs` | Multi-threaded directory scanning, sorting, hidden-file filtering, and file metadata extraction |
| `src/fileops.rs` | Safe copy, move, trash, permanent delete, rename, and conflict resolution |
| `src/thumbs.rs` | Asynchronous thumbnail generation & caching |
| `src/folder_colors.rs` | Persistent per-folder icon tinting (`~/.config/lfiles/folder_colors.json`) |
| `src/tags.rs` | File color tags management |
| `src/settings.rs` | Persistent user preferences |
| `src/tools.rs` | Archive Explorer (`.zip`, `.7z`, `.tar.*`, `.rar`), Java `.jar` runner, GPU/CPU video converter (`ffmpeg`), PDF tools (`qpdf`), image resize/rotate/convert, and checksums (MD5/SHA-1/SHA-256/SHA-512) |
| `src/ui/window.rs` | Main `AdwApplicationWindow`, tab management, Dual Pane (`F3`), interactive PathBar, and two-column context menu |
| `src/ui/views.rs` | List (`ColumnView`), Grid (`GridView`), Miller Columns, Gallery views, rubberband selection, and Drag & Drop onto tabs/breadcrumbs |
| `src/ui/preview.rs` | Right-hand Preview Pane (`F4`) for images, PDFs, text snippets, and metadata |
| `src/ui/quicklook.rs` | Instant `Space` Quick Look popup & icon resolution |
| `src/ui/sidebar.rs` | Places, bookmarks, and mounted drives with live `GtkLevelBar` usage indicators |
| `src/ui/dialogs.rs` | Calcite modals: Archive Explorer (`F7`), Batch Rename (`F2`), Video Converter, rich Properties with drive usage bar |

---

## Testing

```bash
cargo test
```

## Screenshots

Visual captures of LFiles views and tools are stored in [`docs/captures/`](./captures/).
