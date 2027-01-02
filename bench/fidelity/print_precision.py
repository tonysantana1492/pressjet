"""Measure page membership and word origins, including changes below the CI margins."""

import json
import re
import subprocess
import unicodedata
from itertools import product
from collections import Counter, defaultdict
from pathlib import Path
from zipfile import ZipFile

import pymupdf
from print_edge_cases import (
    additional_boundaries,
    additional_cases,
    additional_print_cases,
    widget_boundary_cases,
    extended_cases,
    long_cases,
    short_cases,
    stress_cases,
)

# Maximum number of pixels over 32/255 in any RGB channel, at 108 dpi.
# These are upper bounds from the pre-regression prints, summed over
# every page (including the second page of each wrapped row sample).
PIXEL_LIMITS = {
    "colspan-006": 310,
    "hyphens-018": 235,
    "hyphens-019": 274,
    "hyphens-058": 235,
    "hyphens-059": 274,
    "hyphens-098": 235,
    "hyphens-099": 274,
    "note-065": 630,
    "note-068": 630,
    "rows-029": 1570,
    "rows-030": 1570,
    "spacing-001": 206,
    "spacing-003": 206,
}


# Printed field edge regressions measured against cde74b8. Check all
# four coordinates, even when only the bottom of the word moved.
FIELD_EDGES = {
    f"{family}-{index:03}"
    for family, indices in {
        "field": range(74, 97, 2),
        "memo": range(82, 95, 4),
        "strut": range(3, 193, 3),
        "note": (49, 52, 56, 57, 60, 64, 65, 68, 72, 73, 76, 80),
        "mixedarea": (104,),
    }.items()
    for index in indices
}

# Absolute count of differing RGB pixels before the regressions. Include
# every channel change, even a difference of one at an antialiased edge.
RAW_LIMITS = {
    **{(f"edgearea-{i:03}", "static"): 1217 for i in range(2, 55, 4)},
    **{
        (f"mixedarea-{i:03}", mode): limit
        for i in (60, 69)
        for mode, limit in [("static", 1619), ("fillable", 1626)]
    },
    **{
        (f"threshold-{i:03}", mode): 4992
        for i in (79, 80)
        for mode in ("static", "fillable")
    },
    **{
        (f"widget-{i:03}", "static"): limit
        for i, limit in [(17, 1639), (18, 2066), (20, 2212), (23, 1749), (24, 2177)]
    },
}


def raster(pdf):
    with pymupdf.open(stream=pdf, filetype="pdf") as doc:
        for page in doc:
            image = page.get_pixmap(matrix=pymupdf.Matrix(1.5, 1.5), alpha=False)
            yield (image.width, image.height), image.samples


def differing_pixels(test, reference, candidate, *, threshold=32):
    total = 0
    for (a, left), (b, right) in zip(raster(reference), raster(candidate), strict=True):
        test.assertEqual(a, b)
        total += sum(
            abs(left[i] - right[i]) > threshold
            or abs(left[i + 1] - right[i + 1]) > threshold
            or abs(left[i + 2] - right[i + 2]) > threshold
            for i in range(0, len(left), 3)
        )
    return total


def words(pdf):
    with pymupdf.open(stream=pdf, filetype="pdf") as doc:
        if doc.is_repaired or not len(doc):
            raise ValueError("Empty or repaired PDF")
        result = []
        for page in doc:
            positions = defaultdict(list)
            for x, y, right, bottom, label, *_ in page.get_text(
                "words", delimiters="\u00a0\u202f\u2009"
            ):
                positions[label].append((x, y, right, bottom))
            result.append((page.rect, positions))
    return result


