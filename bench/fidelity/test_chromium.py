"""Gate B tests: synthetic pages stand in for PDFs. A fake renderer writes a scene description,
and a fake poppler draws it into a PPM and lists its words as `pdftotext -bbox` XHTML, which
`pixels` then parses, so the scoring, check and ratchet logic run without the engine or Chromium.

    python3 -m unittest bench/fidelity/test_chromium.py
"""
import contextlib
import io
import json
import math
import pathlib
import sys
import tempfile
import textwrap
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import chromium  # noqa: E402
import pixels  # noqa: E402

WIDTH, HEIGHT = 100, 50  # pixels per synthetic page

# The reference: a coloured bar and a line of three words (boxes in points, drawn one pixel per
# point).
SCENE = {
    "pages": [{
        "rects": [{"box": [10, 30, 20, 10], "rgb": [51, 102, 204]}],
        "words": [
            {"text": "Invoice", "box": [10, 5, 30, 12]},
            {"text": "Freight", "box": [35, 5, 55, 12]},
            {"text": "charge", "box": [60, 5, 80, 12]},
        ],
    }]
}

# The fake renderer reads the fixture (the reference scene) and applies its modes, joined by "+".
FAKE_RENDERER = textwrap.dedent("""\
    #!{python}
    import json, sys
    MODES = {modes!r}
    args = sys.argv[1:]
    source, out = args[1], args[args.index("-o") + 1]
    if "fail" in MODES:
        sys.stderr.write("pressjet: the layout cannot be built\\n")
        sys.exit(1)
    scene = json.load(open(source))
    page = scene["pages"][0]
    if "pixel" in MODES:  # one pixel 10 levels darker: visible to strict only
        page["pixels"] = [[70, 40, [245, 245, 245]]]
    if "colour" in MODES:  # the bar recoloured: 200 pixels far off
        page["rects"][0]["rgb"] = [204, 51, 51]
    if "move_word" in MODES:  # a word 1 pt to the right
        box = page["words"][1]["box"]
        box[0] += 1
        box[2] += 1
    if "nudge_word" in MODES:  # a word 0.2 pt to the right: within every margin
        box = page["words"][1]["box"]
        box[0] += 0.2
        box[2] += 0.2
    if "drop_word" in MODES:
        del page["words"][2]
    if "shift_words" in MODES:  # every word 0.5 pt lower (the drawn pixels stay put)
        for word in page["words"]:
            word["box"][1] += 0.5
            word["box"][3] += 0.5
    if "rename_words" in MODES:
        for word in page["words"]:
            word["text"] += "x"
    if "garble_text" in MODES:  # pdftotext reads other text from the same words and pixels
        page["text"] = "Invoice Freight charges"
    if "extra_page" in MODES:
        scene["pages"].append(json.loads(json.dumps(page)))
    if "two_extra_pages" in MODES:
        scene["pages"] += [json.loads(json.dumps(page)), json.loads(json.dumps(page))]
    with open(out, "w") as f:
        json.dump(scene, f, sort_keys=True)
""")


class FakePoppler:
    """Reads a scene as poppler would read a PDF, through PPM bytes and bbox XHTML."""

    def version(self):
        return "25.03.0-fake"

    @staticmethod
    def _scene(pdf):
        return json.loads(pathlib.Path(pdf).read_text())

    def pages(self, pdf):
        return len(self._scene(pdf)["pages"])

    def text(self, pdf):
        return [p.get("text", " ".join(w["text"] for w in p["words"])) + "\n" for p in self._scene(pdf)["pages"]]

    layout_text = text

    def words(self, pdf):
        pages = []
        for page in self._scene(pdf)["pages"]:
            words = "".join(f'<word xMin="{x0:.6f}" yMin="{y0:.6f}" xMax="{x1:.6f}" yMax="{y1:.6f}">{w["text"]}</word>\n'
                            for w in page["words"] for x0, y0, x1, y1 in [w["box"]])
            pages.append(f'<page width="{WIDTH}" height="{HEIGHT}">\n{words}</page>\n')
        return pixels.parse_bbox("<doc>\n" + "".join(pages) + "</doc>")

    def raster(self, pdf, number):
        page = self._scene(pdf)["pages"][number - 1]
        width, height = page.get("size", [WIDTH, HEIGHT])
        data = bytearray(b"\xff" * (width * height * 3))

        def fill(box, rgb):
            x0, y0, x1, y1 = box
            for y in range(y0, y1):
                data[(y * width + x0) * 3:(y * width + x1) * 3] = bytes(rgb) * (x1 - x0)

        for rect in page["rects"]:
            x, y, w, h = rect["box"]
            fill([x, y, x + w, y + h], rect["rgb"])
        for word in page["words"]:
            fill([round(v) for v in word["box"]], [0, 0, 0])
        for x, y, rgb in page.get("pixels", []):
            data[(y * width + x) * 3:(y * width + x) * 3 + 3] = bytes(rgb)
        ppm = pixels.write_ppm(pixels.Image(width, height, bytes(data)))
        return pixels.read_ppm(ppm)


