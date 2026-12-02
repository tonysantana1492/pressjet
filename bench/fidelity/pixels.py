"""Page images and word boxes for the fidelity gates, with the standard library only.

PPM (P6) pages as pdftoppm writes them, the per-page pixel difference used by the
visual-equivalence rule (Gate A) and the pixel score against Chromium (Gate B), the words of
`pdftotext -bbox`, and side-by-side review images as PNG.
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

    `raw_count` counts pixels that differ by more than `channel` in some channel from the pixel at
    the same place in the other image. With `reach` > 0 a pixel differs (`count`, `mask` and
    `tiles`) when, in either direction:

    - in some channel it lies more than `channel` outside the range of the other image's values
      within `reach` pixels (the range test: it absorbs a glyph or edge that poppler places a
      quarter or a whole pixel away), or
    - with `hue` set, its colour lies more than `hue` (RGB distance) from every blend of two
      colours found within `reach` pixels in the other image (the blend test: antialiasing only
      mixes the colours around a pixel, so a changed colour stands out even when its brightness
      and ink are unchanged; where the other image is flat this is the distance to its colour)."""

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


def _blend_distance(value, other, x, y, reach):
    """RGB distance from `value` to the nearest line through two colours of `other` within
    `reach` of (x, y), or to its colour where that neighbourhood is flat."""
    width, height, data = other.width, other.height, other.data
    colours = set()
    for y2 in range(max(0, y - reach), min(height - 1, y + reach) + 1):
        row = y2 * width * 3
        for x2 in range(max(0, x - reach), min(width - 1, x + reach) + 1):
            i = row + x2 * 3
            colours.add((data[i], data[i + 1], data[i + 2]))
    r, g, b = value
    if (r, g, b) in colours:
        return 0.0
    colours = list(colours)
    best = min((r - c[0]) ** 2 + (g - c[1]) ** 2 + (b - c[2]) ** 2 for c in colours)
    for n, (r1, g1, b1) in enumerate(colours):
        wr, wg, wb = r - r1, g - g1, b - b1
        for r2, g2, b2 in colours[n + 1:]:
            vr, vg, vb = r2 - r1, g2 - g1, b2 - b1
            along = wr * vr + wg * vg + wb * vb
            d2 = wr * wr + wg * wg + wb * wb - along * along / (vr * vr + vg * vg + vb * vb)
            if d2 < best:
                best = d2
    return max(0.0, best) ** 0.5


