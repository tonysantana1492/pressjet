"""Gate A tests: a fake renderer writes a scene description instead of a PDF and a fake poppler
rasterizes it at 144 ppi, so the comparison logic runs on synthetic A4 pages without the engine.

    python3 -m unittest bench/fidelity/test_golden.py
"""
import contextlib
import hashlib
import io
import json
import os
import pathlib
import struct
import subprocess
import sys
import tempfile
import textwrap
import unittest
import zlib
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import golden  # noqa: E402
import pixels  # noqa: E402

SCALE = 2  # pixels per point at 144 ppi

# One A4 page: a coloured header bar, a 1 pt x 40 pt table border and a line of words.
SCENE = {
    "pages": [{
        "size": [595, 842],
        "rects": [
            {"name": "bar", "box": [48, 48, 200, 20], "rgb": [51, 102, 204]},
            {"name": "border", "box": [100, 300, 1, 40], "rgb": [0, 0, 0]},
            {"name": "rule", "box": [48, 400, 400, 0.5], "rgb": [221, 221, 221]},
            {"name": "panel", "box": [300, 500, 200, 200], "rgb": [128, 128, 128]},
        ],
        "words": [
            {"text": "Invoice", "box": [48, 100, 40, 10]},
            {"text": "Freight", "box": [100, 100, 36, 10]},
            {"text": "charge", "box": [140, 100, 32, 10]},
        ],
    }]
}

# Each mode is applied by the fake renderer to the scene it reads.
FAKE_RENDERER = textwrap.dedent("""\
    #!{python}
    import json, os, sys
    MODE = {mode!r}
    args = sys.argv[1:]
    if args[0] == "template":
        source, out = args[2], args[4]
    elif args[0] == "compile":
        source, out = args[1], None
    else:
        source, out = args[1], args[args.index("-o") + 1]
    if MODE == "fail":
        sys.stderr.write("pressjet: the layout cannot be built\\nsecond line\\n")
        sys.exit(1)
    if MODE == "empty_tree" and out is None:
        sys.exit(0)  # compile succeeds and prints nothing
    if MODE == "bytes_compile_fails" and out is None:
        sys.stderr.write("pressjet: cannot compile\\n")
        sys.exit(1)
    scene = json.load(open(source))
    page = scene["pages"][0]
    if MODE == "tree":
        scene["tree"] = {{"children": ["a different tree"]}}  # the same look, another compiled document
    elif MODE == "random_tree" and out is None:  # only the compiled tree varies
        scene["tree"] = {{"nonce": os.urandom(8).hex()}}
    if MODE in ("bytes", "bytes_compile_fails"):
        scene["producer"] = "a different producer string"
    elif MODE == "noise":
        # Scattered single-pixel differences along word edges, as antialiasing produces.
        page["pixels"] = [[2 * w["box"][0] + i, 2 * w["box"][1] + 3 * i, [90, 90, 90]]
                          for w in page["words"] for i in range(6)]
    elif MODE == "move_word":
        page["words"][1]["box"][0] += 0.6
    elif MODE == "drop_border":
        page["rects"] = [r for r in page["rects"] if r["name"] != "border"]
    elif MODE == "hue_panel":
        page["rects"][-1]["rgb"] = [191, 96, 96]  # same channel sum as the grey
    elif MODE == "red_text":
        for w in page["words"]:
            w["rgb"] = [64, 0, 0]
    elif MODE == "drop_rule":
        page["rects"] = [r for r in page["rects"] if r["name"] != "rule"]
    elif MODE == "colour":
        page["rects"][0]["rgb"] = [204, 51, 51]
    elif MODE == "extra_page":
        scene["pages"].append(json.loads(json.dumps(page)))
    elif MODE == "random":
        scene["nonce"] = os.urandom(8).hex()
    if out is None:
        json.dump(scene.get("tree"), sys.stdout, sort_keys=True)
        sys.exit(0)
    with open(out, "w") as f:
        json.dump(scene, f, sort_keys=True)
""")


