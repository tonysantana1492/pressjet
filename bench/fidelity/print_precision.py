"""Measure page membership and word origins, including changes below the CI margins."""

import json
from collections import Counter, defaultdict

import pymupdf
from print_edge_cases import additional_cases, long_cases, short_cases


def words(pdf):
    with pymupdf.open(stream=pdf, filetype="pdf") as doc:
        if doc.is_repaired or not len(doc):
            raise ValueError("Empty or repaired PDF")
        result = []
        for page in doc:
            positions = defaultdict(list)
            for x, y, _, _, label, *_ in page.get_text(
                "words", delimiters="\u00a0\u202f\u2009"
            ):
                positions[label].append((x, y))
            result.append((page.rect, positions))
    return result


def compare(test, reference, pdf):
    actual = words(pdf)
    test.assertEqual(len(actual), len(reference))
    largest = 0.0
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
            if len(points) == 1:
                x, y = points[0]
                ax, ay = got[word][0]
                error = max(abs(x - ax), abs(y - ay))
                if error > largest:
                    largest, marker = error, (number, word)
    return largest, marker


def exercise(test):
    short = short_cases()
    long = dict(long_cases())
    test.assertEqual((len(short), len(long)), (1372, 12))
    cases = short | long | additional_cases()
    test.assertEqual(len(set(cases.values())), 1512)
    for name, html in cases.items():
        family = name.split("-")[0]
        test.page.set_content(html)
        test.page.evaluate("document.fonts.ready")
        reference = words(
            test.page.pdf(print_background=True, prefer_css_page_size=True)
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
                distance, marker = compare(test, reference, pdf)
                # Keep the precise result in CI even for sub-point drift.
                print("print-edge", name, mode, len(reference), distance, marker)
                # Bound the baseline and track regressions independently
                # of the coarser one-point page geometry check.
                limit = {
                    "colspan": 0.125,
                    "strut": 0.375,
                    "cliparea": 0.5,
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
                    "multicol": 0.5,
                    "edgearea": 0.5,
                    "subpixel": 0.75,
                    "mixedarea": 1.5,
                    "breaks": 0.125,
                    "ledger": 0.25,
                }.get(family)
                if family in ("widget", "hidden") and (
                    "<select" in html
                    or 'type="checkbox"' in html
                    or 'type="radio"' in html
                ):
                    limit = 3 if mode == "fillable" and "<select" in html else 0.125
                if name in long:
                    # Long documents snap each baseline to CSS pixels.
                    # Hold them to the largest previously measured drift
                    # (one CSS pixel plus the font metric difference).
                    limit = 0.755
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