class ScoreTest(unittest.TestCase):
    """pixels.score and chromium.score_pdfs on synthetic pages."""

    def setUp(self):
        self.dir = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory()))

    def pdf(self, name, scene):
        path = self.dir / f"{name}.pdf"
        path.write_text(json.dumps(scene))
        return path

    def score(self, candidate):
        return chromium.score_pdfs(self.pdf("candidate", candidate), self.pdf("reference", SCENE), FakePoppler())

    @staticmethod
    def changed(change):
        scene = json.loads(json.dumps(SCENE))
        change(scene["pages"][0], scene)
        return scene

    def test_identical_pages_score_zero(self):
        self.assertEqual(self.score(SCENE), {"pages": [1, 1], "text": True, "strict": 0.0, "tolerant": 0.0,
                                             "tolerant_pages": [0.0], "word_delta_pt": 0.0, "words_close": 3,
                                             "word_mean_pages": [0.0]})

    def test_word_mean_is_the_mean_shift_of_matched_words_per_page(self):
        def change(page, _):
            page["words"].pop(0)  # unmatched: not part of the mean
            page["words"][0]["box"] = [36, 5, 56, 12]  # 1 pt
            page["words"][1]["box"] = [60, 5.5, 80, 12.5]  # 0.5 pt

        self.assertEqual(self.score(self.changed(change))["word_mean_pages"], [0.75])

    def test_a_page_without_matched_words_has_an_infinite_mean(self):
        def change(page, _):
            for word in page["words"]:
                word["text"] += "x"

        self.assertEqual(self.score(self.changed(change))["word_mean_pages"], [math.inf])

    def test_words_close_counts_words_matched_by_subsequence(self):
        # A dropped word makes the sequences differ (word_delta_pt inf) but the other two still
        # match Chromium's and sit within 0.5 pt.
        result = self.score(self.changed(lambda page, _: page["words"].pop(0)))
        self.assertEqual(result["word_delta_pt"], math.inf)
        self.assertEqual(result["words_close"], 2)

        def drop_and_move(page, _):
            page["words"].pop(0)
            page["words"][0]["box"] = [36, 5, 56, 12]

        result = self.score(self.changed(drop_and_move))
        self.assertEqual(result["words_close"], 1)

    def test_tolerant_is_also_kept_per_page(self):
        two = json.loads(json.dumps(SCENE))
        two["pages"].append(json.loads(json.dumps(two["pages"][0])))
        changed = json.loads(json.dumps(two))
        changed["pages"][1]["pixels"] = [[70, 40, [0, 0, 0]]]
        result = chromium.score_pdfs(self.pdf("candidate", changed), self.pdf("reference", two), FakePoppler())
        self.assertEqual(result["tolerant_pages"], [0.0, 1 / (WIDTH * HEIGHT)])
        self.assertEqual(result["tolerant"], 1 / (2 * WIDTH * HEIGHT))

    def test_one_pixel_changes_strict_only(self):
        result = self.score(self.changed(lambda page, _: page.update(pixels=[[70, 40, [245, 245, 245]]])))
        self.assertEqual(result["strict"], 1 / (WIDTH * HEIGHT))
        self.assertEqual(result["tolerant"], 0.0)
        self.assertEqual(result["word_delta_pt"], 0.0)
        self.assertTrue(result["text"])

    def test_one_far_pixel_counts_in_both(self):
        result = self.score(self.changed(lambda page, _: page.update(pixels=[[70, 40, [0, 0, 0]]])))
        self.assertEqual(result["strict"], 1 / (WIDTH * HEIGHT))
        self.assertEqual(result["tolerant"], 1 / (WIDTH * HEIGHT))

    def test_extra_page_counts_as_page_mismatch(self):
        result = self.score(self.changed(lambda page, scene: scene["pages"].append(json.loads(json.dumps(page)))))
        self.assertEqual(result["pages"], [2, 1])
        self.assertFalse(result["text"])
        self.assertEqual(result["word_delta_pt"], math.inf)
        # Pixels are compared over the one page both have, which is identical.
        self.assertEqual((result["strict"], result["tolerant"]), (0.0, 0.0))

    def test_word_delta_is_the_largest_edge_difference(self):
        def move(page, _):
            page["words"][1]["box"] = [35.5, 5, 55.5, 12.75]

        self.assertEqual(self.score(self.changed(move))["word_delta_pt"], 0.75)

    def test_different_words_give_an_infinite_delta(self):
        result = self.score(self.changed(lambda page, _: page["words"][2].update(text="charges")))
        self.assertEqual(result["word_delta_pt"], math.inf)
        self.assertFalse(result["text"])

    def test_pages_of_different_sizes_are_padded_with_white(self):
        # A page two pixels wider whose extra columns are white scores zero; a dark extra column
        # counts as differing over the padded area.
        a = pixels.Image(2, 1, b"\x00\x00\x00" * 2)
        b = pixels.Image(3, 1, b"\x00\x00\x00" * 2 + b"\xff\xff\xff")
        self.assertEqual(pixels.score(a, b, 32), (0, 0, 3))
        c = pixels.Image(3, 1, b"\x00\x00\x00" * 3)
        self.assertEqual(pixels.score(a, c, 32), (1, 1, 3))

    def test_score_counts_a_pixel_once_when_two_channels_differ_apart(self):
        a = pixels.Image(2, 1, bytes([0, 0, 0, 255, 255, 255]))
        b = pixels.Image(2, 1, bytes([100, 0, 100, 255, 255, 255]))
        self.assertEqual(pixels.score(a, b, 32), (1, 1, 2))


