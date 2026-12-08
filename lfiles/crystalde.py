"""Integrations for the CrystalDE desktop environment.

1. Dynamic Island progress updates over $XDG_RUNTIME_DIR/crystalde.sock (JSONL).
2. Launching crystal-term (with kitty fallback) in a target directory.
3. Setting wallpaper in ~/.config/crystalde/config.toml and triggering reload.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import socket
import subprocess
import threading
import time
import tomllib
import uuid
from typing import Optional

LARGE_OP_BYTES = 50 * 1024 * 1024  # 50 MB
LONG_OP_SECONDS = 1.5
WALLPAPER_EXTS = {".png", ".jpg", ".jpeg", ".webp"}


def socket_path() -> Optional[str]:
    """Return the CrystalDE Unix socket path, or None if unavailable."""
    runtime_dir = os.environ.get("XDG_RUNTIME_DIR")
    if not runtime_dir:
        return None
    return os.path.join(runtime_dir, "crystalde.sock")


def _send_raw(data: bytes, timeout: float = 0.25) -> None:
    """Send raw bytes to the CrystalDE socket, silently ignoring any error."""
    sock_file = socket_path()
    if not sock_file or not os.path.exists(sock_file):
        return
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.settimeout(timeout)
            sock.connect(sock_file)
            sock.sendall(data)
    except OSError:
        pass


def send_socket_line(line: str, background: bool = True) -> None:
    """Send a single newline-terminated command/JSONL line to CrystalDE."""
    if not line.endswith("\n"):
        line += "\n"
    data = line.encode("utf-8")
    if background:
        threading.Thread(target=_send_raw, args=(data,), daemon=True).start()
    else:
        _send_raw(data)


def send_jsonl(payload: dict, background: bool = True) -> None:
    """Serialize payload as a JSONL line and send it to CrystalDE."""
    try:
        line = json.dumps(payload, ensure_ascii=False, separators=(",", ":"))
    except (TypeError, ValueError):
        return
    send_socket_line(line, background=background)


class IslandProgress:
    """Report long (> 1.5 s) or large (> 50 MB) copy/move jobs to CrystalDE Dynamic Island."""

    def __init__(self, total_bytes: int, total_files: int, move: bool = False):
        self.op_id = f"lfiles-copy-{uuid.uuid4().hex[:8]}"
        self.total_bytes = max(total_bytes, 0)
        self.total_files = max(total_files, 1)
        self.move = move
        self.started = time.monotonic()
        self.active = self.total_bytes > LARGE_OP_BYTES
        self._last_sent = 0.0
        self._done = False

    def _title(self) -> str:
        return "Przenoszenie" if self.move else "Kopiowanie"

    def _done_title(self) -> str:
        return "Zakończono przenoszenie" if self.move else "Zakończono kopiowanie"

    def update(self, current_name: str, done_files: int, fraction: float, force: bool = False) -> None:
        """Emit a progress update if the operation qualifies for Dynamic Island."""
        if self._done:
            return
        now = time.monotonic()
        if not self.active:
            if now - self.started <= LONG_OP_SECONDS:
                return
            self.active = True
            force = True
        if not force and now - self._last_sent < 0.2:
            return
        self._last_sent = now
        shown_index = min(done_files + 1, self.total_files)
        name = current_name or "..."
        payload = {
            "op": "progress",
            "id": self.op_id,
            "title": self._title(),
            "subtitle": f"{name} ({shown_index}/{self.total_files})",
            "fraction": round(max(0.0, min(1.0, fraction)), 4),
            "icon": "folder-copy-symbolic",
        }
        send_jsonl(payload, background=False)

    def finish(self, summary: str) -> None:
        """Emit completion notification if progress was previously shown."""
        if self._done:
            return
        self._done = True
        if not self.active:
            return
        payload = {
            "op": "progress_done",
            "id": self.op_id,
            "title": self._done_title(),
            "subtitle": summary,
        }
        send_jsonl(payload, background=False)


def open_in_terminal(path: str) -> bool:
    """Open path in crystal-term, falling back to kitty if crystal-term is unavailable."""
    target = path if os.path.isdir(path) else (os.path.dirname(path) or os.path.expanduser("~"))
    crystal_term = shutil.which("crystal-term")
    if crystal_term:
        argv = [crystal_term, "--working-directory", target]
    else:
        kitty = shutil.which("kitty")
        if not kitty:
            return False
        argv = [kitty, "--directory", target]
    try:
        subprocess.Popen(argv, cwd=target, start_new_session=True)
        return True
    except OSError:
        return False


def open_in_editor(path: str, preferred: str = "") -> bool:
    """Open file in preferred or detected graphical/terminal editor."""
    if preferred and shutil.which(preferred.split()[0]):
        argv = preferred.split() + [path]
    else:
        editor = next(
            (e for e in ("zed", "code", "kate", "gnome-text-editor", "gedit", "mousepad", "geany")
             if shutil.which(e)),
            None,
        )
        if editor:
            argv = [editor, path]
        else:
            term = shutil.which("crystal-term") or shutil.which("kitty")
            cli_ed = os.environ.get("EDITOR") or next((e for e in ("nvim", "vim", "micro", "nano") if shutil.which(e)), "")
            if not term or not cli_ed:
                return False
            argv = [term, "-e", cli_ed, path]
    try:
        subprocess.Popen(argv, cwd=os.path.dirname(path) or None, start_new_session=True)
        return True
    except OSError:
        return False


def is_wallpaper_image(filename: str) -> bool:
    """Return True if filename has a supported wallpaper extension (png/jpg/webp)."""
    return os.path.splitext(filename)[1].lower() in WALLPAPER_EXTS


def _escape_toml_string(value: str) -> str:
    return value.replace("\\", "\\\\").replace('"', '\\"')


def update_crystalde_wallpaper_config(image_path: str, config_path: Optional[str] = None) -> str:
    """Set wallpaper = "<image_path>" in [general] of CrystalDE's config.toml."""
    if config_path is None:
        config_dir = os.path.join(os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config"), "crystalde")
        config_path = os.path.join(config_dir, "config.toml")
    else:
        config_dir = os.path.dirname(config_path)

    os.makedirs(config_dir, exist_ok=True)
    new_line = f'wallpaper = "{_escape_toml_string(image_path)}"'

    try:
        with open(config_path, encoding="utf-8") as fh:
            lines = fh.read().splitlines(keepends=True)
    except OSError:
        lines = []

    section_re = re.compile(r"^\s*\[([^\]]+)\]\s*(?:#.*)?$")
    wallpaper_re = re.compile(r"^\s*wallpaper\s*=")

    in_general = False
    general_start = -1
    general_end = len(lines)
    replaced = False

    for idx, line in enumerate(lines):
        m = section_re.match(line)
        if m:
            sec = m.group(1).strip()
            if in_general:
                general_end = idx
                break
            if sec == "general":
                in_general = True
                general_start = idx
            continue
        if in_general and wallpaper_re.match(line):
            ending = "\n" if line.endswith("\n") else ""
            lines[idx] = new_line + ending
            replaced = True
            break

    if not replaced:
        if general_start != -1:
            insert_at = general_end
            # Insert before trailing blank lines of [general] for neat formatting.
            while insert_at > general_start + 1 and not lines[insert_at - 1].strip():
                insert_at -= 1
            if insert_at > 0 and not lines[insert_at - 1].endswith("\n"):
                lines[insert_at - 1] += "\n"
            lines.insert(insert_at, new_line + "\n")
        else:
            prefix = ["[general]\n", new_line + "\n"]
            if lines:
                prefix.append("\n")
            lines = prefix + lines

    tmp = config_path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        fh.writelines(lines)
    os.replace(tmp, config_path)
    return config_path


def set_crystalde_wallpaper(image_path: str, config_path: Optional[str] = None) -> bool:
    """Update CrystalDE wallpaper config and send reload command over crystalde.sock."""
    try:
        update_crystalde_wallpaper_config(image_path, config_path=config_path)
    except OSError:
        return False
    send_socket_line("reload\n", background=True)
    send_island_toast("Tapeta CrystalDE", os.path.basename(image_path), icon="preferences-desktop-wallpaper-symbolic")
    return True


ACCENT_COLORS = {
    "indigo": "#6366f1",
    "blue": "#3584e4",
    "purple": "#9141ac",
    "pink": "#e66197",
    "red": "#e01b24",
    "orange": "#ff7800",
    "yellow": "#e5a50a",
    "green": "#33d17a",
    "teal": "#2ec27e",
    "slate": "#64748b",
}


def read_crystalde_theme(config_path: Optional[str] = None) -> dict:
    """Read color_scheme, accent, and glass settings from CrystalDE config.toml."""
    if config_path is None:
        config_dir = os.path.join(os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config"), "crystalde")
        config_path = os.path.join(config_dir, "config.toml")
    try:
        with open(config_path, "rb") as fh:
            data = tomllib.load(fh)
    except (OSError, tomllib.TOMLDecodeError):
        return {}
    gen = data.get("general", {}) if isinstance(data.get("general"), dict) else {}
    glass = data.get("glass", {}) if isinstance(data.get("glass"), dict) else {}
    return {
        "color_scheme": str(gen.get("color_scheme", "")).lower(),
        "accent": str(gen.get("accent", "")).lower(),
        "renderer_profile": str(gen.get("renderer_profile", "")).lower(),
        "tint_alpha": float(glass.get("tint_alpha", 0.72)) if isinstance(glass.get("tint_alpha"), (int, float)) else 0.72,
    }


def send_island_toast(title: str, subtitle: str = "", icon: str = "dialog-information-symbolic") -> None:
    """Send a short notification toast to CrystalDE Dynamic Island."""
    payload = {
        "op": "toast",
        "title": title,
        "subtitle": subtitle,
        "icon": icon,
    }
    send_jsonl(payload, background=True)


class JobIslandTracker:
    """Generic Dynamic Island progress reporter for non-fileops background jobs."""

    def __init__(self, title: str):
        self.op_id = f"lfiles-job-{uuid.uuid4().hex[:8]}"
        self.title = title
        self.started = time.monotonic()
        self.active = False
        self._last_sent = 0.0
        self._done = False

    def update(self, status: str, fraction: float) -> None:
        if self._done:
            return
        now = time.monotonic()
        if not self.active:
            if now - self.started <= LONG_OP_SECONDS:
                return
            self.active = True
        elif now - self._last_sent < 0.25:
            return
        self._last_sent = now
        send_jsonl({
            "op": "progress",
            "id": self.op_id,
            "title": self.title,
            "subtitle": status or "...",
            "fraction": round(max(0.0, min(1.0, fraction)), 4),
            "icon": "system-run-symbolic",
        }, background=True)

    def finish(self, state: str, status: str = "") -> None:
        if self._done:
            return
        self._done = True
        if not self.active:
            return
        title = self.title if state == "done" else f"{self.title} ({state})"
        send_jsonl({
            "op": "progress_done",
            "id": self.op_id,
            "title": title,
            "subtitle": status,
        }, background=True)
