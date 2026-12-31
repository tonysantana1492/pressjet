"""Gate B: no change makes a document look further from Chromium.

    bench/fidelity/chromium.py reference                       (on the host: needs Docker)
    bench/fidelity/run.sh bench/fidelity/chromium.py score <pressjet-bin>
    bench/fidelity/run.sh bench/fidelity/chromium.py record <pressjet-bin>
    bench/fidelity/run.sh bench/fidelity/chromium.py check <pressjet-bin>
    bench/fidelity/run.sh bench/fidelity/chromium.py ratchet <pressjet-bin>

`reference` renders every `chromium: true` fixture with Gotenberg (bench/fidelity/chromium/
Dockerfile: the pinned image with the engine's fonts) into reference/<id>.pdf and writes
reference/VERSION.json. The other commands score the candidate's PDF of each such fixture against
its reference, print a `#` header with the poppler version and one line per fixture,
`id status detail`, and exit non-zero when any fixture fails. See README.md, "Gate B".
"""
import argparse
import difflib
import hashlib
import json
import math
import os
import pathlib
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
import uuid

import golden
import pixels

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
REFERENCE = HERE / "reference"
BASELINE = HERE / "chromium-baseline.json"
DOCKERFILE = HERE / "chromium" / "Dockerfile"
FONTS = ROOT / "crates/pressjet-engine/fonts"
IMAGE = "pressjet-chromium"

# The score (README.md, "Gate B"): pixels are compared at RESOLUTION ppi; `tolerant` counts those
# differing by more than CHANNEL in some channel. `check` fails a fixture whose `tolerant` grew by
# more than TOLERANT_MARGIN (a fraction: 0.02 percentage points) or whose `word_delta_pt` grew by
# more than WORD_MARGIN points, or whose page count or text matched Chromium and no longer does.
RESOLUTION = golden.RESOLUTION
CHANNEL = 32
TOLERANT_MARGIN = 0.0002
WORD_MARGIN = 0.25
# `words_close` counts matched words whose box edges all lie within WORD_CLOSE points of Chromium's;
# `check` fails a fixture when it falls.
WORD_CLOSE = 0.5

# The Gotenberg form: the CSS page size and backgrounds printed. No margin fields: a fixture's
# @page margins apply, and one without them gets Gotenberg's defaults (Chromium's print margins,
# which Pressjet's 0.4 in default follows).
FORM = {
    "preferCssPageSize": "true",
    "printBackground": "true",
}


# Scoring --------------------------------------------------------------------------------------


# These documents differed in plain reading order at 8b51519. Keep the original
# score and ratchet, and independently check what must be printed on each page.
CONTENT_CHECKS = {
    "table-rowspan", "table-long-cells", "table-auto-min-max", "borders-radius-backgrounds",
    "float-clear", "lists-nested", "rtl-arabic-hebrew", "statement", "margin-boxes", "justify-hyphenate",
}


def page_tokens(name, page):
    if name == "justify-hyphenate":
        # Only a discretionary break between letters at a line boundary. Ordinary
        # hyphens, punctuation, and breaks between pages remain significant.
        page = re.sub(r"(?<=[^\W\d_])[\u00ad\u2010][ \t]*\r?\n[ \t]*(?=[^\W\d_])", "", page)
    return page.split()


