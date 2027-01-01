"""Print identical HTML in Chrome and PressJet and compare the resulting PDFs.

Run with the PDF reader CI dependencies and a local Chrome executable:
python bench/fidelity/print_parity.py ./pressjet /usr/bin/google-chrome
"""
from base64 import b64encode
from io import BytesIO
from itertools import product
import json
import os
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
        driver = cls.driver = sync_playwright().start()
        cls.addClassCleanup(driver.stop)
        browser = driver.chromium.launch(executable_path=CHROME)
        cls.addClassCleanup(browser.close)
        print("Chromium print reference", browser.version, flush=True)
        cls.page = browser.new_page(locale="en-US")
        cls.page.route("**/*", lambda route: route.abort())
        cls.page.emulate_media(media="print")

    def compare(self, body, style="", *, forms=False, options=None, verify=None, emoji=False,
                fields=None, choices=None, readonly=None):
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
        reference = self.page.pdf(print_background=True, prefer_css_page_size=True, **(options or {}))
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
                widgets = PdfReader(BytesIO(pdf)).get_fields() or {}
                inputs = self.page.locator("input").evaluate_all(
                    "els => els.filter(e => !['password','reset'].includes(e.type))"
                    ".map(e => [e.name, e.value])")
                expected_fields = (dict(inputs) if fields is None else fields) if mode == "fillable" else {}
                self.assertEqual(set(widgets), set(expected_fields))
                if readonly is not None:
                    self.assertEqual({key for key, f in widgets.items() if f.get("/Ff", 0) & 1},
                                     readonly if mode == "fillable" else set())
                for name, value in expected_fields.items():
                    if value is None:
                        self.assertNotIn("/V", widgets[name])
                    else:
                        self.assertEqual(widgets[name]["/V"], value)
                    if choices and name in choices:
                        self.assertEqual(widgets[name]["/Opt"], choices[name])

    def test_print_visibility_cascade(self):
        for rule in ("visibility:collapse", "visibility:hidden;visibility:notreal!important",
                     "display:none;display:run-in", "content-visibility:hidden", "opacity:0",
                     "opacity:0%", "--a:0;opacity:var(--a)"):
            with self.subTest(rule=rule):
                self.compare(f'<div>Printed</div><div style="{rule}">Private</div><div>End</div>',
                             forms=True, verify=self.near_text("End"))
        def no_ink(chrome, actual):
            self.near_text("After")(chrome, actual)
            for page in [chrome, actual]:
                area = pymupdf.Rect(40, 56, 88, 63)
                region = page.get_pixmap(clip=area, colorspace=pymupdf.csGRAY)
                self.assertGreater(min(region.samples), 240)

        for html in ('<input name=ref style="opacity:0" value="Internal">',
                     '<div style="opacity:0"><span style="visibility:visible">Hidden</span>'
                     '<input name=ref value="Internal"></div>'):
            self.compare("<div>Before</div>" + html + "<div>After</div>",
                         forms=True, fields={}, verify=no_ink)

    def test_print_device_and_ranges(self):
        for condition in ["(min-resolution:72dpi)", "(max-resolution:72dpi)",
                          "(resolution:300dpi)", "(max-resolution:2dppx)",
                          "(prefers-color-scheme:light)", "(prefers-color-scheme:dark)",
                          "((color))", "(width > 200px)", "(width <= 200px)",
                          "(200px < width < 1800px)", "(1800px >= width > 200px)",
                          "(3000px < height < 4000px)", "(height >= 20pt) and (color)"]:
            with self.subTest(condition=condition):
                self.compare('<div>Printed</div><div class="internal">Private</div>',
                             '@media ' + condition + '{.internal{display:none}}', forms=True)

    def test_generated_lines_and_case(self):
        for css in ['p::before{content:"Open";display:block}',
                    'p::after{content:"Close";display:block}',
                    'p::before{content:"Open ";opacity:0}',
                    'p::before{content:"Open ";text-transform:uppercase}',
                    r'p::before{content:"Open\A ";white-space:pre}']:
            with self.subTest(css=css):
                self.compare("<p>Receipt</p>", "body{line-height:16pt}" + css,
                             forms=True, verify=self.near_text("Receipt"))
        for css in ["button{text-transform:uppercase}",
                    'button{display:flex}button::after{content:" later"}']:
            self.compare("<button disabled>Pay</button><div>Close</div>", css, forms=True)
        for body in ['<input type=submit value="Print&#10;now">',
                     '<input type=file name=ref value="/private/path">',
                     '<input type=file multiple name=ref>']:
            self.compare("<div>Before</div>" + body + "<div>After</div>", forms=True, fields={})

    def test_choice_value_and_group_rows(self):
        for attr in ("disabled", "disabled selected", 'label=""', 'label="" selected'):
            for expanded in (False, True):
                with self.subTest(attr=attr, expanded=expanded):
                    selected = "selected" in attr
                    expected = (["b"] if selected else None) if expanded else ("b" if selected else "a")
                    kind = "multiple size=4" if expanded else ""
                    self.compare(f'<select name=city {kind}><option value=a>Alpha</option>'
                                 f'<option value=b {attr}>Beta</option>'
                                 '<option value=g>Gamma</option></select><div>End</div>',
                                 forms=True, fields={"city": expected},
                                 readonly={"city"} if "disabled" in attr and (expanded or selected) else set())
        for attr in ["", "disabled", 'style="visibility:hidden"']:
            choices = '<optgroup label="North" ' + attr + '><option selected>Miami</option>' \
                      '<option>Tampa</option></optgroup><option>Boston</option>'
            self.compare('<select name=city multiple size=6>' + choices + '</select>', forms=True,
                         fields={"city": None if "hidden" in attr else ["Miami"]},
                         readonly={"city"} if attr == "disabled" else set(),
                         verify=self.near_text("Boston"))
            self.compare('<select name=city>' + choices + '</select>', forms=True,
                         fields={"city": "Miami"}, readonly={"city"} if attr == "disabled" else set())

    def test_disabled_fieldset_and_legend(self):
        html = ('<!doctype html><fieldset disabled><legend><input name=a value=Open></legend>'
                '<div><input name=b value=Locked></div><legend><input name=c value=Locked></legend>'
                '<fieldset><legend><input name=d value=Locked></legend></fieldset></fieldset>'
                '<input name=e readonly value=Locked><input name=f value=Open>')
        pdf = self.post("html", json.dumps(dict(version=1, html=html, forms="fillable",
                                                pagination="chromium")).encode())
        fields = PdfReader(BytesIO(pdf)).get_fields()
        self.assertEqual({key: (f["/V"], f.get("/Ff", 0) & 1) for key, f in fields.items()},
                         {key: (("Open", 0) if key in "af" else ("Locked", 1)) for key in "abcdef"})

    def test_single_line_clip(self):
        self.compare('<div>Before</div><input name=ref style="width:48pt" '
                     'value="A long field with extra words"><div>After</div>',
                     "body{line-height:16pt}", forms=True, verify=self.near_text("field"))

    def test_print_coordinates(self):
        # Each label appears exactly once. Compare word origins as well as the
        # page tokens, including the editable appearance of a one-row control.
        def verify(chrome, actual):
            def origins(page):
                return {word[4]: word[:2] for word in page.get_text("words")}
            want, got = origins(chrome), origins(actual)
            self.assertTrue(want)
            self.assertEqual(want.keys(), got.keys())
            for word in want:
                for a, b in zip(want[word], got[word]):
                    self.assertAlmostEqual(a, b, delta=1, msg=word)

        sheet = "@page{size:540pt 320pt;margin:30pt}"
        for size, height, rows in product((9, 10.5, 12, 14), (1, 1.35, 1.7, 2), (1, 2, 3, 5)):
            with self.subTest(size=size, height=height, rows=rows):
                self.compare(f'<main style="font:{size}pt/{height} Arial"><div>Before</div>'
                             f'<textarea rows="{rows}" name="item">Value</textarea><div>After</div></main>',
                             sheet, forms=True, verify=verify, fields={"item": "Value"})
        for family, size, width, gap in product(("serif", "Arial", "monospace"), (9, 11, 13, 15),
                                                (41, 53), (0, 2)):
            with self.subTest(family=family, size=size, width=width, gap=gap):
                boxes = " ".join(f'<span style="display:inline-block;width:{width}pt">{c}</span>'
                                 for c in "ABCD")
                self.compare(f'<main style="font:{size}pt {family};word-spacing:{gap}pt">{boxes}</main>',
                             sheet, forms=True, verify=verify)
        for width, padding, size in product((180, 250, 400, 440), (1, 2, 5, 7), (10, 11, 12)):
            with self.subTest(width=width, padding=padding, size=size):
                self.compare('<table><tr><td>First</td><td>Last</td><td>Sum</td></tr>'
                             '<tr><td colspan=2>Blue almonds</td><td>42</td></tr></table>',
                             sheet + f'table{{width:{width}pt;border-collapse:collapse;font:{size}px Arial}}'
                             f'td{{border:1px solid;padding:{padding}px}}', forms=True, verify=verify)

    def test_textarea_visible_rows_and_full_value(self):
        # Keep partially visible ascenders at their original positions, but
        # don't emit entirely clipped letters or a later row in the appearance.
        for edge in ("Three", "XYZ", "Hill", "light"):
            value = f"One\nTwo\n{edge}\nHidden"
            html = ('<!doctype html><style>@page{margin:36pt}body{margin:0;font:12pt/16pt Arial}</style>'
                    f'<div>Before</div><textarea name=ref rows=2>{value}</textarea><div>After</div>')
            self.page.set_content(html)
            reference = self.page.pdf(print_background=True, prefer_css_page_size=True)
            for mode in ["static", "fillable"]:
                with self.subTest(mode=mode, edge=edge):
                    pdf = self.post("html", json.dumps(dict(version=1, html=html, forms=mode,
                                                            pagination="chromium")).encode())
                    self.assertEqual(printed_pages(pdf), printed_pages(reference))
                    with pymupdf.open(stream=reference, filetype="pdf") as chrome, \
                         pymupdf.open(stream=pdf, filetype="pdf") as actual:
                        for word in ["One", "Two", "After"]:
                            self.near_text(word)(chrome[0], actual[0])
                        self.assertNotIn("Hidden", actual[0].get_text())
                    reader = PdfReader(BytesIO(pdf))
                    fields = reader.get_fields() or {}
                    if mode == "fillable":
                        self.assertEqual(fields["ref"]["/V"].splitlines(), value.splitlines())
                        annotation = reader.pages[0]["/Annots"][0].get_object()
                        appearance = annotation["/AP"]["/N"].get_data()
                        self.assertNotIn(b"Hidden", appearance)
                        self.assertNotIn(edge.encode(), appearance)
                    else:
                        self.assertFalse(fields)

    def test_conditional_width_rebreaks_continuation(self):
        body = "<div>" + " ".join(f"Line{i:03}" for i in range(1, 201)) + "</div>"
        style = "@page{size:480pt 300pt}body{line-height:16pt}"
        for selector, widths in [("first", (5, 36, 48, 64, 80, 96, 110, 128, 144, 160)),
                                 ("right", (110,)), ("left", (110,))]:
            for width in widths:
                with self.subTest(selector=selector, width=width):
                    def verify(chrome, actual):
                        for i in range(len(chrome.parent)):
                            first = chrome.parent[i].get_text("words")[0][4]
                            self.near_text(first)(chrome.parent[i], actual.parent[i])
                        self.near_text("Line155")(chrome.parent[1], actual.parent[1])
                    self.compare(body, style + f"@page:{selector}{{margin-left:{width}pt}}",
                                 forms=True, verify=verify)

    def test_cell_minimum_across_page_breaks(self):
        rows = "".join(f"<tr><td>Item{i:02}</td><td>{100+i}.25</td></tr>" for i in range(1, 24))
        self.compare("<table><thead><tr><th>Product</th><th>Cost</th></tr></thead>"
                     f"<tbody>{rows}</tbody><tfoot><tr><td>Total</td><td>2575.75</td></tr>"
                     "</tfoot></table>", "@page{size:480pt 300pt}body{line-height:16pt}"
                     "table{width:100%}td,th{height:48pt}tr{height:auto}", forms=True)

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

    def test_hidden_options(self):
        for attr in ["hidden", 'style="display:none"', 'style="visibility:hidden"']:
            with self.subTest(attr=attr):
                self.compare('<select name=choice multiple size=3>'
                             '<option selected value=a>First</option>'
                             f'<option {attr} selected value=b>Secret</option>'
                             '<option value=c>Third</option></select>',
                             forms=True, fields={"choice": ["a"]}, verify=self.near_text("Third"),
                             choices={"choice": [["a", "First"], ["c", "Third"]]})
        self.compare('<select name=choice multiple><option hidden>Secret</option></select>'
                     '<div>End</div>', forms=True, fields={})

    def test_print_cascade(self):
        for invalid in ["nope", "block flex grid", "unknown!important"]:
            self.compare('<p>Public</p><p style="display:none;display:' + invalid +
                         '">Internal</p>')
        for condition in ["(color)", "(color:8)", "(min-color:1)", "(max-color:7)",
                          "print and (min-color:9)"]:
            with self.subTest(condition=condition):
                self.compare("<p>Public</p><div>Internal</div>",
                             "@media " + condition + "{div{display:none}}")

    def test_print_button_labels(self):
        for kind in ["submit", "button"]:
            for value in ["", ' value=""', ' value="Pay"']:
                with self.subTest(kind=kind, value=value):
                    self.compare(f'<div>Form</div><input type={kind}{value}><div>End</div>',
                                 forms=True, fields={})
        for label in ["Pay", "<b>Pay</b>"]:
            for rule in ['button::before{content:"Please "}', 'button::after{content:" today"}']:
                self.compare(f"<button>{label}</button>", rule, forms=True, fields={})

    def test_calendar_fields(self):
        for kind, value, shown in [("date", "0001-02-01", "02/01/0001"),
                                   ("week", "2024-W01", "Week 01, 2024"),
                                   ("time", "13:05:08.120", "01:05:08.120 PM"),
                                   ("datetime-local", "2024-01-01T12:05:03.1",
                                    "01/01/2024, 12:05:03.100 PM")]:
            with self.subTest(kind=kind):
                self.compare(f'<input name=calendar type={kind} value="{value}">',
                             forms=True, fields={"calendar": shown},
                             verify=self.near_text(shown.split()[-1]))

    def near_text(self, label):
        def verify(chrome, actual):
            def start(page):
                return next(w[:2] for w in page.get_text("words", delimiters="\u00a0\u202f\u2009")
                            if w[4] == label)
            for a, b in zip(start(chrome), start(actual)):
                self.assertAlmostEqual(a, b, delta=4, msg=label)
        return verify

    def test_reserved_space(self):
        self.compare("<p>Body</p>", 'p::before{content:"Start ";visibility:hidden}',
                     verify=self.near_text("Body"))
        self.compare('<ol><li><span></span><p>First</p></li><li>Next</li></ol>',
                     "ol{list-style-position:inside}p{font-size:20pt}",
                     verify=self.near_text("First"))
        self.compare('<div>Start</div><textarea name=t style="visibility:hidden">'
                     'Private</textarea><div>After</div>', forms=True, fields={},
                     verify=self.near_text("After"))
        for rows in [1, 2, 4]:
            self.compare(f'Comment <textarea name=t rows={rows}>Notes</textarea>', forms=True,
                         fields={"t": "Notes"}, verify=self.near_text("Comment"))

    def test_print_only_controls(self):
        def verify(chrome, actual):
            self.near_text("End")(chrome, actual)
            pixmap = actual.get_pixmap()
            data = pixmap.samples
            self.assertTrue(any(max(rgb) - min(rgb) > 60 for rgb in
                                zip(data[::3], data[1::3], data[2::3])))
        for attr in ['type=color value="#ff0000"', 'type=range value=15']:
            with self.subTest(attr=attr):
                self.compare(f"<div>Start</div><input name=x {attr}><div>End</div>",
                             forms=True, fields={}, verify=verify)

    def test_wide_outside_labels(self):
        for attr in ['start=3888 type=I', 'start=3888 type=I style="padding-left:150pt"',
                     'start=10000', 'start=10000 style="display:flex;flex-direction:column"',
                     'dir=rtl start=10000', 'dir=rtl style="margin:0;padding:0"']:
            self.compare(f'<ol {attr}><li>One<li>Two</ol>')
        for marker in ["Quarter 1: ", "10000. "]:
            self.compare("<ol><li>One<li>Two</ol>", 'li::marker{content:"' + marker + '"}')
        for tag in ["p", "div"]:
            self.compare(f'<div style="padding-left:30pt"><{tag} class=row>First</{tag}></div>',
                         '.row{display:list-item;list-style-type:decimal}'
                         '.row::marker{content:"10000. "}')

    def test_fragmented_ledger(self):
        rows = "".join(f"<tr><td>ID{i}</td><td>{100+i}.25</td></tr>" for i in range(1, 24))
        table = ("<table><thead><tr><th>Account</th><th>Balance</th></tr></thead>"
                 f"<tbody>{rows}</tbody><tfoot><tr><td>Total</td><td>2575.75</td></tr>"
                 "</tfoot></table>")
        for height in ["28pt", "36pt", "40pt", "44pt", "48pt", "52pt", "56pt", "60pt",
                       "48pt;break-inside:avoid"]:
            with self.subTest(height=height):
                self.compare(table, "@page{size:480pt 300pt}body{line-height:16pt}"
                             "table{width:100%}tr{height:" + height + "}",
                             verify=self.near_text("ID2"))

    def test_first_page_inset(self):
        def verify(chrome, actual):
            for page, label in enumerate(["First", "Second"]):
                self.aligned(chrome.parent[page], actual.parent[page], label)
        self.compare("<div>First</div><div>Second</div>",
                     "@page:first{margin-left:48pt!important}@page{margin-left:12pt!important}"
                     "div+div{break-before:page}", verify=verify)

    def test_adjacent_calendar_controls(self):
        self.compare('<input type=time value="14:30:15"><input type=time value="23:59">'
                     '<input type=time value="24:01">', verify=self.near_text("--:--"))

    def test_fragmented_sections(self):
        sections = "".join("<section>" + "".join(f"P{i}L{j}<br>" for j in range(1, 6)) +
                           "</section>" for i in range(1, 7))
        body = "<header>Contract</header>" + sections
        style = "@page{size:480pt 300pt}body{line-height:16pt}"
        for n in range(1, 5):
            with self.subTest(lines=n):
                self.compare(body, style + f"section{{orphans:{n};widows:{n}}}")
        for y in [0, -8, -28]:
            with self.subTest(top=y):
                self.compare(body, style + f"header{{position:fixed;top:{y}pt}}",
                             verify=self.near_text("Contract"))

    def test_print_edges(self):
        from print_edges import documents

        inputs = documents()
        self.assertEqual(len(inputs), 813)
        for case, (_, html, options) in inputs.items():
            self.page.set_content(html)
            settings = {("page_ranges" if k == "pageRanges" else k): v
                        for k, v in options.items()}
            reference = self.page.pdf(print_background=True, prefer_css_page_size=True, **settings)
            expected = printed_pages(reference)
            with pymupdf.open(stream=reference, filetype="pdf") as ref:
                paper = [(p.rect.width, p.rect.height) for p in ref]
            for mode in ("static", "fillable"):
                with self.subTest(case=case, mode=mode):
                    body = dict(version=1, html=html, forms=mode, pagination="chromium")
                    if options:
                        body["options"] = dict(options, preferCSSPageSize=True, printBackground=True)
                    payload = json.dumps(body).encode()
                    info = json.loads(self.post("check", payload))
                    self.assertTrue(info["ok"], info["diagnostics"])
                    pdf = self.post("html", payload)
                    with pymupdf.open(stream=pdf, filetype="pdf") as doc:
                        self.assertFalse(doc.is_repaired)
                        self.assertEqual(len(doc), info["pageCount"])
                        self.assertEqual(len(doc), len(paper))
                        for page, (width, height) in zip(doc, paper):
                            self.assertAlmostEqual(page.rect.width, width, delta=1)
                            self.assertAlmostEqual(page.rect.height, height, delta=1)
                            self.assertNotRegex(page.read_contents(), rb"\b(?:NaN|[+-]?inf)\b")
                        if case in ("control-0-7", "control-2-7", "control-3-7"):
                            # Transparent foreground must not turn black in an annotation.
                            page = doc[0]
                            for x, y, right, bottom, word, *_ in page.get_text("words"):
                                if word not in ("Before", "After"):
                                    region = pymupdf.Rect(x+1, y+2, right-1, bottom-2)
                                    self.assertGreater(min(page.get_pixmap(clip=region).samples), 120)
                    self.assertEqual(printed_pages(pdf), expected)
                    if mode == "fillable":
                        values = {"fields-10-0": ["X", "Z"], "control-0-1": "Hello World Again",
                                  "control-0-2": "Hello World Again", "control-2-1": "one",
                                  "control-0-7": "Hello World Again"}
                        if case in values:
                            fields = PdfReader(BytesIO(pdf)).get_fields()
                            self.assertEqual(fields["x"]["/V"], values[case])
                        if case.startswith(("hide-9-", "hide-11-")):
                            self.assertFalse(PdfReader(BytesIO(pdf)).get_fields())

    def test_chromium_boundary_matrix(self):
        from print_matrix import documents

        samples = documents()
        self.assertEqual(len(samples), 286)
        for case, html in samples.items():
            self.page.set_content(html)
            reference = self.page.pdf(print_background=True, prefer_css_page_size=True)
            expected = printed_pages(reference)
            for mode in ("static", "fillable"):
                with self.subTest(case=case, mode=mode):
                    body = json.dumps(dict(version=1, html=html, forms=mode,
                                           pagination="chromium")).encode()
                    info = json.loads(self.post("check", body))
                    self.assertTrue(info["ok"], info["diagnostics"])
                    pdf = self.post("html", body)
                    actual = printed_pages(pdf)
                    self.assertEqual(info["pageCount"], len(actual))
                    with pymupdf.open(stream=pdf, filetype="pdf") as doc:
                        self.assertFalse(doc.is_repaired)
                        for page in doc:
                            self.assertNotIn(b"NaN", page.read_contents())
                    self.assertEqual(actual, expected)
                    if mode == "fillable" and case.startswith(("ta-", "tacss-")):
                        field = PdfReader(BytesIO(pdf)).get_fields()["t"]
                        self.assertEqual(field.get("/V", "").replace("\r", "\n"),
                                         self.page.locator("textarea").input_value())

    def test_browser_margin_content(self):
        root = Path(__file__).resolve().parents[2]
        for path in ("docs/examples/files/statement.html",
                     "bench/fidelity/fixtures/html/margin-boxes.html"):
            html = (root / path).read_text(encoding="utf-8")
            self.page.set_content(html)
            self.page.evaluate("document.fonts.ready")
            reference = self.page.pdf(print_background=True, prefer_css_page_size=True)
            for mode in ("static", "fillable"):
                with self.subTest(source=path, forms=mode):
                    data = json.dumps(dict(version=1, html=html, forms=mode,
                                           pagination="chromium", browserMargins=True)).encode()
                    pdf = self.post("html", data)
                    self.assertEqual(printed_pages(pdf), printed_pages(reference))

    def test_print_precision(self):
        from print_precision import exercise

        # Keep the live Chrome checks. Give precision measurements the same
        # installed fonts on different Linux distributions. Only the raw
        # RGB ceiling is tied to the version used to capture that ceiling.
        env = os.environ.copy()
        if sys.platform.startswith("linux"):
            env["FONTCONFIG_FILE"] = str(Path(__file__).with_name("print-fonts.conf").resolve())

        def printer(executable):
            browser = self.driver.chromium.launch(executable_path=executable, env=env)
            self.addCleanup(browser.close)
            page = browser.new_page(locale="en-US")
            page.route("**/*", lambda route: route.abort())
            page.emulate_media(media="print")
            print("Precision reference", browser.version, flush=True)
            return page

        self.page = printer(CHROME)
        pinned = os.environ.get("PRESSJET_PIXEL_BROWSER")
        exercise(self, printer(pinned) if pinned else self.page)

    def test_print_fragments(self):
        from print_fragments import cases

        inputs = cases()
        self.assertEqual(len(inputs), 786)
        self.compare_fragments(inputs)

    def test_print_boundaries(self):
        from print_boundaries import cases

        inputs = cases()
        self.assertEqual(len(inputs), 1512)
        self.compare_fragments(inputs, geometry=True)

    def test_print_combinations(self):
        from print_combinations import cases

        seen = set()
        for batch in (1, 2):
            with self.subTest(batch=batch):
                inputs = cases(batch)
                self.assertEqual(len(inputs), 402)
                self.assertTrue(seen.isdisjoint(inputs.values()))
                seen.update(inputs.values())
                self.compare_fragments(inputs, geometry=True)

    def test_print_invoices(self):
        from print_combinations import invoices

        for alternate in (False, True):
            with self.subTest(alternate=alternate):
                inputs = invoices(alternate)
                self.assertEqual(len(inputs), 144)
                self.compare_fragments(inputs, geometry=True)

    def test_print_receipts(self):
        from print_combinations import receipts

        inputs = receipts()
        self.assertEqual(len(inputs), 240)
        self.compare_fragments(inputs, geometry=True)

    def test_print_alignment(self):
        from print_combinations import alignments

        for alternate in (False, True):
            inputs = alignments(alternate)
            self.assertEqual(len(inputs), 72)
            inline = {k: v for k, v in inputs.items() if k.startswith(("inline-", "list-"))}
            self.assertEqual(len(inline), 18)
            self.compare_fragments({k: v for k, v in inputs.items() if k not in inline},
                                   geometry=True)
            # Glyph bounding boxes depend on the embedded font's ascender.
            # For runs of different sizes read the stream in order and check
            # the actual baseline of each run, including the following line.
            def origins(doc, choices):
                spans = [span for block in doc[0].get_text("rawdict")["blocks"]
                         for line in block["lines"] for span in line["spans"]]
                runs = []
                for span in spans:
                    chars = [c for c in span["chars"] if not c["c"].isspace()]
                    if chars:
                        runs.append(("".join(c["c"] for c in chars), *chars[0]["origin"]))
                # Widget appearances are a separate stream after the labels.
                # Compare columns left to right, preserving option order.
                return sorted(runs, key=lambda r: r[1]) if choices else runs

            for case, html in inline.items():
                self.page.set_content(html)
                reference = self.page.pdf(print_background=True, prefer_css_page_size=True)
                with pymupdf.open(stream=reference, filetype="pdf") as ref:
                    choices = case.startswith("list-")
                    expected = origins(ref, choices)
                    if choices:
                        _, size, count = case.split("-")
                        items = [f"Item{i:02}" for i in range(min(int(size), int(count)))]
                        labels = ["From", *items, "Until"]
                    else:
                        labels = ["Before", "Here", "After", "End"]
                    self.assertEqual([r[0] for r in expected], labels)
                    paper = ref[0].rect
                for mode in ("static", "fillable"):
                    with self.subTest(case=case, mode=mode):
                        body = json.dumps(dict(version=1, html=html, forms=mode,
                                               pagination="chromium")).encode()
                        info = json.loads(self.post("check", body))
                        self.assertTrue(info["ok"], info["diagnostics"])
                        self.assertEqual(info["pageCount"], 1)
                        with pymupdf.open(stream=self.post("html", body), filetype="pdf") as doc:
                            self.assertEqual(len(doc), 1)
                            self.assertFalse(doc.is_repaired)
                            self.assertAlmostEqual(doc[0].rect.width, paper.width, delta=1)
                            self.assertAlmostEqual(doc[0].rect.height, paper.height, delta=1)
                            actual = origins(doc, choices)
                            self.assertEqual(len(expected), len(actual))
                            for (text, x, y), (word, ax, ay) in zip(expected, actual):
                                self.assertEqual(text, word)
                                self.assertAlmostEqual(x, ax, delta=1, msg=word)
                                self.assertAlmostEqual(y, ay, delta=3 if choices else 1, msg=word)

    def compare_fragments(self, inputs, *, geometry=False):
        def unique_positions(doc):
            # Repeated table headers and duplicate labels cannot be matched
            # unambiguously by text. Still check their page and reading order.
            positions = {}
            for i, page in enumerate(doc):
                for x, y, _, _, word, *_ in page.get_text("words"):
                    positions[word] = None if word in positions else (i, x, y)
            return {key: point for key, point in positions.items() if point is not None}

        self.assertEqual(len(set(inputs.values())), len(inputs))
        for case, html in inputs.items():
            self.page.set_content(html)
            reference = self.page.pdf(print_background=True, prefer_css_page_size=True)
            expected = printed_pages(reference)
            with pymupdf.open(stream=reference, filetype="pdf") as ref:
                paper = [p.rect for p in ref]
                origins = [{w[4]: w[:2] for w in p.get_text("words")} for p in ref]
                if geometry:
                    points = unique_positions(ref)
            # An enlarged box genuinely extends past the sheet. Require
            # the diagnostic as well as the clipped PDF in permissive mode.
            outside = "scaleX(1.2)" in html or "scaleX(1.12)" in html
            for mode in ("static", "fillable"):
                with self.subTest(case=case, mode=mode):
                    body = json.dumps(dict(version=1, html=html, forms=mode,
                                           pagination="chromium")).encode()
                    info = json.loads(self.post("check", body))
                    self.assertEqual(info["ok"], not outside, info["diagnostics"])
                    if outside:
                        self.assertEqual({d["code"] for d in info["diagnostics"]
                                          if d["severity"] == "error"}, {"outside_page"})
                    pdf = self.post("html", body, expected_layout="error" if outside else "ok")
                    self.assertEqual(printed_pages(pdf), expected)
                    with pymupdf.open(stream=pdf, filetype="pdf") as doc:
                        self.assertFalse(doc.is_repaired)
                        self.assertEqual(len(doc), info["pageCount"])
                        self.assertEqual(len(doc), len(paper))
                        for page, rect, positions in zip(doc, paper, origins):
                            self.assertAlmostEqual(page.rect.width, rect.width, delta=1)
                            self.assertAlmostEqual(page.rect.height, rect.height, delta=1)
                            if case.startswith("stack-"):
                                for x, y, _, _, word, *_ in page.get_text("words"):
                                    ox, oy = positions[word]
                                    self.assertAlmostEqual(x, ox, delta=6, msg=word)
                                    self.assertAlmostEqual(y, oy, delta=6, msg=word)
                            hidden = (case.startswith("visibility-") and "Marker" not in positions
                                      or case.startswith("mask-") and "Token" not in positions)
                            if hidden:
                                self.assertFalse(list(page.widgets()))
                                if case.startswith("mask-"):
                                    # Even clipped text must not survive in the PDF stream.
                                    trace = "".join(chr(ch[0]) for run in page.get_texttrace()
                                                    for ch in run["chars"])
                                    self.assertNotIn("Token", trace)
                        if geometry:
                            actual = unique_positions(doc)
                            for word, (i, x, y) in points.items():
                                self.assertIn(word, actual)
                                j, ax, ay = actual[word]
                                self.assertEqual(i, j, word)
                                self.assertAlmostEqual(ax, x, delta=6, msg=word)
                                self.assertAlmostEqual(ay, y, delta=6, msg=word)
                        if case.startswith(("form-", "field-")) and mode == "fillable":
                            name = "x" if case.startswith("form-") else "q"
                            value = self.page.locator(f"[name={name}]").input_value()
                            self.assertEqual([(w.field_name, w.field_value) for w in doc[0].widgets()],
                                             [(name, value)])

    def test_print_aspect_ratio(self):
        for query in ["(aspect-ratio)", "(aspect-ratio: 17 / 22)", "(aspect-ratio: 0.773)",
                      "(min-aspect-ratio: 3/4)", "(max-aspect-ratio: 2/3)",
                      "(aspect-ratio >= 17/22)", "(17/22 = aspect-ratio)",
                      "(1/2 < aspect-ratio < 1)", "(1 >= aspect-ratio > 4/5)"]:
            with self.subTest(query=query):
                self.compare('<div>Paper</div><div id=t>Matched</div>',
                             '@page{size:480pt 300pt}#t{display:none}@media ' + query +
                             '{#t{display:block}}', forms=True)
        self.compare('<div>Paper</div><div id=t>Landscape</div>',
                     '#t{display:none}@media (aspect-ratio:22/17){#t{display:block}}',
                     options={"landscape": True}, forms=True)

    def test_side_breaks_in_print(self):
        for side in ("right", "left", "recto", "verso"):
            for edge in ("before", "after"):
                with self.subTest(side=side, edge=edge):
                    # Require a break after both odd and even pages.
                    selector = "div + div" if edge == "before" else "div"
                    self.compare("<div>First</div><div>Second</div><div>Third</div>",
                                 f"{selector}{{break-{edge}:{side}}}", forms=True)

    def test_nowrap_print_edge(self):
        def check_edge(chrome, actual):
            for page in (chrome, actual):
                edge = page.rect.width - 36
                # The line extends past the narrow element but stops at the
                # printable edge. The following line shrinks with the page.
                last = page.get_text("words")[-2]
                self.assertAlmostEqual(last[2], edge, delta=6)
                margin = page.get_pixmap(clip=pymupdf.Rect(edge + 1, 0, edge + 35, 100),
                                         colorspace=pymupdf.csGRAY)
                self.assertEqual(min(margin.samples), 255)
            self.near_text("End")(chrome, actual)

        self.compare('<div class=t>' + 'PartA PartB PartC PartD PartE PartF ' * 6 +
                     '<span>HiddenTail</span></div><div>End</div>',
                     '@page{size:480pt 300pt}body{line-height:16pt}'
                     '.t{width:80pt;white-space:nowrap}', forms=True, verify=check_edge)

    def test_nowrap_links_and_overflow_checks(self):
        line = "PartA PartB PartC PartD PartE PartF " * 6 + "HiddenTail"
        html = ('<style>@page{size:480pt 300pt;margin:36pt}body{margin:0;font:12pt Arial}'
                'div{width:100pt;white-space:nowrap}</style>'
                f'<div><a href="https://example.com/">{line}</a></div>')
        def request(mode, source):
            return json.dumps(dict(version=1, html=source, pagination=mode)).encode()

        pdf = self.post("html", request("chromium", html), strict=True)
        with pymupdf.open(stream=pdf, filetype="pdf") as doc:
            link, = doc[0].get_links()
            self.assertAlmostEqual(link["from"].x1, doc[0].rect.width - 36, delta=0.5)
            self.assertNotIn("HiddenTail", doc[0].get_text())
        # Keep diagnostics for an oversized box and for unchecked line
        # overflow in smart pagination.
        for mode, source in [("chromium", html.replace("100pt", "1050pt")), ("smart", html)]:
            report = json.loads(self.post("check", request(mode, source)))
            self.assertFalse(report["ok"])
            self.assertIn("outside_page", {item["code"] for item in report["diagnostics"]})

    def test_zero_em_and_nested_runs(self):
        for body in ['<div style="font-size:0">Word</div><div>End</div>',
                     '<div style="font-size:0"><span style="font-size:12pt">Left</span> '
                     '<span style="font-size:12pt">Right</span></div>']:
            for pagination in ("chromium", "smart"):
                for mode in ("static", "fillable"):
                    with self.subTest(body=body, pagination=pagination, mode=mode):
                        payload = json.dumps(dict(version=1, html=body, forms=mode,
                                                  pagination=pagination)).encode()
                        pdf = self.post("html", payload, strict=True)
                        with pymupdf.open(stream=pdf, filetype="pdf") as doc:
                            self.assertNotIn(b"NaN", doc[0].read_contents())
                            self.assertNotIn("Word", doc[0].get_text())
                            self.assertIn("Right" if "Left" in body else "End", doc[0].get_text())

    def test_print_list_group_width(self):
        for label in ("Empty", "Unassigned Options"):
            with self.subTest(label=label):
                self.compare(f'<select name=f size=5><optgroup label="{label}"></optgroup>'
                             '<optgroup label=Next><option>A</option></optgroup></select> End',
                             forms=True, fields={"f": None}, verify=self.near_text("End"))

    def test_selected_option_identity_and_viewport(self):
        for attrs, options, value, extra in [
            ("", "<option value=1>Alpha<option selected value=1>Beta", "1", {"/I": [1]}),
            ("multiple size=2", "<option selected value=x>A<option selected value=x>B",
             ["x", "x"], {"/I": [0, 1]}),
            ("", "<option>New York<option selected>New&nbsp;York", "New\xa0York", {}),
            ("", "<option>Port&nbsp;&nbsp;A", "Port\xa0\xa0A", {}),
            ("", "<option selected disabled>Old<option selected>New", "New", {}),
            ("size=2", "<option>A<option>B<option>C<option selected>D", "D", {"/TI": 2}),
            ("size=4", "<optgroup label=First></optgroup><option>Other", None, {}),
        ]:
            with self.subTest(options=options):
                body = f'<select name=f {attrs}>{options}</select>'
                self.compare(body, forms=True, fields={"f": value}, readonly=set())
                payload = json.dumps(dict(version=1, html=body, forms="fillable",
                                          pagination="chromium")).encode()
                reader = PdfReader(BytesIO(self.post("html", payload)))
                widget = reader.pages[0]["/Annots"][0].get_object()
                for key, expected in extra.items():
                    self.assertEqual(widget[key], expected)
        self.compare('<select size=4><optgroup label=First></optgroup></select>',
                     forms=True, fields={})

    def test_multiline_value_and_placeholder_positions(self):
        def separate_lines(chrome, actual):
            for page in (chrome, actual):
                words = {w[4]: w[1] for w in page.get_text("words")}
                self.assertGreater(words["beta"] - words["alpha"], 8)

        self.compare('<textarea name=t placeholder="alpha&#10;beta"></textarea>',
                     forms=True, fields={"t": ""}, verify=separate_lines)
        self.compare('<input name=t value="Left&#9;Right">', forms=True,
                     fields={"t": "Left\tRight"})
        value = "One two three four five six seven"
        self.compare(f'<textarea name=t rows=4 cols=9>{value}</textarea>',
                     forms=True, fields={"t": value})
        self.compare('<button style="width:45pt">Save this copy</button>', forms=True)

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
