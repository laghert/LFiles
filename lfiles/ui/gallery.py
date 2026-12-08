"""macOS Finder-style Gallery view: large centered preview + horizontal thumbnail strip."""

from __future__ import annotations

import os
from typing import TYPE_CHECKING, Optional

from gi.repository import Gio, GLib, Gtk, Pango

from ..backend.engine import human_size
from ..backend.scanner import Rec
from . import icons
from .common import date_label, shown

if TYPE_CHECKING:
    from .pane import Pane

MAX_STRIP_ITEMS = 250


class FileGalleryView(Gtk.Box):
    """Gallery view synchronized with Pane.model and Pane.selection."""

    def __init__(self, pane: "Pane"):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, vexpand=True, hexpand=True)
        self.pane = pane

        # Center large preview area
        center = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10,
                         vexpand=True, hexpand=True, valign=Gtk.Align.CENTER, halign=Gtk.Align.CENTER,
                         margin_top=18, margin_bottom=12, margin_start=24, margin_end=24)
        self.picture = Gtk.Picture(can_shrink=True, content_fit=Gtk.ContentFit.CONTAIN,
                                   vexpand=True, hexpand=True, visible=False)
        self.picture.set_size_request(360, 260)
        self.icon = Gtk.Image(pixel_size=96, visible=True)
        self.name_lbl = Gtk.Label(css_classes=["title-2"], ellipsize=Pango.EllipsizeMode.MIDDLE)
        self.meta_lbl = Gtk.Label(css_classes=["dim-label", "caption"])
        center.append(self.picture)
        center.append(self.icon)
        center.append(self.name_lbl)
        center.append(self.meta_lbl)
        self.append(center)

        # Bottom horizontal thumbnail strip
        self.strip_box = Gtk.Box(spacing=6)
        self.strip_scroll = Gtk.ScrolledWindow(
            child=self.strip_box,
            vscrollbar_policy=Gtk.PolicyType.NEVER,
            hscrollbar_policy=Gtk.PolicyType.AUTOMATIC,
            css_classes=["gallery-strip"],
        )
        self.append(self.strip_scroll)

        self._buttons: list[Gtk.ToggleButton] = []
        self._syncing = False
        self._sel_id = pane.selection.connect("selection-changed", lambda *_: self._sync_selection())
        self._items_id = pane.model.connect("items-changed", lambda *_: GLib.idle_add(self._rebuild_strip))
        self.connect("destroy", lambda *_: self._cleanup())
        self._rebuild_strip()

    def _cleanup(self):
        for obj, hid in ((self.pane.selection, self._sel_id), (self.pane.model, self._items_id)):
            try:
                obj.disconnect(hid)
            except TypeError:
                pass

    def attach(self, _model):
        self._rebuild_strip()

    def focus(self):
        self.strip_scroll.grab_focus()

    def scroll_to(self, _pos: int):
        pass

    def _rebuild_strip(self):
        if self.get_root() is None and not self._buttons:
            pass
        while (c := self.strip_box.get_first_child()) is not None:
            self.strip_box.remove(c)
        self._buttons.clear()
        items = self.pane.model.items[:MAX_STRIP_ITEMS]
        for idx, rec in enumerate(items):
            btn = Gtk.ToggleButton(css_classes=["flat", "gallery-thumb"])
            col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, width_request=72)
            img = Gtk.Image(pixel_size=40)
            tex = icons.request_thumbnail(rec, 48, self.pane.model) if icons.thumbnails_wanted(rec) else None
            if tex is not None:
                img.set_from_paintable(tex)
            else:
                img.set_from_gicon(icons.gicon_for(rec))
            lbl = Gtk.Label(label=shown(rec.name), ellipsize=Pango.EllipsizeMode.END,
                            max_width_chars=10, css_classes=["caption"])
            col.append(img)
            col.append(lbl)
            btn.set_child(col)
            btn.connect("toggled", self._on_btn_toggled, idx)
            self.strip_box.append(btn)
            self._buttons.append(btn)
        if items and not self.pane.selected_recs():
            self.pane.selection.select_item(0, True)
        self._sync_selection()
        return False

    def _on_btn_toggled(self, btn: Gtk.ToggleButton, idx: int):
        if self._syncing:
            return
        if btn.get_active():
            self.pane.selection.select_item(idx, True)

    def _sync_selection(self):
        self._syncing = True
        sel = self.pane.selected_recs()
        rec: Optional[Rec] = sel[0] if sel else (self.pane.model.items[0] if self.pane.model.items else None)
        sel_idx = self.pane.model.index_of(rec) if rec is not None else -1
        for i, b in enumerate(self._buttons):
            b.set_active(i == sel_idx)
        self._syncing = False
        self._show_preview(rec)

    def _show_preview(self, rec: Optional[Rec]):
        if rec is None:
            self.picture.set_visible(False)
            self.icon.set_visible(False)
            self.name_lbl.set_text("")
            self.meta_lbl.set_text("")
            return
        self.name_lbl.set_text(shown(rec.name))
        parts = []
        if not rec.is_dir and rec.size is not None:
            parts.append(human_size(rec.size))
        if rec.mtime:
            parts.append(date_label(rec.mtime))
        self.meta_lbl.set_text("  ·  ".join(parts))
        ctype = rec.content_type or ""
        if rec.path and not rec.is_dir and ctype.startswith("image/") and os.path.isfile(rec.path):
            try:
                self.picture.set_file(Gio.File.new_for_path(rec.path))
                self.picture.set_visible(True)
                self.icon.set_visible(False)
                return
            except GLib.Error:
                pass
        self.picture.set_visible(False)
        self.icon.set_from_gicon(icons.gicon_for(rec))
        self.icon.set_visible(True)