def check_content(name, candidate, reference, poppler):
    """Return the first page-specific mismatch, independently of the pixel budget."""
    if name not in CONTENT_CHECKS:
        return None
    extract = poppler.text if name == "justify-hyphenate" else poppler.layout_text
    actual, expected = extract(candidate), extract(reference)
    if not expected or len(expected) != len(actual):
        return f"content pages {len(actual)} != {len(expected)} or empty reference"
    for number, (got, want) in enumerate(zip(actual, expected), 1):
        left, right = page_tokens(name, got), page_tokens(name, want)
        # Pressjet supports running elements and string-set where the reference
        # prints the source once. Require precisely the extra header in its slot.
        if name == "statement" and number > 1:
            right[:0] = "Northline Supply | Account 2048".split()
        elif name == "margin-boxes":
            chapters = ("one", "two", "three")
            if number > len(chapters):
                return f"unexpected chapter page {number}"
            right[2:2] = ["Chapter", chapters[number - 1]]
            if number > 1:
                right[4:4] = ["Header", "element"]
        if left != right:
            index = next((i for i, (a, b) in enumerate(zip(left, right)) if a != b), min(len(left), len(right)))
            expected_token = right[index] if index < len(right) else "<end>"
            actual_token = left[index] if index < len(left) else "<end>"
            return f"content page {number} token {index + 1}: expected {expected_token!r}, got {actual_token!r}"
    if name == "rtl-arabic-hebrew":
        # Reading order alone cannot establish which physical column carries the amount.
        words, ref_words = poppler.words(candidate), poppler.words(reference)
        if len(words) != 1 or len(ref_words) != 1:
            return "missing RTL table page"
        for label in ("Total", "10.00"):
            anchors = [word for word in ref_words[0] if word[0] == label]
            if len(anchors) != 1:
                return f"expected one reference cell for {label}"
            # Pin every word in the same reference row, including the cells on
            # the opposite edge. Avoid depending on the extractor's bidi order.
            for ref in ref_words[0]:
                if abs(ref[2] - anchors[0][2]) > 1:
                    continue
                hits = [word for word in words[0] if word[0] == ref[0]]
                if len(hits) != 1 or _edge(ref, hits[0]) > 12:
                    return f"RTL row {label}: expected one {ref[0]!r} within 12pt of reference"
    return None


def score_pdfs(candidate, reference, poppler, review_prefix=None):
    """The candidate's distance from the reference:

    - `pages`: [candidate, reference] page counts;
    - `text`: whether the whole text, whitespace collapsed, is the same;
    - `strict`, `tolerant`: fractions of pixels differing at all, and by more than CHANNEL in some
      channel, over the pages both have; `tolerant_pages`: `tolerant` of each of those pages;
    - `word_delta_pt`: the largest box-edge difference of words matched in reading order page by
      page, inf when the pages' word sequences differ (for information);
    - `words_close`: on the pages both have, how many words of the longest common subsequence of
      the two word sequences lie within WORD_CLOSE points of Chromium's (every edge);
    - `word_mean_pages`: for each page both have, the mean over those matched words of each word's
      largest box-edge difference, in points (inf when no word on the page matches).

    With `review_prefix` every compared page gets `<review_prefix>-p<n>-chromium.png` (reference,
    candidate, and the reference faded with the pixels counted in `tolerant` in red)."""
    cand_pages, ref_pages = poppler.pages(candidate), poppler.pages(reference)
    same_text = " ".join("".join(poppler.text(candidate)).split()) == " ".join("".join(poppler.text(reference)).split())

    cand_words, ref_words = poppler.words(candidate), poppler.words(reference)
    word_delta = 0.0
    if cand_pages != ref_pages or len(cand_words) != len(ref_words):
        word_delta = math.inf
    close, means = 0, []
    for a, b in zip(ref_words, cand_words):
        ta, tb = [w[0] for w in a], [w[0] for w in b]
        if ta != tb:
            word_delta = math.inf
        elif not math.isinf(word_delta):
            for x, y in zip(a, b):
                word_delta = max(word_delta, _edge(x, y))
        shifts = [_edge(a[block.a + k], b[block.b + k])
                  for block in difflib.SequenceMatcher(None, ta, tb, autojunk=False).get_matching_blocks()
                  for k in range(block.size)]
        close += sum(shift <= WORD_CLOSE for shift in shifts)
        means.append(sum(shifts) / len(shifts) if shifts else math.inf)

    strict = tolerant = total = 0
    pages = []
    for number in range(1, min(cand_pages, ref_pages) + 1):
        a, b = poppler.raster(reference, number), poppler.raster(candidate, number)
        mask = pixels.Mask(max(a.width, b.width), max(a.height, b.height)) if review_prefix else None
        s, t, n = pixels.score(a, b, CHANNEL, mask)
        strict, tolerant, total = strict + s, tolerant + t, total + n
        pages.append(t / n if n else 0.0)
        if review_prefix is not None:
            pixels.write_png(f"{review_prefix}-p{number}-chromium.png", pixels.review(a, b, mask))
    return {
        "pages": [cand_pages, ref_pages],
        "text": same_text,
        "strict": strict / total if total else 0.0,
        "tolerant": tolerant / total if total else 0.0,
        "tolerant_pages": pages,
        "word_delta_pt": word_delta,
        "words_close": close,
        "word_mean_pages": means,
    }


def _edge(x, y):
    """The largest difference between the edges of two word boxes, in points."""
    return max(abs(x[i] - y[i]) for i in range(1, 5))


