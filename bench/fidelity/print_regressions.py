"""End-to-end print regressions. Run with python3 bench/fidelity/print_regressions.py ./pressjet."""

import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

from pixels import parse_bbox


BASE = """<!doctype html><meta charset=utf-8>
<style>@page{size:500pt 300pt;margin:32pt}body{margin:0;font:12pt Arial}</style>"""


def word(page, text):
    matches = [w for w in page if w[0] == text]
    if len(matches) != 1:
        raise AssertionError(f"Expected one {text!r} in {page!r}")
    return matches[0]


class PrintRegressions(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name) / "case.html"

    def render(self, html):
        self.path.write_text(BASE + html, encoding="utf-8")
        pdf = self.path.with_suffix(".pdf")
        subprocess.run([CLI, "render", self.path, "--pagination", "chromium", "--quiet",
                        "-o", pdf], check=True, timeout=30)
        bbox = subprocess.check_output(["pdftotext", "-bbox", pdf, "-"], timeout=30).decode()
        self.width = float(re.search(r'<page width="([^"]+)"', bbox)[1])
        return parse_bbox(bbox)

    def check(self, html):
        self.path.write_text(BASE + html, encoding="utf-8")
        result = subprocess.run([CLI, "check", self.path, "--pagination", "chromium", "--json"],
                                stdout=subprocess.PIPE, timeout=30)
        report = json.loads(result.stdout)
        self.assertEqual(result.returncode, 0 if report["ok"] else 1)
        return [d["code"] for d in report["diagnostics"]]

    def test_literal_at_signs(self):
        for suffix in ["", ";color:red"]:
            with self.subTest(suffix=suffix):
                page, = self.render('<style>p::before{content:"info@example.com "' + suffix +
                                    '}@media print{p::after{content:" @team"}}</style><p>Body')
                self.assertCountEqual([w[0] for w in page], ["info@example.com", "Body", "@team"])

    def test_page_priority(self):
        for margin in ["margin:40pt!important;margin-left:10pt",
                       "margin-left:40pt !IMPORTANT;margin:10pt"]:
            with self.subTest(margin=margin):
                page, = self.render("<style>@page{size:400pt 300pt!important;" + margin +
                                    "}@page{size:500pt 300pt;margin:5pt}</style>Body")
                self.assertAlmostEqual(self.width, 400, delta=0.1)
                self.assertAlmostEqual(word(page, "Body")[1], 39.75, delta=0.1)

    def test_marker_counters(self):
        cases = [
            ('li::marker{content:counter(list-item) ". "}',
             "<ol start=7><li>A<li value=20>B<li>C</ol>", ["7.", "8.", "9."]),
            ("", "<ol start=7><li>A<li value=20>B<li>C</ol>", ["7.", "20.", "21."]),
            ('ol{counter-reset:item 6}li{counter-increment:item}'
             'li::marker{content:"[" counter(item) "] "}',
             "<ol><li>A<li>B<li>C</ol>", ["[7]", "[8]", "[9]"]),
            ('li::marker{content:counters(list-item, ".") ". "}',
             "<ol start=4><li>A<ol><li>B</ol><li>C</ol>", ["4.", "4.1.", "5."]),
        ]
        for css, html, markers in cases:
            with self.subTest(css=css):
                page, = self.render(f"<style>{css}</style>{html}")
                self.assertCountEqual([w[0] for w in page], markers + ["A", "B", "C"])

    def test_inside_first_line_and_pagination(self):
        start = '<ol style="list-style-position:inside;margin:0" start=7>'
        page, = self.render(start + "<li><b>A</b><li>B</ol>")
        self.assertAlmostEqual(word(page, "7.")[2], word(page, "A")[2], delta=1)
        self.assertLess(word(page, "7.")[3], word(page, "A")[1])
        page, = self.render(start + "<li>Clause</li>" * 15 + "</ol>")
        self.assertEqual([w[0] for w in page].count("Clause"), 15)
        first, second = self.render(start + '<li>First<li style="break-before:page">Next</ol>')
        self.assertNotIn("8.", [w[0] for w in first])
        self.assertAlmostEqual(word(second, "8.")[2], word(second, "Next")[2], delta=1)

    def test_wide_labels(self):
        # Check the clipped suffix and the complete ordinal with room for it.
        for start, kind, full, clipped in [(10000, "1", "10000.", "0000."),
                                           (3888, "I", "MMMDCCCLXXXVIII.", "XVIII.")]:
            for padding, marker in [("", clipped), ("padding-left:150pt", full)]:
                with self.subTest(marker=marker):
                    page, = self.render(f'<ol start="{start}" type="{kind}" style="{padding}">'
                                        '<li>First<li>Next</ol>')
                    label = word(page, marker)
                    body = word(page, "First")
                    self.assertGreaterEqual(label[1], 0)
                    self.assertLess(label[3], body[1])
                    self.assertAlmostEqual(label[2], body[2], delta=1)
                    self.assertAlmostEqual(body[1], word(page, "Next")[1], delta=0.1)

    def test_rtl_start_side(self):
        for padding in ["", "padding-left:0;padding-right:35pt"]:
            with self.subTest(padding=padding):
                page, = self.render(f'<ol dir=rtl style="{padding}"><li>Alpha'
                                    '<ol dir=ltr start=2><li>Beta</ol></ol>')
                marker = next(w for w in page if "1" in w[0])
                self.assertGreater(marker[1], word(page, "Alpha")[3])
                self.assertLessEqual(marker[3], self.width)
                self.assertLess(word(page, "2.")[3], word(page, "Beta")[1])

    def test_direction_keywords(self):
        for direction in ["rtl", "RTL", "Rtl", "var(--Flow)"]:
            with self.subTest(direction=direction):
                page, = self.render(f'<table style="--Flow:RTL;direction:{direction};width:100%">'
                                    '<tr><td>AAA<td>BBB</table>')
                self.assertGreater(word(page, "AAA")[1], word(page, "BBB")[1])

    def test_float_paint_order(self):
        floating = ('<style>.f{float:right;width:100pt;height:40pt;background:#ede}'
                    '.c{clear:left;background:#efe}</style><div class=f>Float 6 right</div>')
        self.assertNotIn("covered_glyph", self.check(floating + '<p class=c>Short line.</p>'))
        fixture = Path(__file__).parent / "fixtures/html/float-clear.html"
        self.assertNotIn("covered_glyph", self.check(fixture.read_text(encoding="utf-8")))

    def test_opaque_overlay_still_covers_text(self):
        overlay = ('<div style="position:relative">Hidden<section style="position:absolute;'
                   'left:0;top:0;background:black;width:180pt;height:40pt"></section></div>')
        self.assertIn("covered_glyph", self.check(overlay))

    def test_zero_padding(self):
        page, = self.render('<ol style="list-style-type:decimal-leading-zero" start=-1>'
                            '<li>A<li>B<li>C<li value=9>D<li>E</ol>')
        self.assertCountEqual([w[0] for w in page],
                              ["-1.", "00.", "01.", "09.", "10.", "A", "B", "C", "D", "E"])

    def test_signed_reversed_reset(self):
        page, = self.render('<ol reversed><li>A<li hidden>B<li value="-2">C<li>D</ol>')
        self.assertCountEqual([w[0] for w in page], ["3.", "-2.", "-3.", "A", "C", "D"])


if __name__ == "__main__":
    CLI = Path(sys.argv.pop(1)).resolve()
    unittest.main(verbosity=2)
