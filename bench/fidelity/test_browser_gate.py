"""Unit tests for the HTTP print comparison."""
import hashlib
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import browser_gate as gate


class BrowserGate(unittest.TestCase):
    def test_missing_extra_and_reordered_text(self):
        self.assertEqual(gate.word_error("A B", "B A", ""), 0)
        self.assertEqual(gate.word_error("A B", "A A", ""), .5)
        self.assertEqual(gate.word_error("A", "A B", ""), 1)
        self.assertEqual(gate.word_error("A logo", "A", '<img alt="logo">'), 0)
        self.assertEqual(gate.word_error("A logo logo", "A", '<img alt="logo">'), 1/3)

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
