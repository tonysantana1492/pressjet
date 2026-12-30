"""Compare native HTTP rendering of unedited HTML with pinned Chromium."""
import argparse
import collections
from contextlib import contextmanager
import itertools
import json
import os
import pathlib
import re
import secrets
import socket
import subprocess
import time
import unicodedata
import urllib.error
import urllib.request
from html.parser import HTMLParser

import build_corpus
import chromium
import golden
import pixels

CORPUS = pathlib.Path(__file__).with_name("browser")
POPPLER = golden.Poppler()


def words(text):
    return collections.Counter(re.findall(r"\w+", unicodedata.normalize("NFKC", text)))


class Alternatives(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ignore = collections.Counter()

    def handle_starttag(self, tag, attrs):
        if tag == "img":
            self.ignore.update(words(dict(attrs).get("alt") or ""))


def word_error(reference, actual, html):
    parser = Alternatives()
    parser.feed(html)
    expected, found = words(reference), words(actual)
    missing = sum((expected - found - parser.ignore).values())
    extra = sum((found - expected - parser.ignore).values())
    return max(missing, extra) / max(1, sum(expected.values()))


def thumbnail(pdf, number):
    data = subprocess.check_output(["pdftoppm", "-scale-to", "768", "-singlefile",
                                    "-f", str(number), "-l", str(number), str(pdf)])
    return pixels.read_ppm(data)


def similarity(a, b):
    """Mean local SSIM in 8x8 windows over downsampled RGB page images."""
    if abs(a.width - b.width) > 1 or abs(a.height - b.height) > 1:
        return 0.0
    score = count = 0
    for y in range(0, min(a.height, b.height) - 7, 8):
        for x in range(0, min(a.width, b.width) - 7, 8):
            for channel in range(3):
                def tile(image):
                    start = (y * image.width + x) * 3 + channel
                    return [c for i in range(start, start + 24 * image.width, 3 * image.width)
                            for c in image.data[i:i + 24:3]]
                left, right = tile(a), tile(b)
                count += 1
                if left == right:
                    score += 1
                    continue
                u, v = sum(left) / 64, sum(right) / 64
                variance = sum((p-u)**2 + (q-v)**2 for p, q in zip(left, right)) / 64
                covariance = sum((p-u)*(q-v) for p, q in zip(left, right)) / 64
                score += ((2*u*v + 6.5025) * (2*covariance + 58.5225)
                          / ((u*u + v*v + 6.5025) * (variance + 58.5225)))
    return score / max(1, count)


def raw_text(path):
    # Reading-order inference can regroup tab-separated columns. Compare the
    # actual content stream without Unicode normalization, including page breaks.
    return subprocess.check_output(["pdftotext", "-raw", str(path), "-"])


def evaluate(source, actual, reference, post, pagination="chromium"):
    html = source.read_text(encoding="utf-8")
    request = {"version": 1, "html": html, "pagination": pagination}
    if source.parent.name == "compat":
        request["onMissingResource"] = "browser"
    body = json.dumps(request).encode()
    report = json.loads(post("check", body))
    actual.write_bytes(post("html", body))
    a, b = POPPLER.pages(actual), POPPLER.pages(reference)
    expected, rendered = POPPLER.text(reference), POPPLER.text(actual)
    error = word_error(" ".join(expected), " ".join(rendered), html)
    # Compatibility normalization in the word score hides substitutions such as ™ -> TM.
    oracle = source.with_suffix(".txt")
    exact = not oracle.exists() or "\f".join(rendered).rstrip("\n") == oracle.read_text().rstrip("\n")
    if pagination == "chromium" and raw_text(actual) != raw_text(reference):
        print(f"{source.stem} character stream differs from Chromium")
        exact = False
    if not exact:
        print(f"{source.stem} text layer differs from source characters")
    score = min(similarity(thumbnail(reference, n), thumbnail(actual, n))
                for n in range(1, min(a, b) + 1))
    starts = [i for i, (x, y) in enumerate(zip(expected, rendered), 1)
              if x.split()[:1] != y.split()[:1]]
    if starts:
        print(f"{source.stem} different first words on pages {starts}")
    ok = report["ok"] and report["pageCount"] == a and (pagination != "chromium" or not starts)
    print(f"{source.stem} check={ok} pages={a}/{b} text={error:.2%} SSIM={score:.4f}", flush=True)
    return exact and ok and a == b and error <= .01 and score >= .95


@contextmanager
def print_server(binary):
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    key = secrets.token_hex(32)
    env = dict(os.environ, PRESSJET_HOST="127.0.0.1", PRESSJET_PORT=str(port),
               PRESSJET_API_KEY=key, PRESSJET_WORKERS="2")
    service = subprocess.Popen([binary.resolve()], env=env, stdout=subprocess.DEVNULL)
    base = f"http://127.0.0.1:{port}"

    def post(path, data, *, strict=False, expected_layout="ok"):
        request = urllib.request.Request(f"{base}/v1/{path}", data, headers={
            "Content-Type": "application/json", "Authorization": f"Bearer {key}"})
        if strict:
            request.add_header("X-PressJet-Strict", "true")
        with urllib.request.urlopen(request, timeout=60) as response:
            if path == "html" and response.getheader("X-PressJet-Layout") != expected_layout:
                raise ValueError(f"Expected X-PressJet-Layout: {expected_layout}")
            return response.read()

    try:
        for _ in range(100):
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=.5):
                    break
            except OSError:
                time.sleep(.05)
        else:
            raise TimeoutError("PressJet did not start")
        yield post
    finally:
        service.terminate()
        service.wait(timeout=10)