def entry(**changes):
    base = {"pages": [1, 1], "text": True, "strict": 0.0, "tolerant": 0.0, "tolerant_pages": [0.0, 0.0],
            "word_delta_pt": 0.0, "words_close": 10, "word_mean_pages": [0.0, 0.0]}
    return {**base, **changes}


class RuleTest(unittest.TestCase):
    """regressions() and merged() on recorded entries."""

    def test_a_local_change_fails_on_its_page_even_when_the_pool_stays_inside(self):
        new = entry(tolerant=0.00015, tolerant_pages=[0.0, 0.0003])
        found = chromium.regressions(entry(), new)
        self.assertEqual(len(found), 1, found)
        self.assertIn("p2 tolerant", found[0])

    def test_a_page_whose_words_all_shift_half_a_point_further_fails(self):
        # Far from Chromium already (no word close, word_delta_pt inf), every word on page 2 moves
        # 0.5 pt further: its mean grows by 0.5 pt.
        old = entry(word_delta_pt=math.inf, words_close=0, word_mean_pages=[2.0, 3.0])
        new = entry(word_delta_pt=math.inf, words_close=0, word_mean_pages=[2.0, 3.5])
        found = chromium.regressions(old, new)
        self.assertEqual(found, ["p2 word mean 3.500 pt > 3.000 pt + 0.25"])

    def test_a_page_where_one_word_improves_and_none_worsen_passes(self):
        # Ten matched words; one comes 1 pt closer: the mean falls by 0.1 pt.
        old = entry(word_delta_pt=math.inf, words_close=0, word_mean_pages=[2.0, 3.0])
        new = entry(word_delta_pt=math.inf, words_close=0, word_mean_pages=[2.0, 2.9])
        self.assertEqual(chromium.regressions(old, new), [])
        merged = chromium.merged(old, new)
        self.assertEqual(merged["word_mean_pages"], [2.0, 2.9])

    def test_a_page_losing_every_matched_word_fails(self):
        found = chromium.regressions(entry(word_mean_pages=[0.0, 1.0]), entry(word_mean_pages=[0.0, math.inf]))
        self.assertEqual(found, ["p2 word mean inf pt > 1.000 pt + 0.25"])

    def test_fewer_close_words_fail(self):
        self.assertIn("words_close 9 < 10", "; ".join(chromium.regressions(entry(), entry(words_close=9))))

    def test_page_counts_further_apart_fail(self):
        self.assertTrue(chromium.regressions(entry(pages=[2, 1]), entry(pages=[3, 1])))
        self.assertFalse(chromium.regressions(entry(pages=[3, 1]), entry(pages=[2, 1])))

    def test_merged_keeps_the_better_value_of_each_measure(self):
        old = entry(strict=0.01, tolerant=0.0300, tolerant_pages=[0.03, 0.03], word_delta_pt=0.1, words_close=10,
                    word_mean_pages=[0.5, 0.2])
        new = entry(strict=0.02, tolerant=0.0100, tolerant_pages=[0.0301, 0.0], word_delta_pt=0.3, words_close=12,
                    word_mean_pages=[0.4, 0.3])
        merged = chromium.merged(old, new)
        self.assertEqual((merged["strict"], merged["tolerant"], merged["tolerant_pages"], merged["word_delta_pt"],
                          merged["words_close"], merged["word_mean_pages"]),
                         (0.01, 0.01, [0.03, 0.0], 0.1, 12, [0.4, 0.2]))


