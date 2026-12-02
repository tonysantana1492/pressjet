"""Calibrates Gate A's visual-equivalence thresholds on the real corpus.

    bench/fidelity/run.sh bench/fidelity/calibrate.py <pressjet-bin> [--fixture <id> ...]

Renders every fixture once and derives four PDFs from it by editing the page content streams, so
the engine is untouched:

    offset   harmless: all page content drawn 0.01 pt right and 0.01 pt down
    font     harmless: every font size 0.001 pt larger (glyphs and advances scale, no relayout)
    border   defect:   the first thin filled or stroked path on page 1 (a rule or table border,
                       at least 20 pt long and at most 2 pt thick) removed
    word     defect:   the shortest text run (3 or more glyphs) on page 1 moved 1 pt right
    text     defect:   every text colour on page 1 given +0.25 red (black becomes #400000)
    fill     defect:   the first filled area on page 1 (not a line, not white) recoloured with
                       its channel sum kept (+0.15 on one channel, -0.075 on the others)
    panel    defect:   a #808080 square (up to 300 pt, inside the page) drawn over page 1,
                       recoloured #bf6060 (same sum); compared with the page carrying the grey one

Each variant is compared with the original by `golden.compare_pdfs` under golden.py's thresholds.
Harmless variants must pass and defects must fail; the tool prints one line per fixture and
variant with the measured worst page fraction, worst tile, largest pixel excess, worst ink-band
discrepancy and word shift, then sweeps of the pixel and ink-band thresholds, and exits non-zero
when a variant lands on the wrong side.
"""
import argparse
import json
import os
import pathlib
import re
import sys
import zlib

import build_corpus
import golden

VARIANTS = ("offset", "font", "border", "word", "text", "fill", "panel")
COLOUR = ("text", "fill", "panel")
SWEEP = (32, 48, 64, 80, 96, 112, 128)
HUE_SWEEP = (16, 24, 32, 48)
# segment: (band widths, edge slopes); README.md records a wider sweep (segments 32 and 64, slope 0)
BAND_SWEEP = {64: ((4,), (0.35,)), 128: ((3, 4, 6), (0.25, 0.35, 0.5))}
HARMLESS = ("offset", "font")