def check_reference_fonts(stored, fresh):
    """A supplementary face may only reuse the old baseline if nothing moved."""
    count = POPPLER.pages(stored)
    if (not count or POPPLER.pages(fresh) != count or
            POPPLER.text(stored) != POPPLER.text(fresh) or
            POPPLER.words(stored) != POPPLER.words(fresh)):
        raise ValueError(f"{stored.name}: page or text geometry changed with the new fonts")
    for page in range(1, count + 1):
        a, b = (POPPLER.raster(pdf, page) for pdf in (stored, fresh))
        if (a.width, a.height, a.data) != (b.width, b.height, b.data):
            raise ValueError(f"{stored.name}: page {page} pixels changed with the new fonts")
    return count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=pathlib.Path)
    parser.add_argument("--out", type=pathlib.Path, default=pathlib.Path("target/browser"))
    parser.add_argument("--pagination", choices=("chromium", "smart"), default="chromium")
    parser.add_argument("--compare-modes", action="store_true",
                        help="Report pages whose raw text differs between pagination modes")
    parser.add_argument("--reuse", action="store_true", help="Use previously rendered local references")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    sources = sorted(CORPUS.glob("*.html")) + sorted(CORPUS.with_name("compat").glob("*.html"))
    references = args.out / "pinned"
    recorded = json.loads((chromium.REFERENCE / "VERSION.json").read_text())
    retained = []
    if "rendered_fonts" in recorded:
        retained = [f for f in build_corpus.load(args.out / "corpus") if f["chromium"]]
        if not retained:
            raise ValueError("No retained Chromium references to verify")
    if not args.reuse:
        fixtures = [dict(id=p.stem, kind="html", path=p, chromium=True) for p in sources]
        fixtures.extend(dict(f, id="retained-" + f["id"]) for f in retained)
        if chromium.reference(fixtures, references):
            return 1
    version = json.loads((references / "VERSION.json").read_text())
    if version["image"] != chromium.pinned_image():
        raise RuntimeError("Unexpected Chromium container")
    if retained:
        if any(version.get(key) != recorded[key] for key in ("chromium", "gotenberg", "fonts")):
            raise ValueError("The retained PDFs require the pinned browser and current fonts")
        pages = sum(check_reference_fonts(chromium.REFERENCE / (f["id"] + ".pdf"),
                                          references / ("retained-" + f["id"] + ".pdf"))
                    for f in retained)
        print(f"Verified {len(retained)} retained references ({pages} pages) with current fonts")
    print("Chromium", version["chromium"], "Poppler", POPPLER.version(), "pagination", args.pagination)
    failed = []
    with print_server(args.binary) as post:
        for source in sources:
            pdf = source.with_suffix(".pdf").name
            try:
                if evaluate(source, args.out / pdf, references / pdf, post, args.pagination):
                    if args.compare_modes:
                        other = "smart" if args.pagination == "chromium" else "chromium"
                        second = args.out / f"{other}-{pdf}"
                        request = {"version": 1, "html": source.read_text(), "pagination": other}
                        if source.parent.name == "compat":
                            request["onMissingResource"] = "browser"
                        second.write_bytes(post("html", json.dumps(request).encode()))
                        pages = [raw_text(path).split(b"\f")[:-1] for path in (args.out / pdf, second)]
                        diff = [i for i, (a, b) in enumerate(itertools.zip_longest(*pages), 1) if a != b]
                        print(source.stem, "different text between modes on pages", diff)
                    continue
            except ValueError as exc:
                print(source.stem, exc)
            except urllib.error.HTTPError as exc:
                print(source.stem, exc.code, exc.read()[:400])
            failed.append(source.stem)
    print(len(sources) - len(failed), "of", len(sources), "passed", failed)
    return int(bool(failed) or not sources)


if __name__ == "__main__":
    raise SystemExit(main())