class PageContentTest(unittest.TestCase):
    @staticmethod
    def check(name, actual, expected):
        class Pages:
            @staticmethod
            def text(pages):
                return pages

            layout_text = text

        return chromium.check_content(name, actual, expected, Pages())

    def test_page_breaks_and_column_order_matter(self):
        for name in ("table-rowspan", "table-long-cells", "table-auto-min-max",
                     "borders-radius-backgrounds", "float-clear"):
            with self.subTest(name=name):
                self.assertIsNone(self.check(name, ["AA   BB", "CC"], ["AA BB", "CC"]))
                self.assertIn("page 1", self.check(name, ["AA", "BB CC"], ["AA BB", "CC"]))
                self.assertIn("page 2", self.check(name, ["AA", "CC BB"], ["AA", "BB CC"]))
                self.assertTrue(self.check(name, ["AA"], ["AA", ""]))

    def test_list_reset_must_advance(self):
        mismatch = self.check("lists-nested", ["20. A 10. B"], ["20. A 21. B"])
        self.assertIn("21.", mismatch)
        self.assertIn("10.", mismatch)

    def test_only_discretionary_line_endings_join(self):
        for sep in ("\u2010", "\u00ad"):
            self.assertIsNone(self.check("justify-hyphenate", [f"con{sep}\ntent"], ["content"]))
            self.assertTrue(self.check("justify-hyphenate", [f"con{sep}tent"], ["content"]))
        for value in ("con-\ntent", "con\ntent", "con\u2010\ntent!"):
            self.assertTrue(self.check("justify-hyphenate", [value], ["content"]))

    def test_require_running_text_once_in_its_position(self):
        header = "Northline Supply | Account 2048 "
        expected = [header + "items", "Total $550.00"]
        actual = [expected[0], header + expected[1]]
        self.assertIsNone(self.check("statement", actual, expected))
        for wrong in (expected[1], header + actual[1], header + "Total $500.00"):
            self.assertTrue(self.check("statement", [actual[0], wrong], expected))
        expected = ["First page Header element Chapter one", "Pressjet fidelity Chapter two"]
        actual = ["First page Chapter one Header element Chapter one",
                  "Pressjet fidelity Chapter two Header element Chapter two"]
        self.assertIsNone(self.check("margin-boxes", actual, expected))
        self.assertTrue(self.check("margin-boxes", [actual[0], actual[1].replace("two", "one", 1)], expected))

    def test_rtl_position_is_checked_even_when_extraction_order_matches(self):
        class Table:
            @staticmethod
            def layout_text(pdf):
                return ["Total 10.00 .Left aligned"]

            @staticmethod
            def words(coords):
                amount, name = coords
                return [[("Total", 120, 235, 150, 247), ("10.00", amount, 261, amount + 34, 273),
                         ("Name", name, 235, name + 25, 247)]]

        def check(amount, name):
            return chromium.check_content("rtl-arabic-hebrew", (amount, name), (179, 443), Table())

        self.assertIsNone(check(181, 444))
        self.assertIn("10.00", check(499, 444))
        self.assertIn("Name", check(181, 125))


