import json
import pathlib
import tempfile
import unittest

import sys

sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parent))
import build_corpus  # noqa: E402

HERE = pathlib.Path(__file__).resolve().parent


def build(out):
    return build_corpus.load(pathlib.Path(out))


class CorpusTest(unittest.TestCase):
    def test_every_fixture_exists_and_ids_are_unique(self):
        with tempfile.TemporaryDirectory() as out:
            fixtures = build(out)
            ids = [f["id"] for f in fixtures]
            self.assertEqual(len(ids), len(set(ids)), "duplicate fixture ids")
            self.assertTrue(fixtures)
            for f in fixtures:
                self.assertTrue(pathlib.Path(f["path"]).is_absolute(), f["id"])
                self.assertTrue(pathlib.Path(f["path"]).is_file(), f"{f['id']}: {f['path']}")
                if f["data"]:
                    self.assertTrue(pathlib.Path(f["data"]).is_file(), f["id"])
                if f["kind"] == "html":
                    self.assertTrue(f["chromium"], f"{f['id']} needs a Chromium reference")
                self.assertIn(f["kind"], ("json", "html", "template"))

    def test_expected_ids_present(self):
        with tempfile.TemporaryDirectory() as out:
            ids = {f["id"] for f in build(out)}
        for want in ("invoice-1", "invoice-6600", "report-240", "notice", "lease50", "table-80-rows",
                     "inline-image", "rtl-arabic-hebrew", "margin-boxes", "invoice-template"):
            self.assertIn(want, ids)

    def test_generation_is_deterministic(self):
        with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
            first, second = build(a), build(b)
            for x, y in zip(first, second):
                self.assertEqual(x["id"], y["id"])
                self.assertEqual(pathlib.Path(x["path"]).read_bytes(), pathlib.Path(y["path"]).read_bytes(), x["id"])

    def test_json_fixtures_parse(self):
        with tempfile.TemporaryDirectory() as out:
            for f in build(out):
                if f["kind"] in ("json", "template"):
                    json.loads(pathlib.Path(f["path"]).read_text(encoding="utf-8"))

    def test_new_html_fixtures_use_bundled_fonts_and_no_network(self):
        allowed = {"archivo", "liberation sans", "liberation serif", "liberation mono", "dejavu sans",
                   "sans-serif", "serif", "monospace", "inherit"}
        import re
        for path in (HERE / "fixtures" / "html").glob("*.html"):
            text = path.read_text(encoding="utf-8")
            self.assertNotRegex(text, r"(src|href)=[\"']https?:", path.name)
            for decl in re.findall(r"font-family:\s*([^;}]+)", text):
                for name in decl.split(","):
                    self.assertIn(name.strip().strip("'\"").lower(), allowed, f"{path.name}: {name}")


if __name__ == "__main__":
    unittest.main()