class Pdf:
    """Just enough of a PDF to rewrite page content streams: one classic xref table, direct
    stream lengths (what the engine writes)."""

    def __init__(self, data):
        self.data = data
        start = int(re.search(rb"startxref\s+(\d+)\s+%%EOF\s*$", data).group(1))
        table = re.compile(rb"xref\s+0 (\d+)\s+").match(data, start)
        if not table or data.count(b"startxref") != 1:
            raise ValueError("needs a single classic xref table")
        count, position = int(table.group(1)), table.end()
        self.offsets = {}
        for number in range(count):
            entry = data[position:position + 20]
            if entry[17:18] == b"n":
                self.offsets[number] = int(entry[:10])
            position += 20
        self.xref = start
        self.trailer = data[position:data.index(b"startxref", position)]
        self.edits = {}

    def object(self, number):
        """(dictionary bytes, stream start, stream length) of an object; no stream gives None, None."""
        start = self.offsets[number]
        head = re.compile(rb"%d 0 obj\s*" % number).match(self.data, start)
        depth, position = 0, head.end()
        while True:
            if self.data.startswith(b"<<", position):
                depth, position = depth + 1, position + 2
            elif self.data.startswith(b">>", position):
                depth, position = depth - 1, position + 2
                if depth == 0:
                    break
            else:
                position += 1
        dictionary = self.data[head.end():position]
        stream = re.compile(rb"\s*stream\r?\n").match(self.data, position)
        if not stream:
            return dictionary, None, None
        length = int(re.search(rb"/Length (\d+)", dictionary).group(1))
        return dictionary, stream.end(), length

    def reference(self, number, key):
        found = re.search(rb"/%s\s*(\d+) 0 R" % key, self.object(number)[0])
        return int(found.group(1)) if found else None

    def pages(self):
        """Content stream object numbers, page by page (page objects in `self.page_objects`)."""
        root = int(re.search(rb"/Root (\d+) 0 R", self.trailer).group(1))
        result, self.page_objects = [], []

        def walk(number):
            dictionary = self.object(number)[0]
            if re.search(rb"/Type\s*/Pages\b", dictionary):
                kids = re.search(rb"/Kids\s*\[([^\]]*)\]", dictionary).group(1)
                for kid in re.findall(rb"(\d+) 0 R", kids):
                    walk(int(kid))
            else:
                contents = self.reference(number, b"Contents")
                if contents is None:
                    raise ValueError("page contents must be a single stream")
                result.append(contents)
                self.page_objects.append(number)

        walk(self.reference(root, b"Pages"))
        return result

    def size(self, page):
        """(width, height) of a page's MediaBox, in points."""
        box = re.search(rb"/MediaBox\s*\[([^\]]*)\]", self.object(self.page_objects[page])[0])
        x0, y0, x1, y1 = (float(v) for v in box.group(1).split())
        return x1 - x0, y1 - y0

    def content(self, number):
        dictionary, start, length = self.object(number)
        data = self.data[start:start + length]
        return zlib.decompress(data) if b"/FlateDecode" in dictionary else data

    def replace(self, number, content):
        self.edits[number] = content

    def write(self):
        """The file with edited streams (stored Flate-compressed) and a rebuilt xref table."""
        pieces, cursor, shifts = [], 0, []
        for number in sorted(self.edits, key=lambda n: self.offsets[n]):
            dictionary, start, length = self.object(number)
            encoded = zlib.compress(self.edits[number])
            if b"/FlateDecode" not in dictionary:
                dictionary = dictionary[:-2] + b"/Filter/FlateDecode>>"
            dictionary = re.sub(rb"/Length \d+", b"/Length %d" % len(encoded), dictionary)
            head = self.data.index(b"<<", self.offsets[number])
            pieces.append(self.data[cursor:head])
            replacement = dictionary + b"\nstream\n" + encoded
            pieces.append(replacement)
            shifts.append((self.offsets[number], len(replacement) - (start + length - head)))
            cursor = start + length
        pieces.append(self.data[cursor:self.xref])
        body = b"".join(pieces)

        def moved(offset):
            return offset + sum(delta for at, delta in shifts if at < offset)

        size = max(self.offsets) + 1
        table = [b"xref\n0 %d\n" % size]
        for number in range(size):
            if number in self.offsets:
                table.append(b"%010d 00000 n\r\n" % moved(self.offsets[number]))
            else:
                table.append(b"0000000000 65535 f\r\n")
        return body + b"".join(table) + self.trailer + b"startxref\n%d\n%%%%EOF\n" % len(body)