def compare(baseline, candidate, channel, tile, reach=0, hue=None, record=False):
    """With `record`, `diff.excess` lists (x, y, range excess, blend distance) for every pixel
    examined, so calibration can count it under other thresholds. Pixels whose channels all
    differ by `hue` / sqrt(3) or less at the same place cannot fail the blend test and are skipped."""
    diff = Difference(baseline.width, baseline.height, tile)
    diff.excess = [] if record else None
    if (baseline.width, baseline.height) != (candidate.width, candidate.height):
        diff.size_mismatch = f"{candidate.width}x{candidate.height} != {baseline.width}x{baseline.height}"
        return diff
    width = baseline.width
    examine = channel if not (reach and hue) else min(channel, int(hue / 3 ** 0.5))
    for y in range(baseline.height):
        a, b = baseline.row(y), candidate.row(y)
        if a == b:
            continue
        ty = y // tile
        for x in range(width):
            i = x * 3
            d = max(abs(a[i] - b[i]), abs(a[i + 1] - b[i + 1]), abs(a[i + 2] - b[i + 2]))
            if d <= examine:
                continue
            key = (x // tile, ty)
            if d > channel:
                diff.raw_count += 1
                diff.raw_tiles[key] = diff.raw_tiles.get(key, 0) + 1
            if reach:
                excess = 0
                if d > channel:
                    excess = max(_excess(a[i:i + 3], candidate, x, y, reach),
                                 _excess(b[i:i + 3], baseline, x, y, reach))
                blend = 0.0
                if hue is not None and (record or excess <= channel):
                    blend = max(_blend_distance(a[i:i + 3], candidate, x, y, reach),
                                _blend_distance(b[i:i + 3], baseline, x, y, reach))
                if record:
                    diff.excess.append((x, y, excess, blend))
                if excess <= channel and (hue is None or blend <= hue):
                    continue
            elif d <= channel:
                continue
            diff.count += 1
            diff.mask[y * width + x] = 1
            diff.tiles[key] = diff.tiles.get(key, 0) + 1
    return diff


_NONZERO = re.compile(rb"[^\x00]+")


def _padded(image, y, width):
    """Row `y` of `image` widened to `width` pixels; rows and columns beyond the image are white."""
    row = image.row(y) if y < image.height else b""
    return row + b"\xff" * (width * 3 - len(row))


class Mask:
    """Differing pixels of a page pair compared over their padded size, for `review`."""

    size_mismatch = None

    def __init__(self, width, height):
        self.width, self.height = width, height
        self.mask = bytearray(width * height)


def score(a, b, channel, mask=None):
    """Gate B's pixel score of two pages compared over the larger of their sizes, the smaller one
    padded with white: (pixels differing in any channel, pixels differing by more than `channel`
    in some channel, pixels compared). With `mask` (a Mask of that size) the pixels counted in the
    second number are marked."""
    width, height = max(a.width, b.width), max(a.height, b.height)
    strict = tolerant = 0
    for y in range(height):
        ra, rb = _padded(a, y, width), _padded(b, y, width)
        if ra == rb:
            continue
        xor = (int.from_bytes(ra, "big") ^ int.from_bytes(rb, "big")).to_bytes(len(ra), "big")
        last = -1
        for run in _NONZERO.finditer(xor):
            for x in range(max(last + 1, run.start() // 3), (run.end() - 1) // 3 + 1):
                i = x * 3
                strict += 1
                if max(abs(ra[i] - rb[i]), abs(ra[i + 1] - rb[i + 1]), abs(ra[i + 2] - rb[i + 2])) > channel:
                    tolerant += 1
                    if mask is not None:
                        mask.mask[y * width + x] = 1
                last = x
    return strict, tolerant, width * height


class Bands:
    """The worst ink discrepancy of a page pair per (band width, edge slope):
    {(width, slope): (per_length, where)}.

    `per_length` is in ink units (765 - r - g - b, summed) per pixel of segment length; `where` is
    (axis, x, y) of the worst window, axis "rows" for a horizontal band (a horizontal line) or
    "columns" for a vertical one."""

    def __init__(self, keys):
        self.worst = {key: (0.0, None) for key in keys}

    def note(self, key, value, where):
        if value > self.worst[key][0]:
            self.worst[key] = (value, where)


def _windows(profile, width):
    total, prefix = 0, [0]
    for value in profile:
        total += value
        prefix.append(total)
    return [prefix[i + width] - prefix[i] for i in range(len(profile) - width + 1)]


def _variation(profile):
    """Prefix sums of |profile[i + 1] - profile[i]|: the ink steps that edges make."""
    total, prefix = 0, [0]
    for i in range(len(profile) - 1):
        total += abs(profile[i + 1] - profile[i])
        prefix.append(total)
    return prefix


def _discrepancy(a, b, width, slopes):
    """`a` and `b` are an image's ink profiles of one segment and of that segment moved one pixel
    each way along its length. A window of `width` in one image's unmoved profile is compared with
    the range of the other image's windows within one pixel, in either direction; the part outside
    that range, less `slope` times the edge steps both images have around the window (antialiased
    edges may gain or lose up to a sample's worth of ink), is the discrepancy. Returns
    {slope: (ink, index)} of the worst window."""
    wa = [_windows(profile, width) for profile in a]
    wb = [_windows(profile, width) for profile in b]
    va, vb = _variation(a[0]), _variation(b[0])
    worst = {slope: (0, 0) for slope in slopes}
    last, edges = len(wa[0]) - 1, len(va) - 1
    for i in range(last + 1):
        lo, hi = max(0, i - 1), min(last, i + 1) + 1
        near_a = [v for windows in wa for v in windows[lo:hi]]
        near_b = [v for windows in wb for v in windows[lo:hi]]
        ia, ib = wa[0][i], wb[0][i]
        d = max(min(near_b) - ia, ia - max(near_b), min(near_a) - ib, ib - max(near_a))
        if d <= 0:
            continue
        e0, e1 = max(0, i - 1), min(edges, i + width)
        step = min(va[e1] - va[e0], vb[e1] - vb[e0])
        for slope in slopes:
            value = d - slope * step
            if value > worst[slope][0]:
                worst[slope] = (value, i)
    return worst


def _moved(start, end, limit):
    """The segment, and the segment moved one pixel each way; beyond the page counts as white."""
    return ((start, end), (max(0, start - 1), end - 1), (start + 1, min(limit, end + 1)))


def _row_profiles(rows, x0, x1, limit):
    """Ink of every row between columns x0 and x1, also with the columns moved one pixel."""
    return [[765 * (s1 - s0) - sum(row[s0 * 3:s1 * 3]) for row in rows] for s0, s1 in _moved(x0, x1, limit)]


def _column_profiles(image, y0, y1):
    """Ink of every column between rows y0 and y1, also with the rows moved one pixel."""
    stride, profiles = image.width * 3, []
    for s0, s1 in _moved(y0, y1, image.height):
        block, full = image.data[s0 * stride:s1 * stride], 765 * (s1 - s0)
        profiles.append([full - sum(block[i::stride]) - sum(block[i + 1::stride]) - sum(block[i + 2::stride])
                         for i in range(0, stride, 3)])
    return profiles


def band_ink(baseline, candidate, widths, segment, slopes):
    """Ink conservation in bands. Each page is cut into segments of `segment` pixels (overlapping
    by half) along the band direction; within a segment, the ink of every window `width` pixels
    across must lie within the range of the other image's ink in that window moved by up to one
    pixel either way, across and along, allowing `slope` of the edge steps around it. Glyphs and
    edges that poppler snaps a pixel or a sample away stay within that; a removed or added line
    does not. Identical segments are skipped. Returns Bands keyed by (width, slope)."""
    bands = Bands([(w, k) for w in widths for k in slopes])
    if (baseline.width, baseline.height) != (candidate.width, candidate.height) or baseline.data == candidate.data:
        return bands
    width, height, stride = baseline.width, baseline.height, baseline.width * 3
    step = max(1, segment // 2)
    a_rows = [baseline.row(y) for y in range(height)]
    b_rows = [candidate.row(y) for y in range(height)]
    differing = [y for y in range(height) if a_rows[y] != b_rows[y]]
    # Horizontal bands: per column segment, the ink of every row.
    for x0 in range(0, max(1, width - segment + step), step):
        x1 = min(width, x0 + segment)
        lo, hi = max(0, x0 - 1) * 3, min(width, x1 + 1) * 3
        if all(a_rows[y][lo:hi] == b_rows[y][lo:hi] for y in differing):
            continue
        a, b = _row_profiles(a_rows, x0, x1, width), _row_profiles(b_rows, x0, x1, width)
        for w in widths:
            for k, (ink, y) in _discrepancy(a, b, w, slopes).items():
                bands.note((w, k), ink / (x1 - x0), ("rows", x0, y))
    # Vertical bands: per row segment, the ink of every column.
    for y0 in range(0, max(1, height - segment + step), step):
        y1 = min(height, y0 + segment)
        lo, hi = max(0, y0 - 1) * stride, min(height, y1 + 1) * stride
        if baseline.data[lo:hi] == candidate.data[lo:hi]:
            continue
        a, b = _column_profiles(baseline, y0, y1), _column_profiles(candidate, y0, y1)
        for w in widths:
            for k, (ink, x) in _discrepancy(a, b, w, slopes).items():
                bands.note((w, k), ink / (y1 - y0), ("columns", x, y0))
    return bands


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