class FakePoppler:
    """Reads the fake renderer's scene as poppler would read a PDF."""

    def version(self):
        return "25.03.0-fake"

    def _scene(self, pdf):
        return json.loads(pathlib.Path(pdf).read_text())

    def pages(self, pdf):
        return len(self._scene(pdf)["pages"])

    def text(self, pdf):
        return [" ".join(w["text"] for w in p["words"]) + "\n" for p in self._scene(pdf)["pages"]]

    def words(self, pdf):
        return [[(w["text"], w["box"][0], w["box"][1], w["box"][0] + w["box"][2], w["box"][1] + w["box"][3])
                 for w in p["words"]] for p in self._scene(pdf)["pages"]]

    def raster(self, pdf, number):
        page = self._scene(pdf)["pages"][number - 1]
        width, height = page["size"][0] * SCALE, page["size"][1] * SCALE
        data = bytearray(b"\xff" * (width * height * 3))

        def fill(box, rgb):
            x0, y0 = round(box[0] * SCALE), round(box[1] * SCALE)
            x1, y1 = round((box[0] + box[2]) * SCALE), round((box[1] + box[3]) * SCALE)
            for y in range(y0, y1):
                data[(y * width + x0) * 3:(y * width + x1) * 3] = bytes(rgb) * (x1 - x0)

        for rect in page["rects"]:
            fill(rect["box"], rect["rgb"])
        for word in page["words"]:
            fill(word["box"], word.get("rgb", [0, 0, 0]))
        for x, y, rgb in page.get("pixels", []):
            data[(y * width + x) * 3:(y * width + x) * 3 + 3] = bytes(rgb)
        return pixels.Image(width, height, bytes(data))


