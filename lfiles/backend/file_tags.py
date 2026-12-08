"""macOS Finder-style color tags for files and folders (~/.config/lfiles/tags.json)."""

from __future__ import annotations

import json
import os
from typing import Callable

from ..settings import CONFIG_DIR

TAGS = (
    ("red", "Czerwony", "#ff3b30"),
    ("orange", "Pomarańczowy", "#ff9500"),
    ("yellow", "Żółty", "#ffcc00"),
    ("green", "Zielony", "#34c759"),
    ("blue", "Niebieski", "#007aff"),
    ("purple", "Fioletowy", "#af52de"),
    ("gray", "Szary", "#8e8e93"),
)
TAG_MAP = {k: (label, color) for k, label, color in TAGS}
TAGS_FILE = os.path.join(CONFIG_DIR, "tags.json")
listeners: list[Callable[[], None]] = []

_cache: dict[str, list[str]] | None = None


def _load() -> dict[str, list[str]]:
    global _cache
    if _cache is not None:
        return _cache
    try:
        with open(TAGS_FILE, encoding="utf-8") as fh:
            raw = json.load(fh)
        _cache = {k: [t for t in v if t in TAG_MAP] for k, v in raw.items() if isinstance(v, list)}
    except (OSError, ValueError, TypeError):
        _cache = {}
    return _cache


def _save() -> None:
    data = _load()
    try:
        os.makedirs(CONFIG_DIR, exist_ok=True)
        tmp = TAGS_FILE + ".tmp"
        with open(tmp, "w", encoding="utf-8") as fh:
            json.dump(data, fh, indent=2, ensure_ascii=False)
        os.replace(tmp, TAGS_FILE)
    except OSError:
        pass
    for cb in list(listeners):
        try:
            cb()
        except Exception:
            pass


def get_tags(path: str) -> list[str]:
    if not path:
        return []
    return list(_load().get(path, ()))


def toggle_tag(paths: list[str], key: str) -> None:
    if key not in TAG_MAP or not paths:
        return
    data = _load()
    all_have = all(key in data.get(p, ()) for p in paths)
    for p in paths:
        cur = list(data.get(p, ()))
        if all_have:
            cur = [t for t in cur if t != key]
        elif key not in cur:
            cur.append(key)
        if cur:
            data[p] = cur
        else:
            data.pop(p, None)
    _save()


def clear_tags(paths: list[str]) -> None:
    data = _load()
    changed = False
    for p in paths:
        if p in data:
            data.pop(p, None)
            changed = True
    if changed:
        _save()


def paths_with_tag(key: str) -> list[str]:
    return [p for p, tags in _load().items() if key in tags and os.path.lexists(p)]
