"""Tests for CrystalDE integrations in LFiles."""

from __future__ import annotations

import json
import os
import socket
import tempfile
import threading
import unittest
from unittest import mock

from lfiles import APP_ID, APP_NAME, crystalde


class CrystalDEIntegrationTest(unittest.TestCase):
    def test_rebrand_constants(self):
        self.assertEqual(APP_NAME, "LFiles")
        self.assertEqual(APP_ID, "dev.crystalde.LFiles")

    def test_is_wallpaper_image(self):
        for name in ("a.png", "b.JPG", "c.jpeg", "d.webp"):
            self.assertTrue(crystalde.is_wallpaper_image(name), name)
        for name in ("a.txt", "b.pdf", "c.svg"):
            self.assertFalse(crystalde.is_wallpaper_image(name), name)

    def test_island_progress_skips_small_fast_ops(self):
        with tempfile.TemporaryDirectory() as d:
            sock_path = os.path.join(d, "crystalde.sock")
            with mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": d}):
                ip = crystalde.IslandProgress(1024, 1, move=False)
                ip.update("small.txt", 0, 0.5)
                ip.finish("1/1")
                self.assertFalse(ip.active)
                self.assertFalse(os.path.exists(sock_path))

    def test_island_progress_sends_jsonl_for_large_ops(self):
        with tempfile.TemporaryDirectory() as d:
            sock_path = os.path.join(d, "crystalde.sock")
            received: list[str] = []
            ready = threading.Event()

            def server():
                with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
                    srv.bind(sock_path)
                    srv.listen(4)
                    srv.settimeout(2.0)
                    ready.set()
                    for _ in range(2):
                        conn, _ = srv.accept()
                        with conn:
                            received.append(conn.recv(4096).decode("utf-8"))

            t = threading.Thread(target=server, daemon=True)
            t.start()
            ready.wait(timeout=2.0)

            with mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": d}):
                ip = crystalde.IslandProgress(60 * 1024 * 1024, 2, move=False)
                ip.update("big.iso", 0, 0.35, force=True)
                ip.finish("2/2 (60 MB)")

            t.join(timeout=2.0)
            self.assertEqual(len(received), 2)
            p1 = json.loads(received[0].strip())
            p2 = json.loads(received[1].strip())
            self.assertEqual(p1["op"], "progress")
            self.assertTrue(p1["id"].startswith("lfiles-copy-"))
            self.assertEqual(p1["title"], "Kopiowanie")
            self.assertEqual(p1["subtitle"], "big.iso (1/2)")
            self.assertAlmostEqual(p1["fraction"], 0.35)
            self.assertEqual(p1["icon"], "folder-copy-symbolic")
            self.assertEqual(p2["op"], "progress_done")
            self.assertEqual(p2["id"], p1["id"])
            self.assertEqual(p2["title"], "Zakończono kopiowanie")

    def test_island_progress_ignores_missing_socket(self):
        with tempfile.TemporaryDirectory() as d:
            with mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": d}):
                ip = crystalde.IslandProgress(60 * 1024 * 1024, 1)
                ip.update("big.iso", 0, 0.5, force=True)
                ip.finish("1/1")

    def test_open_in_terminal_prefers_crystal_term_then_kitty(self):
        with tempfile.TemporaryDirectory() as d:
            with mock.patch("shutil.which", side_effect=lambda x: "/usr/bin/crystal-term" if x == "crystal-term" else None):
                with mock.patch("subprocess.Popen") as popen:
                    self.assertTrue(crystalde.open_in_terminal(d))
                    popen.assert_called_once()
                    self.assertEqual(popen.call_args[0][0], ["/usr/bin/crystal-term", "--working-directory", d])

            with mock.patch("shutil.which", side_effect=lambda x: "/usr/bin/kitty" if x == "kitty" else None):
                with mock.patch("subprocess.Popen") as popen:
                    self.assertTrue(crystalde.open_in_terminal(d))
                    popen.assert_called_once()
                    self.assertEqual(popen.call_args[0][0], ["/usr/bin/kitty", "--directory", d])

    def test_update_wallpaper_config_and_reload(self):
        with tempfile.TemporaryDirectory() as d:
            cfg = os.path.join(d, "config.toml")
            with open(cfg, "w", encoding="utf-8") as fh:
                fh.write('[general]\ncolor_scheme = "dark"\n\n[glass]\ntint_alpha = 0.72\n')

            sock_path = os.path.join(d, "crystalde.sock")
            received: list[str] = []
            ready = threading.Event()

            def server():
                with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
                    srv.bind(sock_path)
                    srv.listen(1)
                    srv.settimeout(2.0)
                    ready.set()
                    conn, _ = srv.accept()
                    with conn:
                        received.append(conn.recv(1024).decode("utf-8"))

            t = threading.Thread(target=server, daemon=True)
            t.start()
            ready.wait(timeout=2.0)

            with mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": d}):
                self.assertTrue(crystalde.set_crystalde_wallpaper("/tmp/wall.png", config_path=cfg))
                # Update again to ensure existing key is replaced rather than duplicated.
                self.assertTrue(crystalde.set_crystalde_wallpaper("/tmp/wall2.webp", config_path=cfg))

            t.join(timeout=2.0)
            with open(cfg, encoding="utf-8") as fh:
                text = fh.read()
            self.assertIn('wallpaper = "/tmp/wall2.webp"', text)
            self.assertEqual(text.count("wallpaper ="), 1)
            self.assertIn("[glass]\ntint_alpha = 0.72", text)
            self.assertEqual(received[0], "reload\n")

    def test_read_crystalde_theme(self):
        with tempfile.TemporaryDirectory() as d:
            cfg = os.path.join(d, "config.toml")
            with open(cfg, "w", encoding="utf-8") as fh:
                fh.write('[general]\ncolor_scheme = "dark"\naccent = "indigo"\nrenderer_profile = "glass"\n[glass]\ntint_alpha = 0.68\n')
            theme = crystalde.read_crystalde_theme(cfg)
            self.assertEqual(theme["color_scheme"], "dark")
            self.assertEqual(theme["accent"], "indigo")
            self.assertEqual(theme["renderer_profile"], "glass")
            self.assertAlmostEqual(theme["tint_alpha"], 0.68)

    def test_open_in_editor(self):
        with tempfile.TemporaryDirectory() as d:
            f = os.path.join(d, "notes.txt")
            with mock.patch("shutil.which", side_effect=lambda x: "/usr/bin/zed" if x == "zed" else None):
                with mock.patch("subprocess.Popen") as popen:
                    self.assertTrue(crystalde.open_in_editor(f))
                    self.assertEqual(popen.call_args[0][0], ["zed", f])


if __name__ == "__main__":
    unittest.main()
