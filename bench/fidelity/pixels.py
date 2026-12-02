"""Page images and word boxes for the fidelity gates, with the standard library only.

PPM (P6) pages as pdftoppm writes them, the per-page pixel difference used by the
visual-equivalence rule, the words of `pdftotext -bbox`, and side-by-side review images as PNG.
"""
import html
import re
import struct
import zlib

GAP = 8  # grey pixels between the panels of a review image
_FADE = bytes(255 - (255 - value) // 4 for value in range(256))


class Image:
    """An RGB image, 8 bits per channel, rows top to bottom."""

    __slots__ = ("width", "height", "data")

    def __init__(self, width, height, data):
        if len(data) != width * height * 3:
            raise ValueError(f"{width}x{height} image needs {width * height * 3} bytes, got {len(data)}")
        self.width, self.height, self.data = width, height, data

    def row(self, y):
        return self.data[y * self.width * 3:(y + 1) * self.width * 3]


def read_ppm(data):
    """Parses a binary PPM (P6, maxval 255)."""
    fields, position = [], 0
    while len(fields) < 4:
        while data[position:position + 1].isspace():
            position += 1
        if data[position:position + 1] == b"#":
            position = data.index(b"\n", position) + 1
            continue
        end = position
        while end < len(data) and not data[end:end + 1].isspace() and data[end:end + 1] != b"#":
            end += 1
        fields.append(data[position:end])
        position = end
    if fields[0] != b"P6" or fields[3] != b"255":
        raise ValueError(f"not an 8-bit P6 PPM: {fields[0]!r} maxval {fields[3]!r}")
    width, height = int(fields[1]), int(fields[2])
    position += 1  # the single whitespace byte after maxval
    return Image(width, height, bytes(data[position:position + width * height * 3]))


def write_ppm(image):
    return b"P6\n%d %d\n255\n" % (image.width, image.height) + image.data


class Difference:
    """Pixels of `candidate` that differ from `baseline`.

    A pixel differs when, in some channel, it differs by more than `channel` from the pixel at the
    same place in the other image (`raw_count` counts these) and, with `reach` > 0, also lies
    more than `channel` outside the range of values within `reach` pixels of that place in the
    other image, in either direction (`count`, `mask` and `tiles` hold these). The range test
    absorbs the glyph that poppler places a quarter or a whole pixel away when its position
    crosses a rounding boundary, and keeps a line, glyph or colour that is missing or new."""

    def __init__(self, width, height, tile):
        self.width, self.height, self.tile = width, height, tile
        self.count = 0
        self.raw_count = 0
        self.mask = bytearray(width * height)
        self.tiles = {}
        self.raw_tiles = {}
        self.size_mismatch = None

    @property
    def fraction(self):
        return self.count / (self.width * self.height) if self.width * self.height else 0.0

    @property
    def raw_fraction(self):
        return self.raw_count / (self.width * self.height) if self.width * self.height else 0.0

    @property
    def worst_tile(self):
        """The largest share of differing pixels in any tile (edge tiles count as full tiles)."""
        return max(self.tiles.values(), default=0) / (self.tile * self.tile)

    @property
    def raw_worst_tile(self):
        return max(self.raw_tiles.values(), default=0) / (self.tile * self.tile)

    @property
    def worst_tile_at(self):
        """Pixel origin of the worst tile."""
        if not self.tiles:
            return None
        tx, ty = max(self.tiles, key=lambda key: (self.tiles[key], -key[1], -key[0]))
        return tx * self.tile, ty * self.tile


def _excess(value, other, x, y, reach):
    """How far, in the worst channel, pixel `value` lies outside the range of `other`'s pixels
    within `reach` of (x, y); 0 when inside."""
    width, height, data = other.width, other.height, other.data
    x0, x1 = max(0, x - reach), min(width - 1, x + reach)
    worst = 0
    for c in range(3):
        low, high = 255, 0
        for y2 in range(max(0, y - reach), min(height - 1, y + reach) + 1):
            row = y2 * width * 3 + c
            for x2 in range(x0, x1 + 1):
                v = data[row + x2 * 3]
                if v < low:
                    low = v
                if v > high:
                    high = v
        worst = max(worst, low - value[c], value[c] - high)
    return worst


def compare(baseline, candidate, channel, tile, reach=0, record=False):
    """With `record`, `diff.excess` lists (x, y, excess) for every pixel differing by more than
    `channel` at the same place, so calibration can count it under other thresholds."""
    diff = Difference(baseline.width, baseline.height, tile)
    diff.excess = [] if record else None
    if (baseline.width, baseline.height) != (candidate.width, candidate.height):
        diff.size_mismatch = f"{candidate.width}x{candidate.height} != {baseline.width}x{baseline.height}"
        return diff
    width = baseline.width
    for y in range(baseline.height):
        a, b = baseline.row(y), candidate.row(y)
        if a == b:
            continue
        ty = y // tile
        for x in range(width):
            i = x * 3
            if (abs(a[i] - b[i]) > channel or abs(a[i + 1] - b[i + 1]) > channel
                    or abs(a[i + 2] - b[i + 2]) > channel):
                key = (x // tile, ty)
                diff.raw_count += 1
                diff.raw_tiles[key] = diff.raw_tiles.get(key, 0) + 1
                if reach:
                    excess = max(_excess(a[i:i + 3], candidate, x, y, reach),
                                 _excess(b[i:i + 3], baseline, x, y, reach))
                    if record:
                        diff.excess.append((x, y, excess))
                    if excess <= channel:
                        continue
                diff.count += 1
                diff.mask[y * width + x] = 1
                diff.tiles[key] = diff.tiles.get(key, 0) + 1
    return diff


def review(baseline, candidate, diff):
    """Baseline, candidate and the differences side by side: the baseline faded with every
    differing pixel in red. Pages of different sizes are padded with white."""
    width = max(baseline.width, candidate.width)
    height = max(baseline.height, candidate.height)
    grey = bytes([160, 160, 160]) * GAP
    rows = []
    for y in range(height):
        def panel(image):
            row = image.row(y) if y < image.height else b""
            return row + b"\xff" * (width * 3 - len(row))

        left, middle = panel(baseline), panel(candidate)
        faded = bytearray(left.translate(_FADE))
        if y < diff.height and not diff.size_mismatch:
            start = y * diff.width
            for x in range(diff.width):
                if diff.mask[start + x]:
                    faded[x * 3:x * 3 + 3] = b"\xff\x00\x00"
        rows.append(left + grey + middle + grey + bytes(faded))
    return Image(width * 3 + 2 * GAP, height, b"".join(rows))


def write_png(path, image):
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    stride = image.width * 3
    raw = b"".join(b"\x00" + image.data[y * stride:(y + 1) * stride] for y in range(image.height))
    with open(path, "wb") as out:
        out.write(b"\x89PNG\r\n\x1a\n")
        out.write(chunk(b"IHDR", struct.pack(">IIBBBBB", image.width, image.height, 8, 2, 0, 0, 0)))
        out.write(chunk(b"IDAT", zlib.compress(raw, 6)))
        out.write(chunk(b"IEND", b""))


_PAGE = re.compile(r"<page\b[^>]*>(.*?)</page>|<page\b[^>]*/>", re.S)
_WORD = re.compile(r'<word xMin="([^"]+)" yMin="([^"]+)" xMax="([^"]+)" yMax="([^"]+)">(.*?)</word>', re.S)


def parse_bbox(xhtml):
    """Words per page from `pdftotext -bbox`: [(text, xmin, ymin, xmax, ymax), ...] in points."""
    return [[(html.unescape(m.group(5)), float(m.group(1)), float(m.group(2)), float(m.group(3)),
              float(m.group(4))) for m in _WORD.finditer(page.group(1) or "")]
            for page in _PAGE.finditer(xhtml)]