def _apart(pages):
    return abs(pages[0] - pages[1])


def _pages(pages):
    return f"{pages[0]} = {pages[1]}" if pages[0] == pages[1] else f"{pages[0]} != {pages[1]}"


def regressions(old, new):
    """How `new` looks further from Chromium than the recorded `old`; empty when it does not."""
    found = []
    if _apart(new["pages"]) > _apart(old["pages"]):
        was = "equal" if _apart(old["pages"]) == 0 else _pages(old["pages"])
        found.append(f"pages {_pages(new['pages'])} (were {was})")
    if old["text"] and not new["text"]:
        found.append("text differs (was the same)")
    if new["words_close"] < old["words_close"]:
        found.append(f"words_close {new['words_close']} < {old['words_close']}")
    if _worse(old["word_delta_pt"], new["word_delta_pt"], WORD_MARGIN):
        found.append(f"word_delta_pt {_pt(new['word_delta_pt'])} > {_pt(old['word_delta_pt'])} + {WORD_MARGIN}")
    if _worse(old["tolerant"], new["tolerant"], TOLERANT_MARGIN):
        found.append(f"tolerant {new['tolerant']:.4%} > {old['tolerant']:.4%} + {TOLERANT_MARGIN:.2%}")
    found.extend(_page_growth(old["word_mean_pages"], new["word_mean_pages"], WORD_MARGIN,
                              lambda number, o, n: f"p{number} word mean {_pt(n)} pt > {_pt(o)} pt + {WORD_MARGIN}"))
    found.extend(_page_growth(old["tolerant_pages"], new["tolerant_pages"], TOLERANT_MARGIN,
                              lambda number, o, n: f"p{number} tolerant {n:.4%} > {o:.4%} + {TOLERANT_MARGIN:.2%}"))
    return found


def _page_growth(old, new, margin, describe):
    """One message for the pages (compared in order) whose value grew by more than `margin`: the
    page that grew most, and how many more did."""
    grown = [(math.inf if math.isinf(n) else n - o, number, o, n)
             for number, (o, n) in enumerate(zip(old, new), 1) if _worse(o, n, margin)]
    if not grown:
        return []
    _, number, o, n = max(grown)
    more = f" (and {len(grown) - 1} more pages)" if len(grown) > 1 else ""
    return [describe(number, o, n) + more]


def improvements(old, new):
    """What makes the ratchet record a fixture: page counts closer to Chromium's, text that now
    matches, more words close, or `tolerant` (overall or on a page) or `word_delta_pt` improved
    beyond its margin."""
    found = []
    if _apart(new["pages"]) < _apart(old["pages"]):
        found.append(f"pages {_pages(new['pages'])} (were {_pages(old['pages'])})")
    if not old["text"] and new["text"]:
        found.append("text now the same")
    if new["words_close"] > old["words_close"]:
        found.append(f"words_close {old['words_close']} -> {new['words_close']}")
    if _worse(new["tolerant"], old["tolerant"], TOLERANT_MARGIN):
        found.append(f"tolerant {old['tolerant']:.4%} -> {new['tolerant']:.4%}")
    better = sum(_worse(n, o, TOLERANT_MARGIN) for o, n in zip(old["tolerant_pages"], new["tolerant_pages"]))
    if better:
        found.append(f"tolerant better on {better} page{'s' if better > 1 else ''}")
    if _worse(new["word_delta_pt"], old["word_delta_pt"], WORD_MARGIN):
        found.append(f"word_delta_pt {_pt(old['word_delta_pt'])} -> {_pt(new['word_delta_pt'])}")
    closer = sum(_worse(n, o, WORD_MARGIN) for o, n in zip(old["word_mean_pages"], new["word_mean_pages"]))
    if closer:
        found.append(f"word mean better on {closer} page{'s' if closer > 1 else ''}")
    return found


def _lower(old, new):
    """Page by page the lower value; pages only `new` has are taken from it."""
    return [min(o, n) for o, n in zip(old, new)] + list(new[len(old):])


def merged(old, new):
    """The entry the ratchet records when nothing got worse: page counts and text from `new`, and
    the better of the two for every measure, so one that got worse within its margin is not
    written back."""
    return {
        "pages": new["pages"],
        "text": new["text"],
        "strict": min(old["strict"], new["strict"]),
        "tolerant": min(old["tolerant"], new["tolerant"]),
        "tolerant_pages": _lower(old["tolerant_pages"], new["tolerant_pages"]),
        "word_delta_pt": min(old["word_delta_pt"], new["word_delta_pt"]),
        "words_close": max(old["words_close"], new["words_close"]),
        "word_mean_pages": _lower(old["word_mean_pages"], new["word_mean_pages"]),
    }