def compare(test, reference, pdf):
    actual = words(pdf)
    test.assertEqual(len(actual), len(reference))
    edge = largest = 0.0
    marker = None
    for number, ((paper, expected), (size, got)) in enumerate(
        zip(reference, actual), 1
    ):
        test.assertAlmostEqual(paper.width, size.width, delta=1)
        test.assertAlmostEqual(paper.height, size.height, delta=1)
        labels = Counter({word: len(points) for word, points in expected.items()})
        found = Counter({word: len(points) for word, points in got.items()})
        test.assertEqual(
            labels,
            found,
            f"page {number}, missing {labels - found}, extra {found - labels}",
        )
        # Compare unique markers. Repeated words can be emitted in a
        # different order by the two PDF writers.
        for word, points in expected.items():
            for p, q in zip(sorted(points), sorted(got[word]), strict=True):
                edge = max(edge, *(abs(a - b) for a, b in zip(p, q, strict=True)))
            if len(points) == 1:
                x, y, *_ = points[0]
                ax, ay, *_ = got[word][0]
                error = max(abs(x - ax), abs(y - ay))
                if error > largest:
                    largest, marker = error, (number, word)
    return largest, marker, edge


def text_order(pdf, *, spatial=False):
    with pymupdf.open(stream=pdf, filetype="pdf") as doc:
        return [page.get_text(sort=spatial).split() for page in doc]


def check_serif_fields(test):
    controls = (
        ('<input type="text" name="ans" value="Alpha">', "Alpha"),
        ('<input type="date" name="ans" value="2026-03-15">', "03/15/2026"),
        ('<select name="ans"><option>Yes</option><option selected>No</option></select>', "No"),
    )
    for (control, label), size, before, padding in product(
        controls,
        (9, 10, 10.5, 11, 12, 12.25, 13.5, 14, 15, 16, 17, 18),
        (15, 15.375),
        ("", "padding:2px 3px"),
    ):
        html = (
            '<!DOCTYPE html><style>@page{size:408pt 252pt;margin:18pt}'
            f'body{{margin:0;font:11pt/{before}pt Arial}}p{{margin:0}}'
            f'input,select{{width:80pt;font:{size}pt serif;{padding}}}</style>'
            f'<p>Before</p>{control}<div>After</div>'
        )
        with test.subTest(field=label, size=size, padding=padding, before=before):
            positions = []
            for mode in ("static", "fillable"):
                data = dict(version=1, html=html, forms=mode, pagination="chromium")
                pdf = test.post("html", json.dumps(data).encode())
                pages = words(pdf)
                test.assertEqual(len(pages), 1)
                positions.append(pages[0][1][label][0][1])
            test.assertAlmostEqual(*positions, delta=0.01)


def poppler_words(pdf, layout):
    options = ["-layout"] if layout else []
    data = subprocess.check_output(
        ["pdftotext", *options, "-", "-"], input=pdf, timeout=15
    )
    return unicodedata.normalize("NFKC", data.decode("utf-8")).split()


def check_resize_grip(test, pixel_page):
    def strokes(pdf):
        with pymupdf.open(stream=pdf, filetype="pdf") as doc:
            return [
                tuple(round(v, 2) for v in path["rect"])
                for path in doc[0].get_drawings()
                if 0 < (path.get("stroke_opacity") or 0) < 1
            ]

    for value, resize, direction in product(
        ("", "Ink"), ("both", "none"), ("ltr", "rtl")
    ):
        html = (
            '<!doctype html><style>@page{size:408pt 252pt;margin:18pt}'
            'body{margin:0}textarea{display:block;box-sizing:border-box;'
            'width:120px;height:52px;padding:2px;border:1px solid black;'
            f'resize:{resize};direction:{direction}}}</style>'
            f'<textarea name="note">{value}</textarea>'
        )
        test.page.set_content(html)
        original = test.page.pdf(print_background=True, prefer_css_page_size=True)
        expected = strokes(original)
        pixel_page.set_content(html)
        pinned = pixel_page.pdf(print_background=True, prefer_css_page_size=True)
        # Linux Chrome uses translucent hairlines. The pinned headless
        # shell uses thicker ridges at the same coordinates.
        test.assertEqual(strokes(pinned), expected)
        test.assertEqual(len(expected), 0 if resize == "none" else 2)
        for mode in ("static", "fillable"):
            with test.subTest(value=value, resize=resize, direction=direction, mode=mode):
                data = dict(version=1, html=html, forms=mode, pagination="chromium")
                pdf = test.post("html", json.dumps(data).encode())
                test.assertEqual(strokes(pdf), expected)