class GateTest(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.out = self.dir / "out"
        self.golden = self.dir / "golden.json"
        source = self.dir / "fx.json"
        source.write_text(json.dumps(SCENE))
        self.fixtures = [{"id": "fx", "kind": "json", "path": str(source), "data": None, "chromium": False}]
        self.baseline = self.renderer("same")

    def renderer(self, mode):
        path = self.dir / f"pressjet-{mode}"
        if not path.exists():
            path.write_text(FAKE_RENDERER.format(python=sys.executable, mode=mode))
            path.chmod(0o755)
        return str(path)

    def run_tool(self, *argv, env=None):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = golden.main(list(argv), poppler=FakePoppler(), fixtures=self.fixtures, golden_path=self.golden,
                               out=self.out, baseline_bin=lambda commit: self.baseline,
                               env={"PRESSJET_FIDELITY_CONTAINER": "1"} if env is None else env)
        return code, stdout.getvalue(), stderr.getvalue()

    def line(self, output, fixture="fx"):
        lines = [line for line in output.splitlines() if line.split(" ", 1)[0] == fixture]
        self.assertEqual(len(lines), 1, output)
        return lines[0]

    def record(self):
        code, output, _ = self.run_tool("record", self.baseline)
        self.assertEqual(code, 0, output)

    def check(self, mode, require):
        return self.run_tool("check", self.renderer(mode), "--require", require)

    def review_image(self):
        return self.out / "fx-p1-diff.png"

    def test_html_candidates_request_chromium_pagination_even_with_old_baselines(self):
        self.with_html_fixture()
        gate = golden.Gate(self.fixtures, self.golden, self.out, FakePoppler(), None)
        with mock.patch.object(golden, "supports_pagination", return_value=False), \
             mock.patch.object(golden, "render") as render:
            for fixture, role, expected in [(self.fixtures[0], "candidate", None),
                                            (self.fixtures[1], "baseline", None),
                                            (self.fixtures[1], "candidate", "chromium")]:
                gate.render(self.baseline, fixture, role)
                self.assertEqual(render.call_args.kwargs["pagination"], expected)

    def test_record_writes_the_baseline_commit_and_pdf_hash(self):
        self.record()
        recorded = json.loads(self.golden.read_text())
        self.assertEqual(recorded["poppler"], "25.03.0-fake")
        expected = hashlib.sha256((self.out / "golden/record-1/fx.pdf").read_bytes()).hexdigest()
        self.assertEqual(
            recorded["fixtures"], {"fx": {"baseline": golden.BASELINE, "pdf": expected}}
        )

    def test_check_passes_on_identical_output(self):
        self.record()
        for require in ("bytes", "visual"):
            code, output, _ = self.check("same", require)
            self.assertEqual(code, 0, output)
            self.assertTrue(self.line(output).startswith("fx ok"), output)
            self.assertIn("poppler 25.03.0-fake", output.splitlines()[0])

    def test_bytes_level_fails_when_pdf_hash_differs(self):
        self.record()
        code, output, _ = self.check("bytes", "bytes")
        self.assertEqual(code, 1, output)
        self.assertTrue(self.line(output).startswith("fx fail pdf "), output)
        # The same output passes the visual level: only the bytes changed.
        code, output, _ = self.check("bytes", "visual")
        self.assertEqual(code, 0, output)
        self.assertTrue(self.line(output).startswith("fx ok visual"), output)

    def test_visual_level_passes_on_antialiasing_noise(self):
        self.record()
        code, output, _ = self.check("noise", "visual")
        self.assertEqual(code, 0, output)
        self.assertTrue(self.line(output).startswith("fx ok visual"), output)
        self.assertFalse(self.review_image().exists())

    def test_visual_level_fails_on_a_moved_word(self):
        self.record()
        code, output, _ = self.check("move_word", "visual")
        self.assertEqual(code, 1, output)
        self.assertIn("fx fail p1 word 'Freight' moved 0.60 pt", self.line(output))
        self.assertTrue(self.review_image().exists())

    def test_visual_level_fails_on_a_missing_border(self):
        self.record()
        code, output, _ = self.check("drop_border", "visual")
        self.assertEqual(code, 1, output)
        self.assertIn("fx fail p1 pixels", self.line(output))
        self.assertTrue(self.review_image().exists())

    def test_visual_level_fails_on_a_missing_faint_rule(self):
        # A #dddddd 0.5 pt rule differs from white by 34: below the pixel rule, caught by its ink.
        self.record()
        code, output, _ = self.check("drop_rule", "visual")
        self.assertEqual(code, 1, output)
        self.assertIn("p1 ink 102 in rows", self.line(output))
        self.assertTrue(self.review_image().exists())

    def test_visual_level_fails_on_a_colour_change(self):
        self.record()
        code, output, _ = self.check("colour", "visual")
        self.assertEqual(code, 1, output)
        self.assertIn("fx fail p1 pixels", self.line(output))
        self.assertPng(self.review_image(), (595 * SCALE) * 3 + 2 * pixels.GAP, 842 * SCALE)

    def test_page_count_mismatch_is_reported_not_raised(self):
        self.record()
        code, output, _ = self.check("extra_page", "visual")
        self.assertEqual(code, 1, output)
        self.assertEqual(self.line(output), "fx fail pages 2 != 1")

    def test_candidate_render_error_is_a_failure(self):
        self.record()
        for require in ("bytes", "visual"):
            code, output, _ = self.check("fail", require)
            self.assertEqual(code, 1, output)
            self.assertEqual(self.line(output), "fx error pressjet: the layout cannot be built")

    def test_record_refuses_nondeterministic_renderer(self):
        code, output, _ = self.run_tool("record", self.renderer("random"))
        self.assertEqual(code, 1, output)
        self.assertTrue(self.line(output).startswith("fx fail nondeterministic "), output)
        self.assertFalse(self.golden.exists())

    def test_accept_bytes_refuses_a_visible_change(self):
        self.record()
        before = self.golden.read_text()
        code, output, _ = self.run_tool("accept-bytes", self.renderer("colour"))
        self.assertEqual(code, 1, output)
        self.assertIn("fx fail p1 pixels", self.line(output))
        self.assertEqual(self.golden.read_text(), before)

    def test_accept_bytes_takes_an_invisible_change(self):
        self.record()
        code, output, _ = self.run_tool("accept-bytes", self.renderer("bytes"))
        self.assertEqual(code, 0, output)
        code, output, _ = self.check("bytes", "bytes")
        self.assertEqual(code, 0, output)
        recorded = json.loads(self.golden.read_text())
        self.assertEqual(recorded["fixtures"]["fx"]["baseline"], golden.BASELINE)

    def test_accept_visual_moves_the_fixture_to_the_current_commit(self):
        self.record()
        code, output, _ = self.run_tool("accept-visual", self.renderer("colour"), "--fixture", "fx",
                                        "--reason", "new header colour",
                                        env=self.accept_env())
        self.assertEqual(code, 0, output)
        entry = json.loads(self.golden.read_text())["fixtures"]["fx"]
        self.assertEqual(entry["baseline"], "abc1234")
        self.assertEqual(entry["reason"], "new header colour")
        self.assertEqual(entry["baseline_pdf"], entry["pdf"])
        self.assertEqual(self.check("colour", "bytes")[0], 0)

    def accept_env(self, **extra):
        return {"PRESSJET_FIDELITY_CONTAINER": "1", "FIDELITY_COMMIT": "abc1234", "FIDELITY_DIRTY": "0", **extra}

    def test_accept_visual_refuses_a_dirty_tree(self):
        self.record()
        before = self.golden.read_text()
        with self.assertRaises(SystemExit) as refused:
            self.run_tool("accept-visual", self.renderer("colour"), "--fixture", "fx", "--reason", "r",
                          env=self.accept_env(FIDELITY_DIRTY="1"))
        self.assertIn("uncommitted changes", str(refused.exception))
        self.assertEqual(self.golden.read_text(), before)

    def test_accept_visual_refuses_a_commit_that_is_not_an_id(self):
        self.record()
        for commit in ("main", "../../x", "-c", "ABC1234"):
            with self.assertRaises(SystemExit):
                self.run_tool("accept-visual", self.renderer("colour"), "--fixture", "fx", "--reason", "r",
                              env=self.accept_env(FIDELITY_COMMIT=commit))

    def test_visual_fails_when_the_accepted_baseline_does_not_reproduce(self):
        # The fixture is moved to abc1234 with the colour output, but abc1234's binary renders the
        # original: a changed candidate cannot be judged against it.
        self.record()
        self.run_tool("accept-visual", self.renderer("colour"), "--fixture", "fx", "--reason", "r",
                      env=self.accept_env())
        code, output, _ = self.check("noise", "visual")
        self.assertEqual(code, 1, output)
        self.assertIn("fx fail baseline abc1234 renders", self.line(output))

    def test_visual_refuses_a_baseline_that_is_not_a_commit_id(self):
        self.record()
        golden_json = json.loads(self.golden.read_text())
        golden_json["fixtures"]["fx"]["baseline"] = "../main"
        self.golden.write_text(json.dumps(golden_json))
        code, output, _ = self.check("noise", "visual")
        self.assertEqual(code, 1, output)
        self.assertIn("fx error golden.json baseline: not a commit id", self.line(output))

    def test_golden_entry_without_a_fixture_fails(self):
        self.record()
        golden_json = json.loads(self.golden.read_text())
        golden_json["fixtures"]["gone"] = golden_json["fixtures"]["fx"]
        self.golden.write_text(json.dumps(golden_json))
        code, output, _ = self.check("same", "bytes")
        self.assertEqual(code, 1, output)
        self.assertEqual(self.line(output, "gone"), "gone fail in golden.json but not in the corpus")
        self.assertTrue(self.line(output).startswith("fx ok"))

    def test_empty_corpus_fails(self):
        self.fixtures = []
        code, _, error = self.run_tool("check", self.baseline, "--require", "bytes")
        self.assertEqual(code, 1)
        self.assertIn("no fixtures", error)

    def test_visual_level_fails_on_a_hue_shift_that_keeps_the_ink(self):
        self.record()
        for mode in ("hue_panel", "red_text"):
            code, output, _ = self.check(mode, "visual")
            self.assertEqual(code, 1, output)
            self.assertIn("fx fail p1 pixels", self.line(output))

    def with_html_fixture(self):
        """The corpus gains an html fixture `page` beside the json fixture `fx`."""
        source = self.dir / "page.html"
        source.write_text(json.dumps({**SCENE, "tree": {"children": ["a tree"]}}))
        self.fixtures.append({"id": "page", "kind": "html", "path": str(source), "data": None, "chromium": False})

    def tree_entry(self, fixture="page"):
        return json.loads(self.golden.read_text())["fixtures"][fixture]

    def test_tree_level_ignores_pdf_and_fails_on_tree_change(self):
        self.with_html_fixture()
        self.record()
        # The PDF looks different but the compiled tree is the same: the html compiler is unchanged.
        code, output, _ = self.check("colour", "tree")
        self.assertEqual(code, 0, output)
        self.assertEqual(self.line(output, "page"), "page ok tree")
        # The tree differs while the PDF looks the same: the compiler changed.
        code, output, _ = self.check("tree", "tree")
        self.assertEqual(code, 1, output)
        self.assertTrue(self.line(output, "page").startswith("page fail tree "), output)
        # Fixtures that do not go through the html compiler are not part of this gate.
        self.assertEqual(self.line(output, "fx"), "fx ok not an html fixture")
        self.assertEqual(self.check("tree", "visual")[0], 0)

    def test_tree_level_reports_a_compile_error_and_a_missing_hash(self):
        self.with_html_fixture()
        self.record()
        code, output, _ = self.check("fail", "tree")
        self.assertEqual(code, 1, output)
        self.assertEqual(self.line(output, "page"), "page error pressjet: the layout cannot be built")
        golden_json = json.loads(self.golden.read_text())
        del golden_json["fixtures"]["page"]["tree"]
        self.golden.write_text(json.dumps(golden_json))
        code, output, _ = self.check("same", "tree")
        self.assertEqual(code, 1, output)
        self.assertIn("page fail no tree hash; run record", output)

    def test_record_stores_the_tree_hash_of_html_fixtures_only(self):
        self.with_html_fixture()
        self.record()
        self.assertNotIn("tree", self.tree_entry("fx"))
        expected = hashlib.sha256((self.out / "golden/record-1/page.tree.json").read_bytes()).hexdigest()
        self.assertEqual(self.tree_entry()["tree"], expected)

    def test_record_refuses_a_nondeterministic_tree(self):
        self.with_html_fixture()
        code, output, _ = self.run_tool("record", self.renderer("random_tree"))
        self.assertEqual(code, 1, output)
        self.assertTrue(self.line(output, "page").startswith("page fail nondeterministic tree "), output)
        self.assertFalse(self.golden.exists())

    def test_accept_bytes_takes_a_new_tree_only_with_an_equivalent_pdf(self):
        self.with_html_fixture()
        self.record()
        before = self.golden.read_text()
        code, output, _ = self.run_tool("accept-bytes", self.renderer("colour"))
        self.assertEqual(code, 1, output)
        self.assertEqual(self.golden.read_text(), before)
        code, output, _ = self.run_tool("accept-bytes", self.renderer("tree"))
        self.assertEqual(code, 0, output)
        self.assertNotEqual(self.tree_entry()["tree"], json.loads(before)["fixtures"]["page"]["tree"])
        self.assertEqual(self.check("tree", "tree")[0], 0)
        self.assertEqual(self.check("tree", "bytes")[0], 0)

    def test_an_empty_compile_output_is_an_error(self):
        self.with_html_fixture()
        code, output, _ = self.run_tool("record", self.renderer("empty_tree"))
        self.assertEqual(code, 1, output)
        self.assertEqual(self.line(output, "page"), "page error compile printed nothing")
        self.assertFalse(self.golden.exists())
        self.record()
        code, output, _ = self.check("empty_tree", "tree")
        self.assertEqual(code, 1, output)
        self.assertEqual(self.line(output, "page"), "page error compile printed nothing")

    def test_accept_bytes_keeps_the_pdf_hash_when_the_tree_cannot_be_compiled(self):
        self.with_html_fixture()
        self.record()
        before = json.loads(self.golden.read_text())["fixtures"]
        code, output, _ = self.run_tool("accept-bytes", self.renderer("bytes_compile_fails"))
        self.assertEqual(code, 1, output)
        after = json.loads(self.golden.read_text())["fixtures"]
        self.assertEqual(after["page"], before["page"])
        self.assertNotEqual(after["fx"]["pdf"], before["fx"]["pdf"])  # the other fixture was taken

    def test_accept_visual_takes_the_candidates_tree(self):
        self.with_html_fixture()
        self.record()
        code, output, _ = self.run_tool("accept-visual", self.renderer("tree"), "--fixture", "page",
                                        "--reason", "new tree", env=self.accept_env())
        self.assertEqual(code, 0, output)
        self.assertEqual(self.check("tree", "tree")[0], 0)

    def test_refuses_to_run_outside_the_pinned_container(self):
        code, _, error = self.run_tool("record", self.baseline, env={})
        self.assertEqual(code, 2)
        self.assertIn("--allow-host-poppler", error)
        self.assertFalse(self.golden.exists())
        code, output, _ = self.run_tool("record", self.baseline, "--allow-host-poppler", env={})
        self.assertEqual(code, 0, output)

    def assertPng(self, path, width, height):
        data = path.read_bytes()
        self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
        position, chunks = 8, {}
        while position < len(data):
            (length,) = struct.unpack(">I", data[position:position + 4])
            kind = data[position + 4:position + 8]
            body = data[position + 8:position + 8 + length]
            (crc,) = struct.unpack(">I", data[position + 8 + length:position + 12 + length])
            self.assertEqual(crc, zlib.crc32(kind + body))
            chunks[kind] = chunks.get(kind, b"") + body
            position += 12 + length
        self.assertEqual(struct.unpack(">IIBB", chunks[b"IHDR"][:10]), (width, height, 8, 2))
        self.assertEqual(len(zlib.decompress(chunks[b"IDAT"])), height * (1 + width * 3))


class PixelsTest(unittest.TestCase):
    def image(self, width, height, rgb=(255, 255, 255)):
        return pixels.Image(width, height, bytes(rgb) * (width * height))

    def test_ppm_round_trip_with_comment(self):
        image = pixels.read_ppm(b"P6\n# poppler\n2 1\n255\n\x00\x01\x02\x03\x04\x05")
        self.assertEqual((image.width, image.height, image.data), (2, 1, b"\x00\x01\x02\x03\x04\x05"))
        self.assertEqual(pixels.read_ppm(pixels.write_ppm(image)).data, image.data)

    def test_difference_counts_only_channels_beyond_the_threshold(self):
        a = self.image(32, 32)
        b = bytearray(a.data)
        b[0:3] = bytes([255 - 32, 255, 255])  # exactly 32: not a difference
        b[3:6] = bytes([255, 255 - 33, 255])  # 33: a difference
        diff = pixels.compare(a, pixels.Image(32, 32, bytes(b)), channel=32, tile=16)
        self.assertEqual(diff.count, 1)
        self.assertAlmostEqual(diff.worst_tile, 1 / 256)
        self.assertEqual(diff.worst_tile_at, (0, 0))

    def test_size_mismatch_is_reported(self):
        diff = pixels.compare(self.image(4, 4), self.image(4, 5), channel=32, tile=16)
        self.assertEqual(diff.size_mismatch, "4x5 != 4x4")

    def page(self, rects):
        width, height = 300, 200
        data = bytearray(b"\xff" * (width * height * 3))
        for x0, y0, x1, y1, rgb in rects:
            for y in range(y0, y1):
                data[(y * width + x0) * 3:(y * width + x1) * 3] = bytes(rgb) * (x1 - x0)
        return pixels.Image(width, height, bytes(data))

    def band(self, a, b):
        bands = pixels.band_ink(a, b, (golden.BAND_WIDTH,), golden.BAND_SEGMENT, (golden.BAND_SLOPE,))
        return bands.worst[golden.BAND_WIDTH, golden.BAND_SLOPE][0]

    GLYPHS = [(20 + 9 * i, 40, 26 + 9 * i, 52, (0, 0, 0)) for i in range(20)]

    def test_band_check_passes_glyphs_snapped_a_pixel(self):
        down = [(x0, y0 + 1, x1, y1 + 1, rgb) for x0, y0, x1, y1, rgb in self.GLYPHS]
        right = [(x0 + 1, y0, x1 + 1, y1, rgb) for x0, y0, x1, y1, rgb in self.GLYPHS]
        self.assertEqual(self.band(self.page(self.GLYPHS), self.page(down)), 0)
        self.assertEqual(self.band(self.page(self.GLYPHS), self.page(right)), 0)

    def test_band_check_allows_an_edge_requantized(self):
        # A black bar's antialiased edge column loses a quarter pixel of coverage (31 -> 109).
        bar = [(100, 20, 104, 180, (0, 0, 0))]
        a = self.page(bar + [(104, 20, 105, 180, (31, 31, 31)), (105, 20, 106, 180, (109, 109, 109))])
        b = self.page(bar + [(104, 20, 105, 180, (109, 109, 109)), (105, 20, 106, 180, (109, 109, 109))])
        self.assertLessEqual(self.band(a, b), golden.BAND)

    def test_band_check_fails_a_removed_faint_line(self):
        rule = [(20, 120, 280, 121, (221, 221, 221))]
        self.assertGreater(self.band(self.page(self.GLYPHS + rule), self.page(self.GLYPHS)), golden.BAND)
        # Also when antialiasing splits it over two rows.
        split = [(20, 120, 280, 121, (238, 238, 238)), (20, 121, 280, 122, (238, 238, 238))]
        self.assertGreater(self.band(self.page(self.GLYPHS + split), self.page(self.GLYPHS)), golden.BAND)

    def test_blend_test_catches_a_hue_shifted_grey_panel(self):
        grey = self.page([(50, 50, 250, 150, (128, 128, 128))])
        for rgb in ((191, 96, 96), (96, 128, 160), (153, 153, 77)):
            diff = pixels.compare(grey, self.page([(50, 50, 250, 150, rgb)]), channel=golden.CHANNEL,
                                  tile=golden.TILE_SIZE, reach=golden.REACH, hue=golden.HUE)
            self.assertGreater(diff.worst_tile, golden.TILE, rgb)
            self.assertEqual(diff.raw_count, 0, rgb)  # no channel moves by more than 96

    def test_blend_test_passes_antialiasing_between_the_colours_around(self):
        # A blue edge re-quantized: the new value is still a blend of blue and white.
        a = self.page([(100, 20, 104, 180, (40, 60, 200)), (104, 20, 105, 180, (120, 135, 225))])
        b = self.page([(100, 20, 104, 180, (40, 60, 200)), (104, 20, 105, 180, (200, 207, 245))])
        diff = pixels.compare(a, b, channel=golden.CHANNEL, tile=golden.TILE_SIZE, reach=golden.REACH,
                              hue=golden.HUE)
        self.assertEqual(diff.count, 0)

    def test_word_boxes_from_pdftotext_bbox(self):
        xhtml = ('<doc><page width="612.0" height="792.0">'
                 '<word xMin="1.5" yMin="2.0" xMax="3.0" yMax="4.0">A&amp;B</word></page>'
                 '<page width="612.0" height="792.0"></page></doc>')
        self.assertEqual(pixels.parse_bbox(xhtml), [[("A&B", 1.5, 2.0, 3.0, 4.0)], []])


class BaselineTest(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(mock.patch.object(golden, "ROOT", self.dir))
        self.enterContext(mock.patch.object(golden, "BIN_CACHE", self.dir / "target/fidelity/bin"))

    def test_refuses_a_commit_that_is_not_an_id(self):
        for commit in ("main", "../../etc", "c05ade", "C05ADE5"):
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                self.assertEqual(golden.main(["baseline", commit]), 2)
            self.assertIn("not a commit id", stderr.getvalue())
        with self.assertRaises(ValueError):
            golden.checked_commit("-c05ade5")
        self.assertEqual(golden.checked_commit("c05ade5"), "c05ade5")
        self.assertFalse((self.dir / "target").exists())

    def test_build_error_survives_a_failed_cleanup(self):
        def run(args, **kwargs):
            if args[:4] == ["git", "-C", str(self.dir), "worktree"] and args[4] == "add":
                script = pathlib.Path(args[6]) / "scripts/build-binary.sh"
                script.parent.mkdir(parents=True)
                script.write_text("")
                return mock.Mock(returncode=0)
            if args[0] == "sh":
                raise subprocess.CalledProcessError(1, args)
            raise AssertionError(f"unexpected command {args}")

        def cleanup(worktree):
            raise RuntimeError("worktree is busy")

        stderr = io.StringIO()
        with mock.patch.object(golden.subprocess, "run", run), \
                mock.patch.object(golden, "_remove_worktree", cleanup), contextlib.redirect_stderr(stderr):
            with self.assertRaises(subprocess.CalledProcessError):
                golden.build_baseline("c05ade5")
        self.assertIn("worktree is busy", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