def _worse(old, new, margin):
    """`new` exceeds `old` by more than `margin`; an infinite `old` cannot get worse."""
    if math.isinf(old):
        return False
    return math.isinf(new) or new - old > margin


def _pt(value):
    return "inf" if math.isinf(value) else f"{value:.3f}"


def summary(score):
    pages = score["pages"]
    return (f"pages {pages[0]}/{pages[1]} text {'same' if score['text'] else 'differs'} "
            f"strict {score['strict']:.4%} tolerant {score['tolerant']:.4%} "
            f"(worst page {max(score['tolerant_pages'], default=0.0):.4%}) "
            f"words_close {score['words_close']} word mean (worst page) "
            f"{_pt(max(score['word_mean_pages'], default=0.0))} pt words {_pt(score['word_delta_pt'])} pt")


FIELDS = ("pages", "text", "strict", "tolerant", "tolerant_pages", "word_delta_pt", "words_close", "word_mean_pages")


def to_json(score, reference_hash):
    word = score["word_delta_pt"]
    return {"reference": reference_hash, "pages": score["pages"], "text": score["text"],
            "strict": round(score["strict"], 8), "tolerant": round(score["tolerant"], 8),
            "tolerant_pages": [round(value, 8) for value in score["tolerant_pages"]],
            "word_delta_pt": _number(word), "words_close": score["words_close"],
            "word_mean_pages": [_number(value) for value in score["word_mean_pages"]]}


def _number(value):
    """A point measure for JSON: infinity as the string "inf"."""
    return "inf" if math.isinf(value) else round(value, 4)


def from_json(entry):
    missing = [field for field in FIELDS if field not in entry]
    if missing:
        raise ValueError(f"baseline entry lacks {', '.join(missing)}; run chromium.py record")
    return {**entry, "word_delta_pt": float(entry["word_delta_pt"]),
            "word_mean_pages": [float(value) for value in entry["word_mean_pages"]]}


def fonts_digest(fonts_dir):
    """sha256 over the bundled fonts: each *.ttf, sorted by name, as its name and its sha256."""
    digest = hashlib.sha256()
    for path in sorted(pathlib.Path(fonts_dir).glob("*.ttf")):
        digest.update(f"{path.name}\0{hashlib.sha256(path.read_bytes()).hexdigest()}\n".encode())
    return digest.hexdigest()


# The gate -------------------------------------------------------------------------------------


