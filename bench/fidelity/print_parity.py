"""Print identical HTML in Chrome and PressJet and compare the resulting PDFs.

Run with the PDF reader CI dependencies and a local Chrome executable:
python bench/fidelity/print_parity.py ./pressjet /usr/bin/google-chrome
"""
from base64 import b64encode
from io import BytesIO
import json
from pathlib import Path
import sys
import unittest

from playwright.sync_api import sync_playwright
import pymupdf
from pypdf import PdfReader

from browser_gate import print_server


def printed_pages(pdf):
    # Markers may be emitted after the paragraph in a PDF content stream.
    # Read the visible lines top-to-bottom, then left-to-right within a line.
    with pymupdf.open(stream=pdf, filetype="pdf") as doc:
        pages = []
        for page in doc:
            words = sorted(page.get_text("words"), key=lambda w: w[1])
            lines = []
            for word in words:
                if not lines or word[1] - lines[-1][0][1] > 3:
                    lines.append([])
                lines[-1].append(word)
            pages.append([part for line in lines for word in sorted(line, key=lambda w: w[0])
                          for part in word[4].split()])
        return pages


class PrintParity(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.post = staticmethod(cls.enterClassContext(print_server(CLI)))
        driver = sync_playwright().start()
        cls.addClassCleanup(driver.stop)
        browser = driver.chromium.launch(executable_path=CHROME)
        cls.addClassCleanup(browser.close)
        print("Chromium print reference", browser.version, flush=True)
        cls.page = browser.new_page(locale="en-US")
        cls.page.route("**/*", lambda route: route.abort())
        cls.page.emulate_media(media="print")

    def compare(self, body, style="", *, forms=False, options=None, verify=None, emoji=False):
        html = ('<!doctype html><html lang=en><meta charset=utf-8><title>Print</title>'
                '<style>@page{margin:36pt}body{margin:0;font:12pt Arial}' + style +
                '</style><body>' + body + '</body></html>')
        self.page.set_content(html)
        if emoji:
            # The runner may lack color fonts. Only the reference browser needs
            # an explicit face. PressJet must find the glyph itself.
            font = Path(__file__).resolve().parents[2] / "crates/pressjet-engine/fonts/Transport.ttf"
            uri = "data:font/ttf;base64," + b64encode(font.read_bytes()).decode("ascii")
            self.page.add_style_tag(content="@font-face{font-family:Transport;src:url(" +
                                    uri + ")}body{font-family:Arial,Transport}")
            self.page.evaluate("document.fonts.ready")
        reference = self.page.pdf(print_background=True, **(options or {}))
        expected = printed_pages(reference)
        for mode in (["static", "fillable"] if forms else ["static"]):
            data = dict(version=1, html=html, forms=mode, pagination="chromium")
            if options:
                data["options"] = options
            payload = json.dumps(data).encode()
            info = json.loads(self.post("check", payload))
            self.assertTrue(info["ok"], info["diagnostics"])
            self.assertEqual(info["pageCount"], len(expected))
            pdf = self.post("html", payload)
            self.assertEqual(printed_pages(pdf), expected,
                             f"{mode} {style} {body[:200]}")
            if verify:
                with pymupdf.open(stream=reference, filetype="pdf") as chrome, \
                     pymupdf.open(stream=pdf, filetype="pdf") as actual:
                    verify(chrome[0], actual[0])
            if forms:
                fields = PdfReader(BytesIO(pdf)).get_fields() or {}
                inputs = self.page.locator("input").evaluate_all(
                    "els => els.filter(e => !['password','reset'].includes(e.type))"
                    ".map(e => [e.name, e.value])")
                expected_fields = dict(inputs) if mode == "fillable" else {}
                self.assertEqual(set(fields), set(expected_fields))
                for name, value in expected_fields.items():
                    self.assertEqual(fields[name]["/V"], value)

    def test_receipt(self):
        self.compare('<h1>Receipt</h1><p data-total="125.00">Amount </p>'
                     '<div style="display:/*print*/none">Internal discount 25.00</div>'
                     '<strong>Paid</strong><footer>Thank you</footer>',
                     'p::after{content:"$" ATTR(data-total)}'
                     'strong::before{content:"Unconfirmed ";display:none}')

    def test_native_ordinals(self):
        for attributes in ["", "start=4", "reversed"]:
            for operation in ["counter-reset", "counter-set"]:
                for value in [-2, 0, 4]:
                    with self.subTest(attributes=attributes, operation=operation, value=value):
                        self.compare(f"<ol {attributes}><li>A<li>B<li>C</ol>",
                                     f"ol{{{operation}:list-item {value}}}")

    def test_explicit_counters(self):
        for attributes in ["start=7", "reversed", "reversed start=10"]:
            for rule in ["", "li::marker", "li::before"]:
                with self.subTest(attributes=attributes, rule=rule):
                    style = "li{list-style:none}" if rule.endswith("before") else ""
                    if rule:
                        style += rule + '{content:counter(list-item) ". "}'
                    self.compare(f"<ol {attributes}><li>A<li value=20>B<li>C</ol>", style)

    def test_inline_comments(self):
        for rule in ["display:/*hidden*/none", "display:none/**/",
                     "/*reason*/display:none", "visibility:/**/hidden"]:
            with self.subTest(rule=rule):
                self.compare(f'<p style="{rule}">Internal</p><p>Visible</p>')

    def test_pseudo_visibility(self):
        for pseudo in ["::before", "::AFTER"]:
            for rule in ["display:none", "visibility:hidden",
                         "--visible:NONE;display:var(--visible)"]:
                with self.subTest(pseudo=pseudo, rule=rule):
                    self.compare("<p>Paid</p>", f'p{pseudo}{{content:"Draft";{rule}}}')

        self.compare("<ol><li>Visible</ol>", 'li::marker{content:"ABC ";display:none}')

    def test_generated_values(self):
        for expression in ['var(--Price)', 'var(--missing,"$250.00")', 'ATTR(data-total)',
                           'var(--Price, "wrong")', '"var(--Price)"']:
            with self.subTest(expression=expression):
                self.compare('<p data-total="$250.00">Total </p>',
                             ':root{--Price:"$250.00"}p::AFTER{content:' + expression + '}')
        self.compare('<p>First</p><p>Second</p>',
                     'p{--price:"1"}p::after{content:var(--price)}p:last-child::after{--price:"2"}')

    def test_print_conditions(self):
        for query in ["(min-width:9000px)", "print and (min-width:9000px)",
                      "not all and (min-width:9000px)", "print and (max-width:9000px)",
                      "screen, print", "only print", "not print", "screen",
                      "(min-height:10in) and (orientation:portrait)"]:
            with self.subTest(query=query):
                self.compare("<h1>Invoice</h1><p>Refund due 45.00</p>",
                             "@media " + query + "{p{display:none}}")
        self.compare("<h1>Landscape</h1><p>Portrait only</p>",
                     "@media (orientation:landscape){p{display:none}}", options={"landscape": True})

    def test_input_values(self):
        for attrs, raw in [("text", "AB&#10;123"), ("tel", "1&#13;2&#10;3"),
                           ("email", "  person@example.org  "), ("url", " https://example.org  "),
                           ("email multiple", "first@example.org, second@example.org")]:
            with self.subTest(attrs=attrs):
                self.compare(f'<input style="width:385pt" name=ref type={attrs} value="{raw}">',
                             forms=True)

    def test_time_precision(self):
        for step in ["", "step=1", "step=0.001"]:
            with self.subTest(step=step):
                self.compare("".join(f'<p><input type=time {step} value="{v}"></p>' for v in
                                     ["", "14:15", "14:15:00", "14:15:45", "14:15:45.1",
                                      "14:15:45.101", "14:15:45.900"]))
        self.compare('<input type=datetime-local value="2024-01-01T12:05:03.1">')

    def test_list_keywords(self):
        for kind in ["UPPER-ROMAN", "Upper-Roman", "UPPER-ALPHA", "LOWER-ALPHA"]:
            with self.subTest(kind=kind):
                self.compare("<ol><li>Apple<li>Berry</ol>", f"ol{{list-style-type:{kind}}}")

    def test_escapes(self):
        self.compare(r'<div style="display:n\6f ne">Private</div><p>Public</p>')
        self.compare("<div>Private</div><p>Public</p>", r"div{display:n\6f ne}")
        self.compare("<p>Body</p>", 'p::before{content:"B\\41\tR "}')

    def aligned(self, chrome, actual, *labels):
        def start(page, label):
            return next(w[0] for w in page.get_text("words") if w[4] == label)
        for label in labels:
            self.assertAlmostEqual(start(chrome, label), start(actual, label), delta=.75)

    def test_outside_markers_at_print_edge(self):
        for attributes in ("", "start=10000", "type=I start=3888"):
            for margin in (0, 8, 32, 60):
                with self.subTest(attributes=attributes, margin=margin):
                    self.compare(f"<ol {attributes}><li>Alpha Bravo X<li>Second</ol>",
                                 "@page{margin:%dpt}ol{padding:0;margin:0;width:100pt}" % margin,
                                 verify=lambda a, b: self.aligned(a, b, "Alpha", "Second"))
        self.compare("<div><ol><li>Inset</ol></div>",
                     "div{padding-left:40pt}ol{padding:0;margin:0}")

    def test_inside_bullets_are_shapes(self):
        def verify(chrome, actual):
            self.aligned(chrome, actual, "Alpha", "Beta", "Gamma")
            self.assertEqual(len(actual.get_drawings()), 3)
        self.compare('<ol style="list-style:inside"><li>Alpha<li>Beta<li>Gamma</ol>',
                     verify=verify)

    def test_reset_and_button(self):
        self.compare('<input name=r type=reset value="Reset"><button>Confirm</button>',
                     forms=True, verify=lambda a, b: self.aligned(a, b, "Reset", "Confirm"))
        self.compare('<input type=RESET><input type=reset value="Clear">', forms=True)

    def test_password_is_masked_without_a_widget(self):
        def verify(chrome, actual):
            self.assertIn("•••••••", actual.get_text())
            self.assertNotIn("Private", actual.get_text())
            self.aligned(chrome, actual, "After")
        self.compare('<input name=field type=password value="Private"><p>After</p>',
                     forms=True, verify=verify)
        self.compare('<input type=PASSWORD value="a&#10;b"><input name=public value=OK>',
                     forms=True)

    def test_body_and_margin_page_counters(self):
        self.compare("<p>Body</p>", 'p::before{content:"p" counter(page) " of " '
                     'counter(pages) " "}p::after{content:" End"}')
        self.compare("<p>First</p><p>Next</p>", 'p+p{break-before:page}'
                     '@page{@bottom-center{content:counter(page) "/" counter(pages)}}')

    def test_color_symbol_fallback(self):
        def verify(chrome, actual):
            self.assertIn("🚀", actual.get_text())
            # A correct Unicode mapping alone could still paint a blank box.
            pixels = actual.get_pixmap().samples
            self.assertTrue(any(max(rgb) - min(rgb) > 40 for rgb in
                                zip(pixels[::3], pixels[1::3], pixels[2::3])))
        self.compare("<p>Body</p>", r'p::before{content:"\1F680  42 "}p::after{content:" End"}',
                     verify=verify, emoji=True)
        self.compare("<p>🚲 🚆</p>", emoji=True)

    def test_multipage_invoice(self):
        rows = "".join(f"<tr><td>TX{i:04}</td><td>USD {i}.00</td></tr>" for i in range(1, 101))
        self.compare("<table><thead><tr><th>Ref</th><th>Price</th></tr></thead>"
                     f"<tbody>{rows}</tbody></table><p>Balance </p>",
                     'table{border-collapse:collapse;width:100%}td,th{height:24pt;padding:0}'
                     'p{--total:"5050.00"}p::after{content:var(--total)}')


if __name__ == "__main__":
    CLI = Path(sys.argv.pop(1)).resolve()
    CHROME = str(Path(sys.argv.pop(1)).absolute())
    unittest.main(verbosity=2)
