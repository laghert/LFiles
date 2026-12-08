"""macOS Finder-style built-in Quick Look floating preview window (Space)."""

from __future__ import annotations

import os
from typing import Optional

from gi.repository import Adw, Gdk, Gio, GLib, Gtk, Pango

from ..backend.engine import human_size
from ..backend.scanner import Rec
from . import icons
from .common import date_label, shown

TEXT_PREVIEW_MAX = 128 * 1024


class QuickLookWindow(Adw.Window):
    """Floating centered Quick Look window opened with Space."""

    def __init__(self, parent: Gtk.Window, on_move=None, on_open=None):
        super().__init__(
            transient_for=parent,
            default_width=660,
            default_height=500,
            modal=False,
            hide_on_close=True,
            css_classes=["quicklook-window"],
        )
        self._on_move = on_move
        self._on_open = on_open
        self._rec: Optional[Rec] = None

        tv = Adw.ToolbarView()
        hb = Adw.HeaderBar()
        self.title_lbl = Gtk.Label(css_classes=["heading"], ellipsize=Pango.EllipsizeMode.MIDDLE)
        hb.set_title_widget(self.title_lbl)
        open_btn = Gtk.Button(label="Otwórz", css_classes=["suggested-action"])
        open_btn.connect("clicked", lambda *_: self._open_current())
        hb.pack_end(open_btn)
        tv.add_top_bar(hb)

        self.stack = Gtk.Stack(vexpand=True, hexpand=True)
        # Image page
        self.picture = Gtk.Picture(can_shrink=True, content_fit=Gtk.ContentFit.CONTAIN,
                                   margin_top=12, margin_bottom=12, margin_start=12, margin_end=12)
        self.stack.add_named(self.picture, "image")

        # Text page
        self.text_view = Gtk.TextView(editable=False, monospace=True, wrap_mode=Gtk.WrapMode.WORD_CHAR,
                                      top_margin=14, bottom_margin=14, left_margin=16, right_margin=16)
        self.stack.add_named(Gtk.ScrolledWindow(child=self.text_view, vexpand=True), "text")

        # Generic file / folder info page
        info_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10,
                           halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER,
                           margin_top=24, margin_bottom=24, margin_start=24, margin_end=24)
        self.info_icon = Gtk.Image(pixel_size=96)
        self.info_name = Gtk.Label(css_classes=["title-2"], wrap=True, justify=Gtk.Justification.CENTER)
        self.info_meta = Gtk.Label(css_classes=["dim-label"], justify=Gtk.Justification.CENTER)
        info_box.append(self.info_icon)
        info_box.append(self.info_name)
        info_box.append(self.info_meta)
        self.stack.add_named(info_box, "info")

        tv.set_content(self.stack)
        self.set_content(tv)

        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", self._on_key)
        self.add_controller(keys)

    def _open_current(self):
        if self._rec is not None and self._on_open:
            self._on_open(self._rec)

    def _on_key(self, _c, keyval, _code, _state):
        if keyval in (Gdk.KEY_space, Gdk.KEY_Escape):
            self.set_visible(False)
            return True
        if self._on_move and keyval in (Gdk.KEY_Up, Gdk.KEY_Down, Gdk.KEY_Left, Gdk.KEY_Right):
            d = {
                Gdk.KEY_Up: Gtk.DirectionType.UP,
                Gdk.KEY_Down: Gtk.DirectionType.DOWN,
                Gdk.KEY_Left: Gtk.DirectionType.LEFT,
                Gdk.KEY_Right: Gtk.DirectionType.RIGHT,
            }[keyval]
            self._on_move(d)
            return True
        return False

    def show_rec(self, rec: Rec):
        self._rec = rec
        self.title_lbl.set_text(shown(rec.name))
        path = rec.path
        ctype = rec.content_type or ""
        if path and not rec.is_dir and ctype.startswith("image/") and os.path.isfile(path):
            try:
                self.picture.set_file(Gio.File.new_for_path(path))
                self.stack.set_visible_child_name("image")
                return
            except GLib.Error:
                pass
        if path and not rec.is_dir and (ctype.startswith("text/") or os.path.splitext(rec.name)[1].lower() in (
            ".py", ".sh", ".md", ".json", ".toml", ".yaml", ".yml", ".css", ".js", ".ts", ".rs", ".c", ".h", ".txt", ".log"
        )) and os.path.isfile(path):
            try:
                with open(path, "r", encoding="utf-8", errors="replace") as fh:
                    text = fh.read(TEXT_PREVIEW_MAX)
                self.text_view.get_buffer().set_text(text)
                self.stack.set_visible_child_name("text")
                return
            except OSError:
                pass
        self.info_icon.set_from_gicon(icons.gicon_for(rec))
        self.info_name.set_text(shown(rec.name))
        meta_parts = []
        if not rec.is_dir and rec.size is not None:
            meta_parts.append(human_size(rec.size))
        if ctype:
            meta_parts.append(ctype)
        if rec.mtime:
            meta_parts.append(date_label(rec.mtime))
        self.info_meta.set_text("  ·  ".join(meta_parts))
        self.stack.set_visible_child_name("info")