class Gate:
    def __init__(self, fixtures, baseline_path, reference_dir, out, poppler, fonts_dir=FONTS):
        self.fixtures, self.baseline_path = fixtures, pathlib.Path(baseline_path)
        self.reference_dir, self.out, self.poppler = pathlib.Path(reference_dir), pathlib.Path(out), poppler
        self.fonts_dir = pathlib.Path(fonts_dir)

    def stale_fonts(self):
        """Why the references no longer stand for the bundled fonts, or None when they do."""
        versions = self.versions()
        recorded = (versions or {}).get("fonts")
        current = fonts_digest(self.fonts_dir)
        if recorded is None:
            return "references were rendered with other fonts (VERSION.json records none); run chromium.py reference"
        if recorded != current:
            return (f"references were rendered with other fonts (VERSION.json {recorded[:12]}, "
                    f"{self.fonts_dir.name} {current[:12]}); run chromium.py reference, then record")
        return None

    def refuse_stale_fonts(self):
        """Fails every fixture when the references were rendered with other fonts; returns True then."""
        reason = self.stale_fonts()
        if reason:
            for fixture in self.covered():
                print(f"{fixture['id']} fail {reason}")
        return reason is not None

    def covered(self):
        """Fixtures Gate B scores: every `chromium: true` fixture and every html fixture."""
        return [f for f in self.fixtures if f.get("chromium") or f["kind"] == "html"]

    def versions(self):
        path = self.reference_dir / "VERSION.json"
        return json.loads(path.read_text(encoding="utf-8")) if path.is_file() else None

    def load(self):
        text = self.baseline_path.read_text(encoding="utf-8").strip() if self.baseline_path.is_file() else ""
        recorded = json.loads(text) if text else {}
        return {"poppler": recorded.get("poppler"), "references": recorded.get("references"),
                "fixtures": recorded.get("fixtures", {})}

    def save(self, baseline):
        # Written in place: run.sh bind-mounts this single file into a read-only repository.
        with open(self.baseline_path, "w", encoding="utf-8") as out:
            out.write(json.dumps(baseline, indent=2, ensure_ascii=False) + "\n")

    def scores(self, binary):
        """Scores every covered fixture; yields (fixture, score, reference hash, status, detail),
        score None unless status is ok."""
        for fixture in self.covered():
            name = fixture["id"]
            if not fixture.get("chromium"):
                yield fixture, None, None, "fail", "html fixture without a Chromium reference (chromium: false)"
                continue
            reference = self.reference_dir / f"{name}.pdf"
            if not reference.is_file():
                yield (fixture, None, None, "fail",
                       f"no Chromium reference {reference.name}; run chromium.py reference on the host")
                continue
            candidate, error = golden.render(binary, fixture, self.out / "chromium" / f"{name}.pdf",
                                             pagination="chromium")
            if error:
                yield fixture, None, None, "error", error
                continue
            for old in self.out.glob(f"{name}-p*-chromium.png"):
                old.unlink()
            try:
                score = score_pdfs(candidate, reference, self.poppler)
                mismatch = check_content(name, candidate, reference, self.poppler)
                # Physical layout can match even when columns are read out of
                # order or automatic hyphens have the wrong Unicode mapping.
                if not score["text"] and name in {
                    "table-rowspan", "table-long-cells", "table-auto-min-max",
                    "float-clear", "borders-radius-backgrounds", "justify-hyphenate",
                }:
                    mismatch = mismatch or "plain text differs from Chromium"
                if mismatch:
                    self.review(fixture)
                    yield fixture, None, None, "fail", mismatch
                    continue
            except (RuntimeError, ValueError) as error:  # poppler cannot read one of the PDFs
                yield fixture, None, None, "error", str(error).splitlines()[0]
                continue
            yield fixture, score, golden.sha256(reference), "ok", summary(score)

    def review(self, fixture):
        """Writes `<id>-p<n>-chromium.png` for every page of a failing fixture."""
        name = fixture["id"]
        try:
            score_pdfs(self.out / "chromium" / f"{name}.pdf", self.reference_dir / f"{name}.pdf", self.poppler,
                       self.out / name)
        except (RuntimeError, ValueError):
            pass  # already scored once; a review image is a convenience

    def stale(self, baseline):
        ids = {fixture["id"] for fixture in self.covered()}
        missing = [name for name in baseline["fixtures"] if name not in ids]
        for name in missing:
            print(f"{name} fail in chromium-baseline.json but not in the corpus")
        return bool(missing)

    # Commands -----------------------------------------------------------------------------------

    def score(self, binary):
        """Prints and returns {id: score}."""
        results, failed = {}, False
        for fixture, score, _, status, detail in self.scores(binary):
            print(f"{fixture['id']} {status} {detail}", flush=True)
            failed |= status != "ok"
            if score is not None:
                results[fixture["id"]] = score
        return results, failed

    def record(self, binary):
        if self.refuse_stale_fonts():
            print("# chromium-baseline.json not written")
            return 1
        fixtures, failed = {}, False
        for fixture, score, digest, status, detail in self.scores(binary):
            print(f"{fixture['id']} {status} {detail}", flush=True)
            if status != "ok":
                failed = True
                continue
            fixtures[fixture["id"]] = to_json(score, digest)
        if failed:
            print("# chromium-baseline.json not written")
            return 1
        self.save({"poppler": self.poppler.version(), "references": self.versions(), "fixtures": fixtures})
        return 0

    def compare(self, binary, ratchet):
        if self.refuse_stale_fonts():
            return 1
        baseline = self.load()
        failed, changed = self.stale(baseline), False
        entries = baseline["fixtures"]
        for fixture, score, digest, status, detail in self.scores(binary):
            name = fixture["id"]
            entry, old = entries.get(name), None
            if status == "ok" and entry is None:
                status, detail = "fail", "no baseline entry; run chromium.py record"
            elif status == "ok" and entry["reference"] != digest:
                status, detail = "fail", "reference changed since chromium-baseline.json was recorded; run record"
            elif status == "ok":
                try:
                    old = from_json(entry)
                except ValueError as error:
                    old, status, detail = None, "fail", str(error)
            if old is not None:
                worse = regressions(old, score)
                better = improvements(old, score)
                if worse:
                    status, detail = "fail", "; ".join(worse)
                    self.review(fixture)
                elif ratchet and better:
                    entries[name] = to_json(merged(old, score), digest)
                    changed = True
                    detail = "ratcheted " + "; ".join(better)
                elif ratchet:
                    detail = "unchanged " + summary(score)
            print(f"{name} {status} {detail}", flush=True)
            failed |= status != "ok"
        if changed:
            self.save(baseline)
        return 1 if failed else 0


