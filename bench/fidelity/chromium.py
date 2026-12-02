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

# The Gotenberg form: the CSS page size and backgrounds printed. No margin fields: a fixture's
# @page margins apply, and one without them gets Gotenberg's defaults (Chromium's print margins,
# which Pressjet's 0.4 in default follows).
FORM = {
    "preferCssPageSize": "true",
    "printBackground": "true",
}


# Scoring --------------------------------------------------------------------------------------


def score_pdfs(candidate, reference, poppler, review_prefix=None):
    """The candidate's distance from the reference: {"pages": [candidate, reference], "text": bool,
    "strict": float, "tolerant": float, "word_delta_pt": float}. `strict` and `tolerant` are
    fractions of pixels over the pages both have; `text` is whether the whole text, whitespace
    collapsed, is the same; `word_delta_pt` is the largest box-edge difference of words matched in
    reading order page by page (inf when the pages' word sequences differ). With `review_prefix`
    every compared page gets `<review_prefix>-p<n>-chromium.png` (reference, candidate, and the
    reference faded with the pixels counted in `tolerant` in red)."""
    cand_pages, ref_pages = poppler.pages(candidate), poppler.pages(reference)
    same_text = " ".join("".join(poppler.text(candidate)).split()) == " ".join("".join(poppler.text(reference)).split())

    cand_words, ref_words = poppler.words(candidate), poppler.words(reference)
    word_delta = 0.0
    if cand_pages != ref_pages or len(cand_words) != len(ref_words):
        word_delta = math.inf
    for a, b in zip(ref_words, cand_words):
        if [w[0] for w in a] != [w[0] for w in b]:
            word_delta = math.inf
            break
        for x, y in zip(a, b):
            word_delta = max(word_delta, max(abs(x[i] - y[i]) for i in range(1, 5)))

    strict = tolerant = total = 0
    for number in range(1, min(cand_pages, ref_pages) + 1):
        a, b = poppler.raster(reference, number), poppler.raster(candidate, number)
        mask = pixels.Mask(max(a.width, b.width), max(a.height, b.height)) if review_prefix else None
        s, t, n = pixels.score(a, b, CHANNEL, mask)
        strict, tolerant, total = strict + s, tolerant + t, total + n
        if review_prefix is not None:
            pixels.write_png(f"{review_prefix}-p{number}-chromium.png", pixels.review(a, b, mask))
    return {
        "pages": [cand_pages, ref_pages],
        "text": same_text,
        "strict": strict / total if total else 0.0,
        "tolerant": tolerant / total if total else 0.0,
        "word_delta_pt": word_delta,
    }


def regressions(old, new):
    """How `new` looks further from Chromium than the recorded `old`; empty when it does not."""
    found = []
    if old["pages"][0] == old["pages"][1] and new["pages"][0] != new["pages"][1]:
        found.append(f"pages {new['pages'][0]} != {new['pages'][1]} (were equal)")
    if old["text"] and not new["text"]:
        found.append("text differs (was the same)")
    if _worse(old["word_delta_pt"], new["word_delta_pt"], WORD_MARGIN):
        found.append(f"word_delta_pt {_pt(new['word_delta_pt'])} > {_pt(old['word_delta_pt'])} + {WORD_MARGIN}")
    if _worse(old["tolerant"], new["tolerant"], TOLERANT_MARGIN):
        found.append(f"tolerant {new['tolerant']:.4%} > {old['tolerant']:.4%} + {TOLERANT_MARGIN:.2%}")
    return found


def improvements(old, new):
    """What the ratchet records: page counts or text that now match Chromium and did not, and
    `tolerant` or `word_delta_pt` improved beyond their margins."""
    found = []
    if old["pages"][0] != old["pages"][1] and new["pages"][0] == new["pages"][1]:
        found.append(f"pages {new['pages'][0]} = {new['pages'][1]} (were {old['pages'][0]} != {old['pages'][1]})")
    if not old["text"] and new["text"]:
        found.append("text now the same")
    if _worse(new["tolerant"], old["tolerant"], TOLERANT_MARGIN):
        found.append(f"tolerant {old['tolerant']:.4%} -> {new['tolerant']:.4%}")
    if _worse(new["word_delta_pt"], old["word_delta_pt"], WORD_MARGIN):
        found.append(f"word_delta_pt {_pt(old['word_delta_pt'])} -> {_pt(new['word_delta_pt'])}")
    return found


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
            f"strict {score['strict']:.4%} tolerant {score['tolerant']:.4%} words {_pt(score['word_delta_pt'])} pt")


def to_json(score, reference_hash):
    entry = {"reference": reference_hash, "pages": score["pages"], "text": score["text"],
             "strict": round(score["strict"], 8), "tolerant": round(score["tolerant"], 8)}
    word = score["word_delta_pt"]
    entry["word_delta_pt"] = "inf" if math.isinf(word) else round(word, 4)
    return entry


def from_json(entry):
    return {**entry, "word_delta_pt": float(entry["word_delta_pt"])}


# The gate -------------------------------------------------------------------------------------


class Gate:
    def __init__(self, fixtures, baseline_path, reference_dir, out, poppler):
        self.fixtures, self.baseline_path = fixtures, pathlib.Path(baseline_path)
        self.reference_dir, self.out, self.poppler = pathlib.Path(reference_dir), pathlib.Path(out), poppler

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
            candidate, error = golden.render(binary, fixture, self.out / "chromium" / f"{name}.pdf")
            if error:
                yield fixture, None, None, "error", error
                continue
            for old in self.out.glob(f"{name}-p*-chromium.png"):
                old.unlink()
            try:
                score = score_pdfs(candidate, reference, self.poppler)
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
        baseline = self.load()
        failed, changed = self.stale(baseline), False
        entries = baseline["fixtures"]
        for fixture, score, digest, status, detail in self.scores(binary):
            name = fixture["id"]
            entry = entries.get(name)
            if status == "ok" and entry is None:
                status, detail = "fail", "no baseline entry; run chromium.py record"
            elif status == "ok" and entry["reference"] != digest:
                status, detail = "fail", "reference changed since chromium-baseline.json was recorded; run record"
            elif status == "ok":
                old = from_json(entry)
                worse = regressions(old, score)
                better = improvements(old, score)
                if worse:
                    status, detail = "fail", "; ".join(worse)
                    self.review(fixture)
                elif ratchet and better:
                    entries[name] = to_json(score, digest)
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
    versions = {"gotenberg": gotenberg, "chromium": chromium, "image": pinned_image()}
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
         env=None):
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
    gate = Gate(fixtures, baseline_path, reference_dir, out, poppler)
    recorded = gate.load()
    header = f"# chromium.py {args.command}; poppler {poppler.version()}"
    if recorded["poppler"] and recorded["poppler"] != poppler.version():
        header += f" (chromium-baseline.json recorded with {recorded['poppler']})"
    versions = gate.versions()
    if versions:
        header += f"; references: gotenberg {versions.get('gotenberg')}, chromium {versions.get('chromium')}"
    if args.allow_host_poppler:
        header += "; host poppler allowed"
    print(header, flush=True)

    if args.command == "score":
        return 1 if gate.score(args.binary)[1] else 0
    if args.command == "record":
        return gate.record(args.binary)
    return gate.compare(args.binary, ratchet=args.command == "ratchet")


if __name__ == "__main__":
    sys.exit(main())