class GateTest(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.out = self.dir / "out"
        self.baseline = self.dir / "chromium-baseline.json"
        self.references = self.dir / "reference"
        self.references.mkdir()
        source = self.dir / "fx.html"
        source.write_text(json.dumps(SCENE))
        (self.references / "fx.pdf").write_text(json.dumps(SCENE))
        self.fonts = self.dir / "fonts"
        self.fonts.mkdir()
        (self.fonts / "A.ttf").write_bytes(b"font a")
        (self.fonts / "B.ttf").write_bytes(b"font b")
        (self.references / "VERSION.json").write_text(json.dumps(
            {"gotenberg": "9.10.3", "chromium": "156.0.0.0", "image": "gotenberg/gotenberg:9.10.3@sha256:00",
             "fonts": chromium.fonts_digest(self.fonts)}))
        self.fixtures = [{"id": "fx", "kind": "html", "path": str(source), "data": None, "chromium": True}]

    def renderer(self, modes=""):
        path = self.dir / f"pressjet-{modes or 'same'}"
        if not path.exists():
            path.write_text(FAKE_RENDERER.format(python=sys.executable, modes=modes.split("+")))
            path.chmod(0o755)
        return str(path)

    def run_tool(self, *argv, env=None):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = chromium.main(list(argv), poppler=FakePoppler(), fixtures=self.fixtures,
                                 baseline_path=self.baseline, reference_dir=self.references, out=self.out,
                                 fonts_dir=self.fonts,
                                 env={"PRESSJET_FIDELITY_CONTAINER": "1"} if env is None else env)
        return code, stdout.getvalue(), stderr.getvalue()

    def line(self, output, fixture="fx"):
        lines = [line for line in output.splitlines() if line.split(" ", 1)[0] == fixture]
        self.assertEqual(len(lines), 1, output)
        return lines[0]

    def record(self, modes=""):
        code, output, _ = self.run_tool("record", self.renderer(modes))
        self.assertEqual(code, 0, output)
        return json.loads(self.baseline.read_text())

    def test_record_writes_scores_and_the_reference_hash(self):
        recorded = self.record("colour")
        entry = recorded["fixtures"]["fx"]
        self.assertEqual(entry["pages"], [1, 1])
        self.assertEqual(entry["tolerant"], 200 / (WIDTH * HEIGHT))
        self.assertEqual(entry["word_delta_pt"], 0.0)
        self.assertEqual(len(entry["reference"]), 64)
        self.assertEqual(recorded["poppler"], "25.03.0-fake")
        self.assertEqual(recorded["references"]["gotenberg"], "9.10.3")

    def test_infinite_word_delta_is_stored_as_a_string(self):
        recorded = self.record("drop_word")
        self.assertEqual(recorded["fixtures"]["fx"]["word_delta_pt"], "inf")
        code, output, _ = self.run_tool("check", self.renderer("drop_word"))
        self.assertEqual(code, 0, output)

    def test_score_prints_one_line_per_fixture(self):
        code, output, _ = self.run_tool("score", self.renderer("pixel"))
        self.assertEqual(code, 0, output)
        self.assertTrue(self.line(output).startswith("fx ok pages 1/1"), output)
        self.assertIn("poppler 25.03.0-fake", output.splitlines()[0])

    def test_check_passes_when_nothing_got_worse(self):
        self.record()
        code, output, _ = self.run_tool("check", self.renderer("pixel"))
        self.assertEqual(code, 0, output)
        self.assertTrue(self.line(output).startswith("fx ok"), output)

    def test_content_loss_cannot_be_recorded_or_ratcheted(self):
        self.fixtures[0]["id"] = "lists-nested"
        (self.references / "fx.pdf").rename(self.references / "lists-nested.pdf")
        self.record()
        saved = self.baseline.read_bytes()
        for command in ("check", "record", "ratchet"):
            code, output, _ = self.run_tool(command, self.renderer("drop_word"))
            self.assertEqual(code, 1, output)
            self.assertIn("content page 1", output)
            self.assertEqual(self.baseline.read_bytes(), saved)

    def test_check_fails_on_worse_score(self):
        self.record()
        code, output, _ = self.run_tool("check", self.renderer("colour"))
        self.assertEqual(code, 1, output)
        self.assertIn("fx fail tolerant", self.line(output))
        self.assertTrue((self.out / "fx-p1-chromium.png").exists())
        code, output, _ = self.run_tool("check", self.renderer("move_word"))
        self.assertEqual(code, 1, output)
        self.assertIn("word_delta_pt 1.000 > 0.000", self.line(output))

    def test_check_fails_when_matching_pages_or_text_stop_matching(self):
        self.record()
        code, output, _ = self.run_tool("check", self.renderer("extra_page"))
        self.assertEqual(code, 1, output)
        self.assertIn("pages 2 != 1", self.line(output))
        code, output, _ = self.run_tool("check", self.renderer("drop_word"))
        self.assertEqual(code, 1, output)
        self.assertIn("text differs", self.line(output))

    def test_ratchet_refuses_mixed_improvement(self):
        self.record("colour")
        before = self.baseline.read_text()
        # The bar now matches Chromium (tolerant improves) but a word moved 1 pt (worse).
        code, output, _ = self.run_tool("ratchet", self.renderer("move_word"))
        self.assertEqual(code, 1, output)
        self.assertIn("fx fail", self.line(output))
        self.assertEqual(self.baseline.read_text(), before)

    def test_ratchet_takes_a_clear_improvement(self):
        self.record("colour")
        code, output, _ = self.run_tool("ratchet", self.renderer())
        self.assertEqual(code, 0, output)
        self.assertIn("fx ok ratcheted", self.line(output))
        self.assertEqual(json.loads(self.baseline.read_text())["fixtures"]["fx"]["tolerant"], 0.0)

    def test_ratchet_records_page_counts_that_come_to_match(self):
        # Words still differ (inf) and the pixels of the shared page are unchanged; only the
        # page count improves.
        self.record("extra_page+drop_word")
        code, output, _ = self.run_tool("ratchet", self.renderer("drop_word"))
        self.assertEqual(code, 0, output)
        self.assertIn("fx ok ratcheted pages 1 = 1", self.line(output))
        self.assertEqual(json.loads(self.baseline.read_text())["fixtures"]["fx"]["pages"], [1, 1])
        # Now recorded, a return to an extra page fails the check.
        code, output, _ = self.run_tool("check", self.renderer("extra_page+drop_word"))
        self.assertEqual(code, 1, output)
        self.assertIn("pages 2 != 1 (were equal)", self.line(output))

    def test_ratchet_records_text_that_comes_to_match(self):
        self.record("garble_text")
        self.assertFalse(json.loads(self.baseline.read_text())["fixtures"]["fx"]["text"])
        code, output, _ = self.run_tool("ratchet", self.renderer())
        self.assertEqual(code, 0, output)
        self.assertIn("fx ok ratcheted text now the same", self.line(output))
        self.assertTrue(json.loads(self.baseline.read_text())["fixtures"]["fx"]["text"])

    def test_ratchet_keeps_a_measure_that_got_worse_within_its_margin(self):
        # The bar is fixed (tolerant improves); a word moved 0.2 pt, inside the 0.25 pt margin.
        self.record("colour")
        code, output, _ = self.run_tool("ratchet", self.renderer("nudge_word"))
        self.assertEqual(code, 0, output)
        self.assertIn("fx ok ratcheted", self.line(output))
        recorded = json.loads(self.baseline.read_text())["fixtures"]["fx"]
        self.assertEqual((recorded["tolerant"], recorded["word_delta_pt"]), (0.0, 0.0))

    def test_check_fails_when_page_counts_move_further_apart(self):
        self.record("extra_page")
        code, output, _ = self.run_tool("check", self.renderer("two_extra_pages"))
        self.assertEqual(code, 1, output)
        self.assertIn("pages 3 != 1 (were 2 != 1)", self.line(output))

    def test_check_fails_when_every_word_moves_half_a_point_further(self):
        self.record()
        code, output, _ = self.run_tool("check", self.renderer("shift_words"))
        self.assertEqual(code, 1, output)
        self.assertIn("p1 word mean 0.500 pt > 0.000 pt + 0.25", self.line(output))

    def test_infinite_word_mean_round_trips(self):
        self.record("rename_words")
        self.assertEqual(json.loads(self.baseline.read_text())["fixtures"]["fx"]["word_mean_pages"], ["inf"])
        code, output, _ = self.run_tool("check", self.renderer("rename_words"))
        self.assertEqual(code, 0, output)

    def test_check_fails_when_close_words_are_lost(self):
        self.record("drop_word")
        code, output, _ = self.run_tool("check", self.renderer("drop_word+move_word"))
        self.assertEqual(code, 1, output)
        self.assertIn("words_close 1 < 2", self.line(output))

    def test_check_fails_every_fixture_when_the_fonts_changed(self):
        self.record()
        (self.fonts / "B.ttf").write_bytes(b"font b, revised")
        for command in ("check", "ratchet", "record"):
            code, output, _ = self.run_tool(command, self.renderer())
            self.assertEqual(code, 1, output)
            self.assertIn("fx fail references were rendered with other fonts", self.line(output))

    def test_ratchet_leaves_an_unchanged_fixture(self):
        self.record("colour")
        before = self.baseline.read_text()
        code, output, _ = self.run_tool("ratchet", self.renderer("colour+pixel"))
        self.assertEqual(code, 0, output)
        self.assertIn("fx ok unchanged", self.line(output))
        self.assertEqual(self.baseline.read_text(), before)

    def test_missing_reference_fails_the_fixture(self):
        self.record()
        (self.references / "fx.pdf").unlink()
        for command in ("score", "check", "ratchet"):
            code, output, _ = self.run_tool(command, self.renderer())
            self.assertEqual(code, 1, output)
            self.assertIn("fx fail no Chromium reference", self.line(output))

    def test_record_refuses_when_a_reference_is_missing(self):
        (self.references / "fx.pdf").unlink()
        code, output, _ = self.run_tool("record", self.renderer())
        self.assertEqual(code, 1, output)
        self.assertFalse(self.baseline.exists())

    def test_html_fixture_without_chromium_flag_fails(self):
        self.fixtures[0]["chromium"] = False
        code, output, _ = self.run_tool("score", self.renderer())
        self.assertEqual(code, 1, output)
        self.assertIn("fx fail html fixture without a Chromium reference", self.line(output))

    def test_check_fails_when_the_reference_changed_since_record(self):
        self.record()
        (self.references / "fx.pdf").write_text(json.dumps(SCENE) + " ")
        code, output, _ = self.run_tool("check", self.renderer())
        self.assertEqual(code, 1, output)
        self.assertIn("reference changed", self.line(output))

    def test_check_fails_without_a_baseline_entry(self):
        code, output, _ = self.run_tool("check", self.renderer())
        self.assertEqual(code, 1, output)
        self.assertIn("fx fail no baseline", self.line(output))

    def test_baseline_entry_without_a_fixture_fails(self):
        recorded = self.record()
        recorded["fixtures"]["gone"] = recorded["fixtures"]["fx"]
        self.baseline.write_text(json.dumps(recorded))
        code, output, _ = self.run_tool("check", self.renderer())
        self.assertEqual(code, 1, output)
        self.assertEqual(self.line(output, "gone"), "gone fail in chromium-baseline.json but not in the corpus")

    def test_render_error_is_a_failure(self):
        self.record()
        code, output, _ = self.run_tool("check", self.renderer("fail"))
        self.assertEqual(code, 1, output)
        self.assertEqual(self.line(output), "fx error pressjet: the layout cannot be built")

    def test_refuses_to_run_outside_the_pinned_image(self):
        code, _, stderr = self.run_tool("score", self.renderer(), env={})
        self.assertEqual(code, 2)
        self.assertIn("--allow-host-poppler", stderr)


class ReferenceTest(unittest.TestCase):
    def test_reference_posts_index_html_with_the_pinned_form(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = pathlib.Path(tmp)
            (tmp / "a.html").write_text("<p>a</p>")
            fixtures = [{"id": "a", "kind": "html", "path": str(tmp / "a.html"), "chromium": True},
                        {"id": "b", "kind": "json", "path": str(tmp / "b.json"), "chromium": False}]
            sent = []

            def convert(body, content_type):
                sent.append((body, content_type))
                return b"%PDF-1.4 fake"

            with contextlib.redirect_stdout(io.StringIO()):
                failed = chromium.write_references(fixtures, tmp / "reference", convert)
            self.assertFalse(failed)
            self.assertEqual((tmp / "reference/a.pdf").read_bytes(), b"%PDF-1.4 fake")
            self.assertFalse((tmp / "reference/b.pdf").exists())
            self.assertEqual(len(sent), 1)
            body, content_type = sent[0]
            boundary = content_type.split("boundary=", 1)[1]
            self.assertTrue(content_type.startswith("multipart/form-data"))
            self.assertIn(b'name="files"; filename="index.html"', body)
            self.assertIn(b"<p>a</p>", body)
            for name, value in (("preferCssPageSize", "true"), ("printBackground", "true")):
                self.assertIn(f'name="{name}"\r\n\r\n{value}\r\n'.encode(), body)
            # No margin fields: Gotenberg's defaults (Chromium's print margins) apply where the
            # CSS sets no @page margin.
            self.assertNotIn(b'name="margin', body)
            self.assertTrue(body.endswith(f"--{boundary}--\r\n".encode()))

    def test_reference_reports_a_failed_conversion(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = pathlib.Path(tmp)
            (tmp / "a.html").write_text("<p>a</p>")
            fixtures = [{"id": "a", "kind": "html", "path": str(tmp / "a.html"), "chromium": True}]

            def convert(body, content_type):
                raise RuntimeError("HTTP 500: chromium crashed")

            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                failed = chromium.write_references(fixtures, tmp / "reference", convert)
            self.assertTrue(failed)
            self.assertEqual(out.getvalue().strip(), "a error HTTP 500: chromium crashed")
            self.assertFalse((tmp / "reference/a.pdf").exists())

    def test_fonts_digest_covers_names_and_contents_in_order(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = pathlib.Path(tmp)
            (tmp / "B.ttf").write_bytes(b"b")
            (tmp / "A.ttf").write_bytes(b"a")
            (tmp / "OFL.txt").write_text("not a font")
            first = chromium.fonts_digest(tmp)
            self.assertRegex(first, r"^[0-9a-f]{64}$")
            (tmp / "OFL.txt").write_text("still not a font")
            self.assertEqual(chromium.fonts_digest(tmp), first)
            (tmp / "A.ttf").rename(tmp / "C.ttf")
            self.assertNotEqual(chromium.fonts_digest(tmp), first)

    def test_version_record_carries_the_fonts_digest(self):
        with tempfile.TemporaryDirectory() as tmp:
            (pathlib.Path(tmp) / "A.ttf").write_bytes(b"a")
            versions = chromium.version_record("9.10.3", "156.0.8078.108", pathlib.Path(tmp))
            self.assertEqual(set(versions), {"gotenberg", "chromium", "image", "fonts"})
            self.assertEqual(versions["fonts"], chromium.fonts_digest(pathlib.Path(tmp)))

    def test_chromium_version_is_parsed(self):
        self.assertEqual(chromium.parse_chromium_version("Chromium 156.0.8078.108 built on Debian GNU/Linux 13\n"),
                         "156.0.8078.108")

    def test_image_digest_comes_from_the_dockerfile(self):
        image = chromium.pinned_image()
        self.assertRegex(image, r"^gotenberg/gotenberg:9\.10\.3@sha256:[0-9a-f]{64}$")


if __name__ == "__main__":
    unittest.main()