# References (host) ----------------------------------------------------------------------------


def form(html):
    """The multipart body Gotenberg's Chromium route takes: the page as index.html and FORM."""
    boundary = uuid.uuid4().hex
    parts = []
    for name, value in FORM.items():
        parts.append(f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'.encode())
    parts.append(f'--{boundary}\r\nContent-Disposition: form-data; name="files"; filename="index.html"\r\n'
                 f"Content-Type: text/html; charset=utf-8\r\n\r\n".encode() + html + b"\r\n")
    parts.append(f"--{boundary}--\r\n".encode())
    return b"".join(parts), f"multipart/form-data; boundary={boundary}"


def write_references(fixtures, reference_dir, convert):
    """Converts every `chromium: true` fixture with `convert(body, content_type) -> pdf bytes`
    into reference_dir/<id>.pdf; returns True when any failed."""
    reference_dir = pathlib.Path(reference_dir)
    reference_dir.mkdir(parents=True, exist_ok=True)
    failed = False
    for fixture in fixtures:
        if not fixture.get("chromium"):
            continue
        name = fixture["id"]
        if fixture["kind"] != "html":
            print(f"{name} error only html fixtures can have a Chromium reference")
            failed = True
            continue
        try:
            pdf = convert(*form(pathlib.Path(fixture["path"]).read_bytes()))
            if not pdf.startswith(b"%PDF-"):
                raise RuntimeError("the response is not a PDF")
        except (OSError, RuntimeError) as error:
            print(f"{name} error {str(error).splitlines()[0]}")
            failed = True
            continue
        partial = reference_dir / f"{name}.pdf.partial"
        partial.write_bytes(pdf)
        partial.replace(reference_dir / f"{name}.pdf")
        print(f"{name} ok {len(pdf)} bytes", flush=True)
    return failed


def version_record(gotenberg, chromium, fonts_dir=FONTS):
    """VERSION.json: the Gotenberg and Chromium versions, the pinned image and the fonts digest."""
    return {"gotenberg": gotenberg, "chromium": chromium, "image": pinned_image(), "fonts": fonts_digest(fonts_dir)}


def pinned_image():
    """The Gotenberg image the Dockerfile builds on, with its index digest."""
    match = re.search(r"^FROM\s+(\S+@sha256:[0-9a-f]{64})\s*$", DOCKERFILE.read_text(encoding="utf-8"), re.M)
    if not match:
        raise SystemExit(f"chromium.py: {DOCKERFILE} has no FROM pinned by digest")
    return match.group(1)


def parse_chromium_version(output):
    match = re.search(r"Chromium\s+([0-9.]+)", output)
    if not match:
        raise RuntimeError(f"cannot read a Chromium version from {output.strip()!r}")
    return match.group(1)


def _docker(*args):
    result = subprocess.run(["docker", *args], capture_output=True, text=True)
    if result.returncode != 0:
        raise RuntimeError(f"docker {args[0]} failed: {result.stderr.strip()}")
    return result.stdout.strip()


def reference(fixtures, reference_dir=REFERENCE):
    """Builds the Chromium image, runs it on a loopback port while every reference is rendered,
    and stops it."""
    print(f"# chromium.py reference; image {pinned_image()}", flush=True)
    subprocess.run(["docker", "build", "-q", "-t", IMAGE, "-f", str(DOCKERFILE), str(FONTS)], check=True,
                   stdout=subprocess.DEVNULL)
    container = _docker("run", "-d", "--rm", "-p", "127.0.0.1::3000", IMAGE)
    try:
        port = _docker("port", container, "3000/tcp").splitlines()[0].rsplit(":", 1)[1]
        base = f"http://127.0.0.1:{port}"
        _wait_until_up(base)
        with urllib.request.urlopen(f"{base}/version", timeout=10) as response:
            gotenberg = response.read().decode().strip()
        chromium = parse_chromium_version(_docker("exec", container, "chromium", "--version"))

        def convert(body, content_type):
            request = urllib.request.Request(f"{base}/forms/chromium/convert/html", data=body, method="POST",
                                             headers={"Content-Type": content_type})
            try:
                with urllib.request.urlopen(request, timeout=300) as response:
                    if response.headers.get("Gotenberg-Version") != gotenberg:
                        raise RuntimeError(f"answered by Gotenberg {response.headers.get('Gotenberg-Version')}")
                    return response.read()
            except urllib.error.HTTPError as error:
                raise RuntimeError(f"HTTP {error.code}: {error.read().decode(errors='replace').strip()}") from None
            except urllib.error.URLError as error:
                raise RuntimeError(f"cannot reach Gotenberg: {error.reason}") from None

        failed = write_references(fixtures, reference_dir, convert)
    finally:
        subprocess.run(["docker", "stop", container], capture_output=True)
    if failed:
        print("# VERSION.json not written")
        return 1
    versions = version_record(gotenberg, chromium)
    (pathlib.Path(reference_dir) / "VERSION.json").write_text(json.dumps(versions, indent=2) + "\n", encoding="utf-8")
    print(f"# gotenberg {gotenberg}, chromium {chromium}")
    return 0


def _wait_until_up(base, timeout=90):
    deadline = time.monotonic() + timeout
    while True:
        try:
            with urllib.request.urlopen(f"{base}/health", timeout=5) as response:
                if json.loads(response.read()).get("status") == "up":
                    return
        except (OSError, ValueError):
            pass
        if time.monotonic() > deadline:
            raise SystemExit(f"chromium.py: Gotenberg at {base} did not come up within {timeout} s")
        time.sleep(0.5)


# Entry point ----------------------------------------------------------------------------------


def main(argv=None, *, poppler=None, fixtures=None, baseline_path=BASELINE, reference_dir=REFERENCE, out=None,
         env=None, fonts_dir=FONTS):
    env = os.environ if env is None else env
    parser = argparse.ArgumentParser(prog="chromium.py")
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("reference", help="render the Chromium references with the pinned Gotenberg image")
    commands = {
        "score": sub.add_parser("score", help="print every fixture's distance from its Chromium reference"),
        "record": sub.add_parser("record", help="write chromium-baseline.json from a binary's scores"),
        "check": sub.add_parser("check", help="fail fixtures that look further from Chromium than recorded"),
        "ratchet": sub.add_parser("ratchet", help="record fixtures that got closer to Chromium"),
    }
    for command in commands.values():
        command.add_argument("binary")
        command.add_argument("--allow-host-poppler", action="store_true",
                             help="run with this machine's poppler instead of the pinned image's")
    args = parser.parse_args(argv)

    out = pathlib.Path(out or env.get("FIDELITY_OUT") or ROOT / "target/fidelity")
    if fixtures is None:
        import build_corpus
        fixtures = build_corpus.load(out / "corpus")
    if not fixtures:
        print("chromium.py: the corpus has no fixtures", file=sys.stderr)
        return 1
    if args.command == "reference":
        return reference(fixtures, reference_dir)
    if not env.get("PRESSJET_FIDELITY_CONTAINER") and not args.allow_host_poppler:
        print("chromium.py: run inside the pinned image (bench/fidelity/run.sh) so poppler is the same everywhere, "
              "or pass --allow-host-poppler", file=sys.stderr)
        return 2

    poppler = poppler or golden.Poppler()
    gate = Gate(fixtures, baseline_path, reference_dir, out, poppler, fonts_dir)
    recorded = gate.load()
    header = f"# chromium.py {args.command}; poppler {poppler.version()}"
    if recorded["poppler"] and recorded["poppler"] != poppler.version():
        header += f" (chromium-baseline.json recorded with {recorded['poppler']})"
    versions = gate.versions()
    if versions:
        header += f"; references: gotenberg {versions.get('gotenberg')}, chromium {versions.get('chromium')}"
    if args.allow_host_poppler:
        header += "; host poppler allowed"
    if args.command == "score" and gate.stale_fonts():
        header += "; " + gate.stale_fonts()
    print(header, flush=True)

    if args.command == "score":
        return 1 if gate.score(args.binary)[1] else 0
    if args.command == "record":
        return gate.record(args.binary)
    return gate.compare(args.binary, ratchet=args.command == "ratchet")


if __name__ == "__main__":
    sys.exit(main())
