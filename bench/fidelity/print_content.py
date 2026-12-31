"""Check printed content, field values and list geometry with the PDF reader CI environment."""
from datetime import date
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import pymupdf
from pypdf import PdfReader


BASE = """<!doctype html><html lang=en><meta charset=utf-8><title>Print</title>
<style>@page{size:500pt 300pt;margin:32pt}body{margin:0;font:12pt Arial}</style>"""


class PrintContent(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name) / "sample.html"
        self.pdf = self.path.with_suffix(".pdf")

    def render(self, html, *, pagination="chromium"):
        self.path.write_text(BASE + html + "</html>", encoding="utf-8")
        subprocess.run([CLI, "render", self.path, "--quiet", "--pagination", pagination,
                        "-o", self.pdf], check=True, timeout=30)
        with pymupdf.open(self.pdf) as doc:
            self.pages = [page.get_text("words") for page in doc]
        return [w[4] for page in self.pages for w in page]

    def box(self, text):
        hits = [w[:4] for w in self.pages[0] if w[4] == text]
        self.assertEqual(len(hits), 1, (text, self.pages[0]))
        return hits[0]

    def diagnostics(self):
        raw = subprocess.check_output([CLI, "check", self.path, "--json",
                                       "--pagination", "chromium"], timeout=30)
        return [d["code"] for d in json.loads(raw)["diagnostics"]]

    def test_pdf_text_metrics(self):
        # Liberation Sans uses hhea for line metrics. The OS/2 typographic
        # values would move the top of each extracted word by over 2 pt.
        self.render('<p>Regular <strong>Bold</strong></p>')
        fonts = PdfReader(self.pdf).pages[0]["/Resources"]["/Font"]
        self.assertEqual(len(fonts), 2)
        for font in fonts.values():
            descendant = font.get_object()["/DescendantFonts"][0].get_object()
            descriptor = descendant["/FontDescriptor"]
            self.assertAlmostEqual(float(descriptor["/Ascent"]), 1854 * 1000 / 2048, places=3)
            self.assertAlmostEqual(float(descriptor["/Descent"]), -434 * 1000 / 2048, places=3)

    def test_visible_and_authored_hyphens(self):
        for width, expected in [
            (33, ["not‐", "with‐", "stand‐", "ing", "co\xad", "operate", "author‐", "mark", "acad‐", "emy"]),
            (280, ["notwithstanding", "cooperate", "author‐mark", "academy"]),
        ]:
            with self.subTest(width=width):
                html = (f'<style>p{{width:{width}pt;hyphens:auto;font:11pt serif}}</style>'
                        '<p>notwithstanding</p><p>co&shy;operate</p><p>author‐mark</p><p>academy</p>')
                self.assertEqual(self.render(html, pagination="smart"), expected)
                chromium = (["notwithstanding", "co\xad‐", "operate", "author‐", "mark", "academy"]
                            if width == 33 else ["notwithstanding", "co\xadoperate", "author‐mark", "academy"])
                self.assertEqual(self.render(html), chromium)

    def test_collapsed_space_between_inline_boxes(self):
        for family, em in [("Archivo", .209), ("serif", .25), ("monospace", 1233 / 2048),
                           ("Courier", 1229 / 2048),
                           ("sans-serif", 569 / 2048)]:
            with self.subTest(family=family):
                self.render(f'<div style="font:16pt {family};word-spacing:2pt">'
                            '<span style="display:inline-block;width:42pt">A</span>   '
                            '<span style="display:inline-block;width:42pt">B</span></div>')
                a, b = self.pages[0]
                self.assertEqual((a[4], b[4]), ("A", "B"))
                self.assertAlmostEqual(b[0] - a[0], 42 + 16 * em + 2, delta=.02)

    def test_authored_running_headers_survive_pagination(self):
        for mode in ("smart", "chromium"):
            with self.subTest(mode=mode):
                self.render('<style>@page{@top-left{content:element(label)}'
                            '@top-right{content:string(title)}}'
                            'header{position:running(label)}h2{string-set:title content()}'
                            'section{break-before:page}</style><header>Ledger</header>'
                            '<h2>Alpha</h2><section><h2>Beta</h2></section>', pagination=mode)
                self.assertEqual(len(self.pages), 2)
                for page, title in zip(self.pages, ["Alpha", "Beta"]):
                    self.assertCountEqual([w[4] for w in page], ["Ledger", title, title])
                    self.assertCountEqual([w[4] for w in page if w[1] < 32], ["Ledger", title])

    def test_print_keywords(self):
        for rule in ["display:NONE", "visibility:Hidden", "--Flow:NoNe;display:var(--Flow)"]:
            with self.subTest(rule=rule):
                self.assertEqual(self.render(
                    f"<style>@media print{{.omit{{{rule}}}}}</style>"
                    "<p>Public</p><p class=omit>Draft</p>"), ["Public"])
        self.render('<ol style="list-style-position:INSIDE"><li>A</ol>')
        upper = self.box("1.")
        self.render('<ol style="list-style-position:inside"><li>A</ol>')
        self.assertEqual(upper, self.box("1."))
        self.assertEqual(self.render('<input name=total value=42 style="display:NONE">'), [])
        self.assertFalse(PdfReader(self.pdf).get_fields())
        self.assertEqual(self.render('<div style="text-transform:UPPERCASE">Abc</div>'
                                     '<div style="break-before:PAGE">Next</div>'), ["ABC", "Next"])
        self.assertEqual(len(self.pages), 2)

    def test_generated_strings(self):
        for literal, expected in [('"ID/*42*/X"', ["ID/*42*/X"]), ('"{ID}"', ["{ID}"]),
                                  (r'"A \"quoted\" name"', ["A", '"quoted"', "name"]),
                                  (r"'It\'s /*X*/'", ["It's", "/*X*/"])]:
            with self.subTest(literal=literal):
                self.assertEqual(self.render(
                    f'<style>p::before{{content:{literal} " "}}/*real comment*/'
                    'p::after{content:" Done"}</style><p>Body</p>'), expected + ["Body", "Done"])

    def check_inputs(self, cases):
        for offset in range(0, len(cases), 8):
            batch = cases[offset:offset + 8]
            self.render("".join(f'<div><input name=f{i} type={kind} value="{raw}"></div>'
                                for i, (kind, raw, _) in enumerate(batch)))
            fields = PdfReader(self.pdf).get_fields() or {}
            for i, (kind, raw, valid) in enumerate(batch):
                with self.subTest(kind=kind, value=raw):
                    self.assertIn(f"f{i}", fields)
                    value = str(fields[f"f{i}"].get("/V", ""))
                    self.assertEqual(bool(value), valid, value)
                    if kind == "number":
                        self.assertEqual(value, raw if valid else "")

    def test_number_values(self):
        invalid = ["NaN", "abc", "12kg", "+5", "1.", "-", "1e", "Infinity", "2,000",
                   "1.e3", "1e999", " 5"]
        valid = ["-1", "0", "1.5", ".1", "2e3", "-.5E+2"]
        self.check_inputs([("number", v, False) for v in invalid] +
                          [("number", v, True) for v in valid])
        self.assertEqual(self.render('<input name=x type=number value="12kg">'), [])

    def test_calendar_values(self):
        cases = [("week", f"{year}-W{week}", week <= date(year, 12, 28).isocalendar().week)
                 for year in range(2000, 2031) for week in [52, 53]]
        for kind, invalid, valid in [
            ("date", ["0000-02-01", "1900-02-29", "2021-02-29", "2024-06-31"],
             ["2000-02-29", "2024-02-29", "0001-02-01"]),
            ("week", ["0000-W24", "2024-W00", "2024-W54"], ["2024-W01"]),
            ("month", ["0000-12", "2020-00", "2020-13"], ["2020-03"]),
            ("time", ["10:20:30.xyz", "10:20:30.", "10:20:30.0001", "10:20:30.1.2",
                      "10:20:60", "23:60", "24:00"], ["00:00", "12:05", "12:58:59", "21:00:05.123"]),
            ("datetime-local", ["0000-01-01T10:30", "2020-01-01T10:20:30.x", "2023-02-29T00:00"],
             ["2024-02-29T10:10"]),
        ]:
            cases.extend((kind, v, False) for v in invalid)
            cases.extend((kind, v, True) for v in valid)
        self.check_inputs(cases)

    def test_outside_preserves_line_width(self):
        self.render("<div>Reference</div>")
        left = self.box("Reference")[0]
        html = ('<div style="width:80pt"><ol style="padding:0;margin:0">' +
                "<li>Alpha Bravo X</li>" * 10 + "</ol></div>")
        words = self.render(html)
        self.assertEqual(len(self.pages), 1)
        self.assertEqual(words, ["Alpha", "Bravo", "X"] * 10)
        self.assertAlmostEqual(self.pages[0][0][0], left, delta=.1)
        # Smart pagination still uses the physical paper margin for the label.
        words = self.render(html, pagination="smart")
        self.assertEqual(len(self.pages), 1)
        self.assertEqual(words.count("X"), 10)
        self.assertAlmostEqual(next(w[0] for w in self.pages[0] if w[4] == "Alpha"), left, delta=.1)
        self.assertGreaterEqual(self.box("10.")[0], 0)

    def test_first_block_has_its_own_style(self):
        start = '<ol style="list-style-position:inside"><li>'
        self.assertCountEqual(self.render(start + '<p style="visibility:hidden">Hidden</p>'
                                          '<div>Text</div></li></ol>'), ["1.", "Text"])
        self.render(start + '<p style="font-size:30pt;color:red;margin:0">First</p></li></ol>')
        with pymupdf.open(self.pdf) as doc:
            spans = [span for block in doc[0].get_text("dict")["blocks"]
                     for line in block.get("lines", []) for span in line["spans"]]
        self.assertTrue(any(s["text"].strip() == "1." and s["color"] == 0
                            and abs(s["size"] - 12) < .1 for s in spans), spans)

    def test_list_item_counter(self):
        # Chromium resets the generated counter, not the native ol ordinal.
        for css, automatic, generated in [
            ("ol{counter-reset:list-item 6}", [1, 2, 3], [7, 8, 9]),
            ("li{counter-increment:list-item 2}", [2, 4, 6], [2, 4, 6]),
            ("li:nth-child(2){counter-set:list-item 20}", [1, 20, 21], [1, 20, 21]),
        ]:
            for marker in ["", 'li::marker{content:counter(list-item) ". "}']:
                with self.subTest(css=css, marker=marker):
                    self.render(f"<style>{css}{marker}</style><ol><li>A<li>B<li>C</ol>")
                    expected = generated if marker else automatic
                    for label, body in zip(expected, "ABC"):
                        self.assertAlmostEqual(self.box(f"{label}.")[1], self.box(body)[1], delta=1)

    def test_outside_generic_list_item(self):
        for tag in ["p", "div"]:
            for padding, marker in [(30, "0000."), (60, "10000.")]:
                with self.subTest(tag=tag, padding=padding):
                    self.render('<style>.row{display:list-item;list-style-type:decimal}'
                                '.row::marker{content:"10000. "}</style>'
                                f'<div style="padding-left:{padding}pt">'
                                f'<{tag} class=row>First</{tag}></div>')
                    self.assertLess(self.box(marker)[2], self.box("First")[0])
                    self.assertGreaterEqual(self.box(marker)[0], 0)

    def test_empty_items_occupy_a_line(self):
        for items in [("", "", "Last"), ("Top", "", "Last"), ("Top", "", "")]:
            with self.subTest(items=items):
                self.render("<ol>" + "".join(f"<li>{item}</li>" for item in items) + "</ol>")
                for n in [1, 2]:
                    self.assertLessEqual(self.box(f"{n}.")[3], self.box(f"{n+1}.")[1] + 1)

    def test_list_shorthand(self):
        self.render("<ol><li>A</li></ol>")
        body_start = self.box("A")[0]
        self.assertLess(self.box("1.")[2], body_start)
        for style in ["list-style:inside decimal", "list-style:decimal INSIDE",
                      "--Spec:decimal inside;list-style:var(--Spec)", "list-style-position:INSIDE"]:
            with self.subTest(style=style):
                self.render(f'<ol style="{style}"><li>A</li></ol>')
                self.assertAlmostEqual(self.box("1.")[0], body_start, delta=.5)
                self.assertLess(self.box("1.")[2], self.box("A")[0])

    def test_marker_none(self):
        for content in ["none", '""', "NONE"]:
            with self.subTest(content=content):
                self.assertEqual(self.render(f"<style>li::marker{{content:{content}}}</style>"
                                             "<ol><li>One<li>Two</ol>"), ["One", "Two"])
        self.assertIn("1.", self.render("<style>li::marker{content:normal}</style><ol><li>A</ol>"))

    def test_hidden_counter_diagnostics(self):
        style = ('<style>li::marker{content:counter(item) ". "}'
                 'ol{counter-reset:item}li{counter-increment:item}</style>')
        for extra in ["<li hidden>Skip", "<li style='display:none'>Skip", ""]:
            with self.subTest(extra=extra):
                words = self.render(style + f"<ol><li>One{extra}<li>Two</ol>"
                                    "<div hidden><ol><li>Skip</ol></div>")
                self.assertCountEqual(words, ["One", "Two", "1.", "2."])
                self.assertNotIn("unsupported_generated_content", self.diagnostics())
        self.render('<style>li::marker{content:counter(item, unknown)}</style><ol><li>A</ol>')
        self.assertIn("unsupported_generated_content", self.diagnostics())


if __name__ == "__main__":
    CLI = Path(sys.argv.pop(1)).resolve()
    unittest.main(verbosity=2)