def check_textarea_ink(test):
    # Default text uses the control foreground. Author declarations can opt
    # into the parent's foreground or request a different color.
    for rule in ("", "color:inherit", "color:#098234"):
        html = (
            '<!doctype html><style>body{color:#ab1234}'
            f'textarea{{{rule}}}</style><textarea name="t">Ink</textarea>'
        )
        test.page.set_content(html)
        original = test.page.pdf(print_background=True, prefer_css_page_size=True)
        request = dict(version=1, html=html, forms="static", pagination="chromium")
        pdf = test.post("html", json.dumps(request).encode())

        def ink(data):
            with pymupdf.open(stream=data, filetype="pdf") as doc:
                return [
                    tuple(round(c * 255) for c in span["color"])
                    for span in doc[0].get_texttrace()
                    if span["chars"]
                ]

        expected = ink(original)
        test.assertTrue(expected)
        test.assertEqual(ink(pdf), expected, rule)
        request["forms"] = "fillable"
        editable = test.post("html", json.dumps(request).encode())
        test.assertEqual(ink(editable), expected, rule)


def check_textarea_rows(test):
    # Exercise fractional control origins and non-integral line advances independently.
    for size, step, pad, before in product(
        (10, 11, 12), (14, 14.25, 15, 15.5, 16, 16.25, 17, 18), (3, 3.25), (15, 15.375)
    ):
        html = (
            '<!DOCTYPE html><style>@page{size:408pt 252pt;margin:18pt}'
            f'body{{margin:0;font:11pt/{before}pt Arial}}'
            f'textarea{{display:block;width:106pt;padding:{pad}pt 7pt;'
            f'border:2px solid #245;font:{size}pt/{step}pt monospace}}</style>'
            '<div>Before</div><textarea rows="4" wrap="off" name="report">'
            'First\nNext\nThird\nFinal</textarea><div>After</div>'
        )
        with test.subTest(size=size, step=step, padding=pad, before=before):
            rows = []
            for mode in ("static", "fillable"):
                data = dict(version=1, html=html, forms=mode, pagination="chromium")
                pdf = test.post("html", json.dumps(data).encode())
                pages = words(pdf)
                test.assertEqual(len(pages), 1)
                rows.append([pages[0][1][w][0][1] for w in ("First", "Next", "Third", "Final")])
            for fixed, editable in zip(*rows, strict=True):
                test.assertAlmostEqual(fixed, editable, delta=0.01)


def repeated_rules(page):
    """Find the heights of horizontal rules painted twice at fragment joins."""
    rules = Counter(
        tuple(round(v, 2) for v in path["rect"])
        for path in page.get_drawings()
        if path["rect"].width > 10 and 0 < path["rect"].height < 4
    )
    return {(rect[1], count) for rect, count in rules.items() if count > 1}


