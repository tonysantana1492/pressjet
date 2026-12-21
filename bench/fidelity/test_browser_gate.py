"""Unit tests for the HTTP print comparison."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import browser_gate as gate
import browser_load as load


class BrowserGate(unittest.TestCase):
    def test_check_and_render_use_the_same_pagination(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "sample.html"
            path.write_text("<p>Sample</p>")
            sent = []

            def post(route, data):
                sent.append((route, json.loads(data)["pagination"]))
                return b'{"ok":true,"pageCount":1}' if route == "check" else b"%PDF"

            with patch.object(gate.POPPLER, "pages", return_value=1), \
                 patch.object(gate.POPPLER, "text", return_value=["Sample"]), \
                 patch.object(gate, "thumbnail"), patch.object(gate, "similarity", return_value=1):
                self.assertTrue(gate.evaluate(path, path.with_suffix(".pdf"), path, post))
                self.assertTrue(gate.evaluate(path, path.with_suffix(".pdf"), path, post, "smart"))
            self.assertEqual(sent, [(route, mode) for mode in ("chromium", "smart")
                                    for route in ("check", "html")])

    def test_missing_extra_and_reordered_text(self):
        self.assertEqual(gate.word_error("A B", "B A", ""), 0)
        self.assertEqual(gate.word_error("A B", "A A", ""), .5)
        self.assertEqual(gate.word_error("A", "A B", ""), 1)
        self.assertEqual(gate.word_error("A logo", "A", '<img alt="logo">'), 0)
        self.assertEqual(gate.word_error("A logo logo", "A", '<img alt="logo">'), 1/3)

    def test_resident_set_counts_each_worker_once_and_handles_recycling(self):
        with tempfile.TemporaryDirectory() as root:
            proc = Path(root)
            for pid in ("1", "2", "3"):
                (proc / pid).mkdir()
                (proc / pid / "statm").write_text("500 256 20")
            for tid, children in [("1", "2"), ("4", "2 3 5")]:
                task = proc / "1" / "task" / tid
                task.mkdir(parents=True)
                (task / "children").write_text(children)
            with patch.object(load.os, "sysconf", return_value=4096, create=True):
                self.assertEqual(load.rss_mib(1, proc), 3)

    def test_local_ssim(self):
        white = gate.pixels.Image(32, 32, b"\xff" * 3072)
        black = gate.pixels.Image(32, 32, b"\0" * 3072)
        self.assertEqual(gate.similarity(white, white), 1)
        self.assertLess(gate.similarity(white, black), .01)

    def test_upstream_files_are_unmodified_and_no_database_documents_are_present(self):
        self.assertFalse(list(gate.CORPUS.rglob("dev_*.html")))
        for name, expected in json.loads((gate.CORPUS / "wpt.json").read_text()).items():
            data = (gate.CORPUS / Path(name).name).read_bytes()
            blob = b"blob " + str(len(data)).encode() + b"\0" + data
            self.assertEqual(hashlib.sha1(blob).hexdigest(), expected, name)