def _count(result, tile, differs):
    """(worst page fraction, worst tile share) over the recorded pages for a pixel predicate."""
    page_worst = tile_worst = 0.0
    for area, recorded in result.excess:
        tiles, count = {}, 0
        for x, y, excess, blend in recorded:
            if differs(excess, blend):
                count += 1
                key = (x // tile, y // tile)
                tiles[key] = tiles.get(key, 0) + 1
        page_worst = max(page_worst, count / area)
        tile_worst = max(tile_worst, max(tiles.values(), default=0) / (tile * tile))
    return page_worst, tile_worst


def _sweep(result, tile):
    """{"excess T": ..., "hue C": ...}: (worst page fraction, worst tile share) with the range test
    alone at threshold T, and with golden.py's range test plus the blend test at C."""
    measured = {f"excess {t}": _count(result, tile, lambda e, b, t=t: e > t) for t in SWEEP}
    for c in HUE_SWEEP:
        measured[f"hue {c}"] = _count(result, tile, lambda e, b, c=c: e > golden.CHANNEL or b > c)
    return measured


# Page content edits ------------------------------------------------------------------------------

def offset(content):
    return b"q 1 0 0 1 0.01 -0.01 cm\n" + content + b"\nQ\n"


def font(content):
    return re.sub(rb"(/\S+) ([\d.]+) Tf", lambda m: b"%s %s Tf" % (m.group(1), _number(float(m.group(2)) + 0.001)),
                  content)


_BLOCK = re.compile(rb"^q (?:(?!\nQ\n).)*?\nQ\n", re.S | re.M)
_POINT = re.compile(rb"(-?[\d.]+) (-?[\d.]+) [ml]\b")


def border(content):
    """Removes the first thin path (no text) at least 20 pt long and at most 2 pt thick."""
    for block in _BLOCK.finditer(content + b"\n" if not content.endswith(b"\n") else content):
        text = block.group(0)
        if b"BT" in text or not re.search(rb"(?:^|\s)(?:f\*?|S|B\*?|b\*?)(?:\s|$)", text):
            continue
        points = [(float(x), float(y)) for x, y in _POINT.findall(text)]
        for x, y, w, h in re.findall(rb"(-?[\d.]+) (-?[\d.]+) (-?[\d.]+) (-?[\d.]+) re\b", text):
            points += [(float(x), float(y)), (float(x) + float(w), float(y) + float(h))]
        if not points:
            continue
        width = max(p[0] for p in points) - min(p[0] for p in points)
        height = max(p[1] for p in points) - min(p[1] for p in points)
        if min(width, height) <= 2 and max(width, height) >= 20:
            colour = re.search(rb"([\d.]+) ([\d.]+) ([\d.]+) (?:rg|RG)\b", text)
            rgb = "#%02x%02x%02x" % tuple(round(float(v) * 255) for v in colour.groups()) if colour else "?"
            where = (f"{min(p[0] for p in points):.1f},{min(p[1] for p in points):.1f} "
                     f"{width:.1f}x{height:.1f}pt {rgb}")
            return content[:block.start()] + content[block.end():], where
    return None, None


_RUN = re.compile(rb"(1 0 0 -1 )(-?[\d.]+)( -?[\d.]+ Tm)(\[(?:[^\]\\]|\\.)*\]TJ|\((?:[^)\\]|\\.)*\)Tj)", re.S)


def word(content):
    """Moves the shortest text run of three or more glyphs 1 pt right."""
    best = None
    for run in _RUN.finditer(content):
        glyphs = sum(len(_literal(s)) for s in re.findall(rb"\(((?:[^)\\]|\\.)*)\)", run.group(4), re.S)) // 2
        if glyphs >= 3 and (best is None or glyphs < best[1]):
            best = (run, glyphs)
    if best is None:
        return None, None
    run = best[0]
    moved = run.group(1) + _number(float(run.group(2)) + 1) + run.group(3)
    return (content[:run.start()] + moved + content[run.start(4):],
            f"{best[1]} glyphs at x {float(run.group(2)):.2f}")


def _literal(escaped):
    out, i = bytearray(), 0
    while i < len(escaped):
        if escaped[i:i + 1] == b"\\":
            octal = re.match(rb"[0-7]{1,3}", escaped[i + 1:i + 4])
            if octal:
                out.append(int(octal.group(0), 8) & 0xFF)
                i += 1 + len(octal.group(0))
            else:
                out.append(escaped[i + 1])
                i += 2
        else:
            out.append(escaped[i])
            i += 1
    return bytes(out)


def _number(value):
    return (b"%.5f" % value).rstrip(b"0").rstrip(b".")


_TEXT_COLOUR = re.compile(rb"(-?[\d.]+) (-?[\d.]+) (-?[\d.]+) rg(\s*BT)")
_FILL = re.compile(rb"^q (?:(?!\nQ\n).)*?\nQ\n", re.S | re.M)


def text_colour(content):
    def shift(m):
        r = float(m.group(1))
        r = r + 0.25 if r <= 0.75 else r - 0.25
        return b"%s %s %s rg%s" % (_number(r), m.group(2), m.group(3), m.group(4))

    edited, count = _TEXT_COLOUR.subn(shift, content)
    return (edited, f"{count} text colours") if count else (None, None)


def fill_colour(content):
    """Recolours the first filled area (at least 2 pt thick and 100 pt2) that is not white,
    keeping the channel sum."""
    for block in _FILL.finditer(content):
        text = block.group(0)
        if b"BT" in text or not re.search(rb"(?:^|\s)f\*?(?:\s|$)", text):
            continue
        colour = re.search(rb"([\d.]+) ([\d.]+) ([\d.]+) rg\b", text)
        if not colour:
            continue
        rgb = [float(v) for v in colour.groups()]
        if min(rgb) > 0.99:
            continue
        points = [(float(x), float(y)) for x, y in _POINT.findall(text)]
        for x, y, w, h in re.findall(rb"(-?[\d.]+) (-?[\d.]+) (-?[\d.]+) (-?[\d.]+) re\b", text):
            points += [(float(x), float(y)), (float(x) + float(w), float(y) + float(h))]
        if not points:
            continue
        width = max(p[0] for p in points) - min(p[0] for p in points)
        height = max(p[1] for p in points) - min(p[1] for p in points)
        if min(width, height) < 2 or width * height < 100:
            continue
        low = rgb.index(min(rgb))
        sign = 1 if rgb[low] <= 0.85 else -1
        k = low if sign == 1 else rgb.index(max(rgb))
        new = [min(1.0, max(0.0, v - sign * 0.075)) if i != k else v + sign * 0.15 for i, v in enumerate(rgb)]
        hexes = ["#%02x%02x%02x" % tuple(round(v * 255) for v in c) for c in (rgb, new)]
        replaced = text.replace(colour.group(0), b"%s %s %s rg" % tuple(_number(v) for v in new), 1)
        return (content[:block.start()] + replaced + content[block.end():],
                f"{width:.0f}x{height:.0f}pt {hexes[0]} -> {hexes[1]}")
    return None, None


def panel(colour, size):
    """A filled square of up to 300 pt, 20 pt in from the page's lower left corner."""
    side = min(300.0, size[0] - 40, size[1] - 40)
    return b"q %s rg 20 20 %s %s re f Q\n" % (colour, _number(side), _number(side))


def variant(pdf_bytes, name):
    """(reference, candidate, note) for one variant: the reference is None when it is the
    original. The candidate is None when the variant does not apply."""
    pdf = Pdf(pdf_bytes)
    pages = pdf.pages()
    if name in HARMLESS:
        for number in pages:
            pdf.replace(number, (offset if name == "offset" else font)(pdf.content(number)))
        return None, pdf.write(), "all pages"
    content = pdf.content(pages[0])
    if name == "panel":  # drawn last, so no page background hides it
        size = pdf.size(0)
        pdf.replace(pages[0], content + b"\n" + panel(b"0.5 0.5 0.5", size))
        reference = pdf.write()
        pdf.replace(pages[0], content + b"\n" + panel(b"0.75 0.375 0.375", size))
        return reference, pdf.write(), "p1 panel #808080 -> #bf6060"
    edit = {"border": border, "word": word, "text": text_colour, "fill": fill_colour}[name]
    edited, where = edit(content)
    if edited is None:
        return None, None, None
    pdf.replace(pages[0], edited)
    return None, pdf.write(), f"p1 {where}"


def main(argv=None):
    parser = argparse.ArgumentParser(prog="calibrate.py")
    parser.add_argument("binary")
    parser.add_argument("--fixture", action="append", help="calibrate only these fixtures")
    parser.add_argument("--variant", action="append", choices=VARIANTS, help="only these variants")
    args = parser.parse_args(argv)
    if not os.environ.get("PRESSJET_FIDELITY_CONTAINER"):
        sys.exit("calibrate.py: run inside the pinned image (bench/fidelity/run.sh)")

    out = pathlib.Path(os.environ.get("FIDELITY_OUT") or golden.ROOT / "target/fidelity")
    fixtures = [f for f in build_corpus.load(out / "corpus") if not args.fixture or f["id"] in args.fixture]
    poppler = golden.Poppler()
    limits = golden.Thresholds()
    # Pixels are recorded from the lowest swept threshold; the verdict applies golden.py's.
    recording = golden.Thresholds(channel=min(SWEEP), hue=min(HUE_SWEEP), page=1.0, tile=1.0)
    gate = golden.Gate(fixtures, golden.GOLDEN, out / "calibrate", poppler, golden.baseline_binary)
    print(f"# calibrate.py; poppler {poppler.version()}; channel {limits.channel}, hue {limits.hue}, "
          f"reach {limits.reach}, "
          f"page {limits.page:.4%}, tile {limits.tile_size}px {limits.tile:.1%}, word {limits.word} pt", flush=True)

    wrong, sweep = 0, {}
    for fixture in fixtures:
        original, error = gate.render(args.binary, fixture, "original")
        if error:
            print(f"{fixture['id']} error {error}", flush=True)
            wrong += 1
            continue
        for name in args.variant or VARIANTS:
            reference, data, note = variant(original.read_bytes(), name)
            if data is None:
                print(f"{fixture['id']} {name} n/a", flush=True)
                continue
            path = out / "calibrate" / f"{fixture['id']}-{name}.pdf"
            path.write_bytes(data)
            base = original
            if reference is not None:
                base = out / "calibrate" / f"{fixture['id']}-{name}-reference.pdf"
                base.write_bytes(reference)
            result = golden.compare_pdfs(base, path, poppler, recording, record=True, band_sweep=BAND_SWEEP)
            measured = sweep[fixture["id"], name] = _sweep(result, limits.tile_size)
            page, tile = _count(result, limits.tile_size,
                                lambda e, b: e > limits.channel or b > limits.hue)
            excess = max((e for _, values in result.excess for _, _, e, _ in values), default=0)
            blend = max((b for _, values in result.excess for _, _, _, b in values), default=0.0)
            failures = list(result.failures)
            if page > limits.page or tile > limits.tile:
                failures.append(f"pixels {page:.4%} tile {tile:.1%}")
            failed = bool(failures)
            verdict = "ok" if failed == (name not in HARMLESS) else "WRONG"
            wrong += verdict == "WRONG"
            print(f"{fixture['id']} {name} {verdict} {'fails' if failed else 'passes'}; pixels {page:.4%} "
                  f"tile {tile:.1%} max-excess {excess} max-blend {blend:.1f} ink {result.band:.1f} "
                  f"words {result.word_shift:.3f}pt "
                  f"(at channel 32 without the range test: {result.raw_page_fraction:.4%} "
                  f"{result.raw_tile_fraction:.1%}); {note}" + (f"; {'; '.join(failures)}" if failed else ""),
                  flush=True)
            measured["excess"] = excess
            measured["blend"] = blend
            measured["words"] = result.word_shift
            measured["raw"] = (result.raw_page_fraction, result.raw_tile_fraction)
            measured["bands"] = {f"{segment}x{width}/{slope}": value
                                 for (segment, width, slope), value in result.bands.items()}
    print(f"# {wrong} variants on the wrong side")
    print("# sweep: worst page fraction / worst tile share with the range test alone at each threshold "
          "(excess), and with the blend test added (hue); harmless: highest, defects: lowest")
    for key in [f"excess {t}" for t in SWEEP] + [f"hue {c}" for c in HUE_SWEEP]:
        cells = []
        for name in ("offset", "font", "border") + COLOUR:
            values = [v[key] for (_, n), v in sweep.items() if n == name]
            if values:
                pick = max if name in HARMLESS else min
                cells.append(f"{name} {pick(v[0] for v in values):.4%}/{pick(v[1] for v in values):.1%}")
        print(f"#   {key}: " + ", ".join(cells))
    print("# ink bands: segment x width / slope: harmless highest / border lowest (ink per pixel of length)")
    for segment, (widths, slopes) in BAND_SWEEP.items():
        for width, slope in ((w, k) for w in widths for k in slopes):
            key = f"{segment}x{width}/{slope}"
            harmless = [v["bands"].get(key, 0.0) for (_, n), v in sweep.items() if n in HARMLESS]
            borders = [v["bands"].get(key, 0.0) for (_, n), v in sweep.items() if n == "border"]
            print(f"#   {key}: harmless {max(harmless, default=0):.1f}, border {min(borders, default=0):.1f}")
    with open(out / "calibrate" / "sweep.json", "w") as dump:
        json.dump({f"{k[0]} {k[1]}": values for k, values in sweep.items()}, dump, indent=1)
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