def textarea_border(pdf):
    """Measure the outer ink of the #245 border separately from the black text."""
    with pymupdf.open(stream=pdf, filetype="pdf") as doc:
        image = doc[0].get_pixmap(matrix=pymupdf.Matrix(4, 4), alpha=False)
        samples = image.samples
        # A fully covered border pixel has no contribution from the white page.
        # Ignore antialiasing on the outside edge and the gray resize grip.
        # Allow two levels of RGB conversion rounding on each channel.
        ink = [
            divmod(match.start() // 3, image.width)
            for match in re.finditer(rb"[\x20-\x24][\x42-\x46][\x53-\x57]", samples)
            if match.start() % 3 == 0
        ]
        if not ink:
            raise AssertionError("Missing solid textarea border")
        ys, xs = zip(*ink)
        return tuple(v / 4 for v in (min(xs), min(ys), max(xs) + 1, max(ys) + 1))


def check_repeat(test, data, pdf, outside, name, mode):
    """Ensure a second print preserves word boxes and every pixel at 108 dpi."""
    repeated = test.post("html", data, expected_layout="error" if outside else "ok")
    test.assertEqual(words(pdf), words(repeated), (name, mode))
    # Compare one page at a time. PDF identifiers and stream compression may vary.
    pages = 0
    for pages, (before, after) in enumerate(
        zip(raster(pdf), raster(repeated), strict=True), 1
    ):
        test.assertEqual(before[0], after[0], (name, mode, pages))
        # Avoid constructing a multi-megabyte unittest diff on a changed page.
        test.assertTrue(before[1] == after[1], (name, mode, pages, "changed pixels"))
    return pages


def exercise(test, pixel_page=None):
    check_resize_grip(test, pixel_page or test.page)
    check_textarea_ink(test)
    check_textarea_rows(test)
    check_serif_fields(test)
    short = short_cases()
    long = dict(long_cases())
    test.assertEqual((len(short), len(long)), (1372, 12))
    cases = short | long | additional_cases() | additional_boundaries()
    cases.update(stress_cases())
    cases.update(widget_boundary_cases())
    cases.update(additional_print_cases())
    cases.update(extended_cases())
    test.assertEqual(len(cases), 2162)
    test.assertEqual(len(FIELD_EDGES), 93)
    test.assertEqual(len(RAW_LIMITS), 27)
    test.assertTrue(FIELD_EDGES <= cases.keys())
    test.assertTrue({k for k, _ in RAW_LIMITS} <= cases.keys())
    test.assertEqual(len(set(cases.values())), len(cases))
    test.assertTrue(PIXEL_LIMITS.keys() <= cases.keys())
    # Reprint the archived dictionary fixture on today's dictionary-free
    # Linux Chromium as well as checking its original PDF in both gates.
    cases["dictionary-linux"] = (
        Path(__file__).parent / "fixtures/html/justify-hyphenate.html"
    ).read_text(encoding="utf-8")
    repeated_pages = 0
    repeated_prints = 0
    for name, html in cases.items():
        family = name.split("-")[0]
        test.page.set_content(html)
        test.page.evaluate("document.fonts.ready")
        original = test.page.pdf(print_background=True, prefer_css_page_size=True)
        reference = words(original)
        raster_reference = original
        if (
            pixel_page is not None
            and pixel_page is not test.page
            and any((name, mode) in RAW_LIMITS for mode in ("static", "fillable"))
        ):
            pixel_page.set_content(html)
            pixel_page.evaluate("document.fonts.ready")
            raster_reference = pixel_page.pdf(
                print_background=True, prefer_css_page_size=True
            )
        for mode in ("static", "fillable"):
            with test.subTest(case=name, forms=mode):
                data = json.dumps(
                    {
                        "version": 1,
                        "html": html,
                        "forms": mode,
                        "pagination": "chromium",
                    }
                ).encode()
                check = json.loads(test.post("check", data))
                outside = (
                    family == "position" and "scale(1.25)" in html and "sticky" in html
                )
                test.assertEqual(check["ok"], not outside, check["diagnostics"])
                if outside:
                    test.assertIn(
                        "outside_page", [d["code"] for d in check["diagnostics"]]
                    )
                test.assertEqual(check["pageCount"], len(reference))
                pdf = test.post(
                    "html", data, expected_layout="error" if outside else "ok"
                )
                distance, marker, edge = compare(test, reference, pdf)
                repeated_pages += check_repeat(test, data, pdf, outside, name, mode)
                repeated_prints += 1
                if family in ("position", "widget") and "transform:" in html:
                    test.assertEqual(text_order(pdf), text_order(original))
                if mode == "fillable" and ("<input" in html or "<textarea" in html or "<select" in html):
                    # Annotations are enumerated separately from page content.
                    # Check spatial extraction and retain the raw order result too.
                    test.assertEqual(text_order(pdf, spatial=True), text_order(original, spatial=True))
                    print("print-order", name, text_order(pdf) == text_order(original))
                    with pymupdf.open(stream=pdf, filetype="pdf") as document:
                        has_fields = any(any(page.widgets()) for page in document)
                    if has_fields:
                        for layout in (False, True):
                            test.assertEqual(
                                poppler_words(pdf, layout),
                                poppler_words(original, layout),
                                (name, layout),
                            )
                        print("print-poppler", name, "ok")
                print("print-bounds", name, mode, edge)
                test.assertLessEqual(edge, 0.08, (name, mode, marker))
                if family == "dictionary" and mode == "static":
                    # Compare line origins, including any accumulated vertical drift.
                    for (_, expected), (_, actual) in zip(reference, words(pdf), strict=True):
                        seen = set()
                        for label, boxes in expected.items():
                            if len(boxes) != 1 or boxes[0][1] in seen:
                                continue
                            seen.add(boxes[0][1])
                            print("print-line", label, boxes[0][:2], actual[label][0][:2])
                # Keep the precise result in CI even for sub-point drift.
                print("print-edge", name, mode, len(reference), distance, marker)
                # Bound the baseline and track regressions independently
                # of the coarser one-point page geometry check.
                limit = {
                    "author": 0.04,
                    "charge": 0.06,
                    "entry": 0.25,
                    "locale": 0.05,
                    "flex": 0.025,
                    "local": 0.04,
                    "inset": 0.01,
                    "forms": 0.04,
                    "region": 0.025,
                    "rules": 0.05,
                    "bidi": 0.06,
                    "threshold": 0.525,
                    "control": 0.02,
                    "dictionary": 0.08,
                    "language": 0.125,
                    "rows": 0.4,
                    "memo": 0.3,
                    "direction": 0.05,
                    "colspan": 0.125,
                    "strut": 0.375,
                    "cliparea": 0.025,
                    "spacing": 0.5,
                    "inline": 0.5,
                    "fit": 0.5,
                    "copy": 0.25,
                    "invoice": 0.125,
                    "note": 0.75,
                    "wrap": 0.5,
                    "hyphens": 0.25,
                    "columns": 0.25,
                    "anchor": 0.125,
                    "position": 0.125,
                    "multicol": 0.025,
                    "edgearea": 0.5,
                    "subpixel": 0.025,
                    "mixedarea": 0.04,
                    "breaks": 0.125,
                    "ledger": 0.25,
                }.get(family)
                if family in ("widget", "hidden") and (
                    "<select" in html
                    or 'type="checkbox"' in html
                    or 'type="radio"' in html
                ):
                    limit = 3 if mode == "fillable" and "<select" in html else 0.125
                if family == "ledger" and name not in long:
                    for (paper, _), (printed, _) in zip(
                        reference, words(pdf), strict=True
                    ):
                        test.assertAlmostEqual(
                            paper.height, printed.height, delta=0.0001
                        )
                if family == "widget" and "<input" in html:
                    # Includes the password placeholder and segmented date controls.
                    limit = 0.25 if limit is None else min(0.25, limit)
                if family == "cliparea":
                    test.assertLessEqual(edge, 0.025, marker)
                    expected = textarea_border(original)
                    actual = textarea_border(pdf)
                    pixels = differing_pixels(test, original, pdf)
                    print("print-area", name, mode, expected, actual, pixels)
                    test.assertEqual(pixels, 0, marker)
                    for a, b in zip(expected, actual, strict=True):
                        test.assertEqual(a, b, marker)
                if family == "widget" and "font:14pt serif" in html:
                    test.assertLessEqual(edge, 0.04)
                if family in ("hyphens", "language", "copy"):
                    test.assertLessEqual(edge, 0.04)
                if family == "unicode":
                    limit = 0.06
                    if any("\u0600" <= ch <= "\u06ff" for ch in html):
                        test.assertLessEqual(edge, 0.04)
                if family == "intrinsic":
                    # The next label tests both the control width and the
                    # kerning pair between the trailing space and A.
                    test.assertAlmostEqual(
                        words(pdf)[0][1]["After"][0][0],
                        reference[0][1]["After"][0][0],
                        delta=0.01,
                    )
                if family == "entry" and 'type="date"' in html:
                    test.assertLessEqual(edge, 0.25)
                if family in ("flex", "subpixel", "hidden", "author"):
                    test.assertLessEqual(edge, 0.04)
                if family in ("flex", "subpixel"):
                    # A row can remain wider than the reflowed viewport.
                    # Reserve one point at the clip for antialiasing.
                    with pymupdf.open(stream=pdf, filetype="pdf") as document:
                        page = document[0]
                        margin = page.rect
                        margin.x0 = margin.x1 - 17
                        ink = page.get_pixmap(clip=margin, alpha=False)
                        test.assertEqual(min(ink.samples), 255)
                if name in FIELD_EDGES and mode == "fillable":
                    print("print-field-edges", name, mode, edge)
                    test.assertLessEqual(edge, 0.04)
                if (name, mode) in RAW_LIMITS:
                    # Use the same live browser on both sides of the
                    # regression comparison, including on upgraded runners.
                    with ZipFile(
                        Path(__file__).with_name("pressjet-cde74b8.zip")
                    ) as baseline:
                        prior = baseline.read(f"{name}-{mode}.pdf")
                    previous = differing_pixels(test, original, prior, threshold=0)
                    live = differing_pixels(test, original, pdf, threshold=0)
                    print("print-live-pixels", name, mode, live, "prior", previous)
                    test.assertLessEqual(live, previous)
                    raw = differing_pixels(test, raster_reference, pdf, threshold=0)
                    print("print-all-pixels", name, mode, raw)
                    test.assertLessEqual(raw, RAW_LIMITS[name, mode])
                if name in PIXEL_LIMITS:
                    pixels = differing_pixels(test, original, pdf)
                    print("print-raster", name, mode, pixels)
                    test.assertLessEqual(pixels, PIXEL_LIMITS[name])
                    if family in ("spacing", "hyphens"):
                        limit = 0.01
                if name in long:
                    # Explicit line heights and unbreakable block padding
                    # must not accumulate a pixel of drift on long pages.
                    limit = 0.055
                if family == "multicol" and "direction:rtl" in html:
                    test.assertLessEqual(edge, 0.012, marker)
                    limit = 0.012
                    pixels = differing_pixels(test, original, pdf)
                    print("print-rtl-columns", name, mode, pixels)
                    test.assertLessEqual(pixels, 64, marker)
                if family == "ledger":
                    test.assertLessEqual(edge, 0.03, marker)
                    limit = 0.025
                    # Check the embedded text size, independently of page count.
                    with pymupdf.open(stream=pdf, filetype="pdf") as printed:
                        with pymupdf.open(stream=original, filetype="pdf") as chrome:
                            for index in range(len(chrome)):
                                test.assertEqual(
                                    repeated_rules(printed[index]),
                                    repeated_rules(chrome[index]),
                                    (marker, index),
                                )
                                if name not in long and index == 0:
                                    # Verify the first body row's column starts independently
                                    # of glyph advances and the centered heading text.
                                    starts = [
                                        [
                                            span["chars"][0][2][0]
                                            for span in page.get_texttrace()
                                            if "Bold" not in span["font"] and span["chars"]
                                        ][:3]
                                        for page in (printed[index], chrome[index])
                                    ]
                                    test.assertEqual(len(starts[1]), 3, marker)
                                    for x, y in zip(*starts, strict=True):
                                        test.assertAlmostEqual(x, y, delta=0.001, msg=marker)
                                if index >= 2:
                                    continue
                                sizes = [
                                    {
                                        round(s["size"], 4)
                                        for s in page.get_texttrace()
                                        if "Bold" in s["font"]
                                    }
                                    for page in (printed[index], chrome[index])
                                ]
                                test.assertTrue(sizes[1], marker)
                                test.assertEqual(sizes[0], sizes[1], marker)
                if family == "paragraphs":
                    # Bold inline runs must not shift the value that follows.
                    test.assertLessEqual(edge, 0.04, marker)
                    limit = 0.025
                    # Rasterize one page to catch subpixel shifts after bold runs.
                    samples = []
                    for data in (original, pdf):
                        with pymupdf.open(stream=data, filetype="pdf") as doc:
                            doc.select([0])
                            samples.append(doc.tobytes())
                    pixels = differing_pixels(test, *samples)
                    print("print-mixed-weight", name, mode, pixels)
                    test.assertEqual(pixels, 0, marker)
                if limit is not None:
                    test.assertLessEqual(distance, limit, marker)
                if family in ("wrap", "fit", "coupons") or (
                    family == "strut" and len(reference) == 1
                ):
                    smart = json.dumps(
                        {
                            "version": 1,
                            "html": html,
                            "forms": mode,
                            "pagination": "smart",
                        }
                    ).encode()
                    smart_pdf = test.post("html", smart)
                    test.assertEqual(len(words(smart_pdf)), len(reference))
    test.assertEqual(repeated_prints, len(cases) * 2)
    print("print-repeat", repeated_prints, repeated_pages)
