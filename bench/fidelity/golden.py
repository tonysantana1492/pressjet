"""Gate A: the candidate's PDFs are the recorded bytes, or look the same as the baseline's.

    bench/fidelity/run.sh bench/fidelity/golden.py record <pressjet-bin>
    bench/fidelity/run.sh bench/fidelity/golden.py check <pressjet-bin> --require bytes|visual|tree
    bench/fidelity/run.sh bench/fidelity/golden.py accept-bytes <pressjet-bin>
    bench/fidelity/run.sh bench/fidelity/golden.py accept-visual <pressjet-bin> --fixture <id> --reason <text>
    bench/fidelity/golden.py baseline <commit>          (on the host: needs git and Docker)

Every command except `baseline` prints a `#` header with the poppler version and one line per
fixture, `id status detail`, and exits non-zero when any fixture fails. See README.md for the
visual-equivalence rule and how its thresholds were calibrated.
"""
import argparse
import functools
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys

import pixels

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
BIN_CACHE = ROOT / "target/fidelity/bin"
GOLDEN = HERE / "golden.json"
BASELINE = "7ed026a"

# The visual-equivalence rule (README.md, "Gate A", calibrated there): a pixel differs when, in
# some channel, it lies more than CHANNEL outside the range of the other render's pixels within
# REACH pixels of the same place, or when its colour lies more than HUE (RGB distance) from every
# blend of two colours within REACH pixels in the other render (from its colour where that is
# flat), in either direction; a page fails when more than PAGE of its pixels differ or any
# TILE_SIZE square tile has more than TILE of its pixels differing; a word fails when any edge of
# its box moves by more than WORD points.
CHANNEL = 96
REACH = 1
HUE = 24
PAGE = 0.0005
TILE_SIZE = 16
TILE = 0.04
WORD = 0.5
# The ink-band rule (README.md, "Gate A"): within every BAND_SEGMENT-pixel stretch of the page
# (rows or columns), the ink of every BAND_WIDTH-pixel window across must stay within BAND ink
# units per pixel of length of the other render's ink in that window moved by up to a pixel,
# after allowing BAND_SLOPE of the edge steps around the window.
BAND_WIDTH = 4
BAND_SEGMENT = 128
BAND_SLOPE = 0.35
BAND = 40
RESOLUTION = 144


COMMIT = re.compile(r"[0-9a-f]{7,40}")


def checked_commit(commit):
    """A commit id: 7 to 40 lowercase hex digits, so it is an immutable cache key, stays inside
    the cache directory and cannot be read as a git option."""
    if not isinstance(commit, str) or not COMMIT.fullmatch(commit):
        raise ValueError(f"not a commit id (7-40 hex digits): {commit!r}")
    return commit


def baseline_binary(commit):
    return BIN_CACHE / checked_commit(commit) / "pressjet"


def sha256(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()


class Poppler:
    """pdftoppm, pdftotext and pdfinfo from poppler-utils."""

    @staticmethod
    def _run(args, text=True):
        result = subprocess.run(args, capture_output=True, text=text)
        if result.returncode != 0:
            error = result.stderr if text else result.stderr.decode(errors="replace")
            raise RuntimeError(f"{args[0]} failed: {error.strip()}")
        return result.stdout

    def version(self):
        result = subprocess.run(["pdftoppm", "-v"], capture_output=True, text=True)
        return result.stderr.splitlines()[0].rsplit(" ", 1)[-1] if result.stderr else "unknown"

    def pages(self, pdf):
        for line in self._run(["pdfinfo", str(pdf)]).splitlines():
            if line.startswith("Pages:"):
                return int(line.split()[1])
        raise RuntimeError(f"pdfinfo reports no page count for {pdf}")

    def text(self, pdf):
        """The text of every page, in pdftotext's reading order."""
        pages = self._run(["pdftotext", "-enc", "UTF-8", str(pdf), "-"]).split("\f")
        return pages[:-1] if pages and pages[-1] == "" else pages

    def layout_text(self, pdf):
        """Text in physical order, preserving page boundaries and line endings."""
        pages = self._run(["pdftotext", "-layout", "-enc", "UTF-8", str(pdf), "-"]).split("\f")
        return pages[:-1] if pages and pages[-1] == "" else pages

    def words(self, pdf):
        return pixels.parse_bbox(self._run(["pdftotext", "-enc", "UTF-8", "-bbox", str(pdf), "-"]))

    def raster(self, pdf, number):
        ppm = self._run(["pdftoppm", "-r", str(RESOLUTION), "-f", str(number), "-l", str(number), "-singlefile",
                         str(pdf)], text=False)
        return pixels.read_ppm(ppm)


class Thresholds:
    def __init__(self, channel=CHANNEL, reach=REACH, hue=HUE, page=PAGE, tile_size=TILE_SIZE, tile=TILE, word=WORD,
                 band_width=BAND_WIDTH, band_segment=BAND_SEGMENT, band_slope=BAND_SLOPE, band=BAND):
        self.channel, self.reach, self.hue, self.page, self.tile_size, self.tile, self.word = (
            channel, reach, hue, page, tile_size, tile, word)
        self.band_width, self.band_segment, self.band_slope, self.band = band_width, band_segment, band_slope, band


class Comparison:
    """The visual comparison of one fixture: failures (empty when equivalent) and the worst
    measurements, which calibration reads."""

    def __init__(self):
        self.failures = []
        self.pages = 0
        self.page_fraction = 0.0
        self.tile_fraction = 0.0
        self.raw_page_fraction = 0.0  # without the neighbourhood range test
        self.raw_tile_fraction = 0.0
        self.excess = []
        self.word_shift = 0.0
        self.band = 0.0
        self.bands = {}  # (segment, width, slope) -> worst band discrepancy, with `band_sweep`


def compare_pdfs(baseline, candidate, poppler, limits, review_prefix=None, record=False, band_sweep=None):
    """Applies the visual-equivalence rule. Writes `<review_prefix>-p<n>-diff.png` for every page
    that fails it. For calibration, `record` keeps every page's pixel excesses in `result.excess`
    and `band_sweep` ({segment: (widths, slopes)}) the worst band discrepancy of each in `result.bands`."""
    result = Comparison()
    base_pages, cand_pages = poppler.pages(baseline), poppler.pages(candidate)
    if base_pages != cand_pages:
        result.failures.append(f"pages {cand_pages} != {base_pages}")
        return result
    result.pages = base_pages
    failing = {}  # page number -> failures on that page

    base_text, cand_text = poppler.text(baseline), poppler.text(candidate)
    for number in range(1, base_pages + 1):
        a = base_text[number - 1] if number <= len(base_text) else ""
        b = cand_text[number - 1] if number <= len(cand_text) else ""
        if a != b:
            failing.setdefault(number, []).append(f"text differs near {_first_difference(a, b)!r}")

    base_words, cand_words = poppler.words(baseline), poppler.words(candidate)
    for number in range(1, base_pages + 1):
        a = base_words[number - 1] if number <= len(base_words) else []
        b = cand_words[number - 1] if number <= len(cand_words) else []
        if [w[0] for w in a] != [w[0] for w in b]:
            failing.setdefault(number, []).append(f"words {len(b)} != {len(a)}")
            continue
        worst, word = 0.0, None
        for x, y in zip(a, b):
            shift = max(abs(x[i] - y[i]) for i in range(1, 5))
            if shift > worst:
                worst, word = shift, y[0]
        result.word_shift = max(result.word_shift, worst)
        if worst > limits.word:
            failing.setdefault(number, []).append(f"word {word!r} moved {worst:.2f} pt")

    for number in range(1, base_pages + 1):
        a, b = poppler.raster(baseline, number), poppler.raster(candidate, number)
        diff = pixels.compare(a, b, channel=limits.channel, tile=limits.tile_size, reach=limits.reach,
                              hue=limits.hue, record=record)
        if record:
            result.excess.append((a.width * a.height, diff.excess or []))
        if diff.size_mismatch:
            failing.setdefault(number, []).append(f"size {diff.size_mismatch}")
        else:
            result.page_fraction = max(result.page_fraction, diff.fraction)
            result.tile_fraction = max(result.tile_fraction, diff.worst_tile)
            result.raw_page_fraction = max(result.raw_page_fraction, diff.raw_fraction)
            result.raw_tile_fraction = max(result.raw_tile_fraction, diff.raw_worst_tile)
            if diff.fraction > limits.page or diff.worst_tile > limits.tile:
                x, y = diff.worst_tile_at
                failing.setdefault(number, []).append(
                    f"pixels {diff.fraction:.4%} tile {diff.worst_tile:.1%} at {x},{y}px")
            bands = pixels.band_ink(a, b, (limits.band_width,), limits.band_segment, (limits.band_slope,))
            ink, where = bands.worst[limits.band_width, limits.band_slope]
            result.band = max(result.band, ink)
            if ink > limits.band:
                axis, x, y = where
                failing.setdefault(number, []).append(f"ink {ink:.0f} in {axis} at {x},{y}px")
            for segment, (widths, slopes) in (band_sweep or {}).items():
                swept = pixels.band_ink(a, b, widths, segment, slopes)
                for (width, slope), (value, _) in swept.worst.items():
                    key = (segment, width, slope)
                    result.bands[key] = max(result.bands.get(key, 0.0), value)
        if number in failing and review_prefix is not None:
            pixels.write_png(f"{review_prefix}-p{number}-diff.png", pixels.review(a, b, diff))

    for number in sorted(failing):
        result.failures.extend(f"p{number} {failure}" for failure in failing[number])
    return result


def _first_difference(a, b):
    index = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    return b[max(0, index - 10):index + 20]


def render(binary, fixture, target, *, pagination=None):
    """Renders `fixture` with `binary` into `target`; returns (target, None) or (None, error)."""
    target = pathlib.Path(target)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.unlink(missing_ok=True)
    binary = str(pathlib.Path(binary).resolve())
    if fixture["kind"] == "template":
        command = [binary, "template", "render", fixture["path"], fixture["data"], str(target)]
    else:
        command = [binary, "render", fixture["path"], "-o", str(target), "--quiet"]
        if pagination and fixture["kind"] == "html":
            command.extend(["--pagination", pagination])
            # Older binaries already used a dictionary for locally tagged
            # text. Reproduce that platform capability for archived prints.
            if fixture.get("dictionary") and supports_dictionary(binary):
                command.append("--dictionary-hyphens")
    result, error = run(binary, command)
    if error is None and not target.is_file():
        error = f"exit status {result.returncode}"
    return (None, error) if error else (target, None)


def run(binary, command):
    """Runs `command` without PRESSJET_* variables; returns (result, error)."""
    env = {key: value for key, value in os.environ.items() if not key.startswith("PRESSJET_")}
    try:
        result = subprocess.run(command, capture_output=True, env=env, timeout=600)
    except (OSError, subprocess.TimeoutExpired) as error:
        return None, f"cannot run {binary}: {error}"
    if result.returncode != 0:
        lines = result.stderr.decode(errors="replace").strip().splitlines()
        return result, lines[0] if lines else f"exit status {result.returncode}"
    return result, None


@functools.lru_cache(maxsize=None)
def supports_dictionary(binary):
    result, error = run(binary, [str(pathlib.Path(binary).resolve()), "--help"])
    return error is None and b"--dictionary-hyphens" in result.stdout


@functools.lru_cache(maxsize=None)
def supports_pagination(binary):
    """Historical baselines predate the HTML pagination flag."""
    result, error = run(binary, [str(pathlib.Path(binary).resolve()), "--help"])
    return error is None and b"--pagination" in result.stdout


class Gate:
    def __init__(self, fixtures, golden_path, out, poppler, baseline_bin, limits=None):
        self.fixtures, self.golden_path, self.out = fixtures, pathlib.Path(golden_path), pathlib.Path(out)
        self.poppler, self.baseline_bin, self.limits = poppler, baseline_bin, limits or Thresholds()

    # Rendering ---------------------------------------------------------------------------------

    def render(self, binary, fixture, role):
        """Renders `fixture` with `binary` into out/golden/<role>/<id>.pdf; returns (path, error)."""
        pagination = None
        if fixture["kind"] == "html" and (role == "candidate" or supports_pagination(binary)):
            pagination = "chromium"
        return render(binary, fixture, self.out / "golden" / role / f"{fixture['id']}.pdf",
                      pagination=pagination)

    def tree(self, binary, fixture, role):
        """The native JSON tree `pressjet compile` prints for an html fixture, saved as
        out/golden/<role>/<id>.tree.json; returns (sha256, error)."""
        binary = str(pathlib.Path(binary).resolve())
        result, error = run(binary, [binary, "compile", fixture["path"]])
        if error:
            return None, error
        if not result.stdout.strip():
            return None, "compile printed nothing"
        target = self.out / "golden" / role / f"{fixture['id']}.tree.json"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(result.stdout)
        return hashlib.sha256(result.stdout).hexdigest(), None

    # golden.json --------------------------------------------------------------------------------

    def load(self):
        if not self.golden_path.is_file():
            return {"poppler": None, "fixtures": {}}
        text = self.golden_path.read_text(encoding="utf-8").strip()
        recorded = json.loads(text) if text else {}
        return {"poppler": recorded.get("poppler"), "fixtures": recorded.get("fixtures", {})}

    def save(self, golden):
        # Written in place: run.sh bind-mounts this single file into a read-only repository.
        with open(self.golden_path, "w", encoding="utf-8") as out:
            out.write(json.dumps(golden, indent=2, ensure_ascii=False) + "\n")

    # Commands -----------------------------------------------------------------------------------

    def record(self, binary):
        fixtures, failed = {}, False
        for fixture in self.fixtures:
            first, error = self.render(binary, fixture, "record-1")
            second, error = (None, error) if error else self.render(binary, fixture, "record-2")
            if error:
                print(f"{fixture['id']} error {error}")
                failed = True
                continue
            a, b = sha256(first), sha256(second)
            if a != b:
                print(f"{fixture['id']} fail nondeterministic {a[:12]} != {b[:12]}")
                failed = True
                continue
            entry = {"baseline": BASELINE, "pdf": a}
            if fixture["kind"] == "html":
                one, error = self.tree(binary, fixture, "record-1")
                two, error = (None, error) if error else self.tree(binary, fixture, "record-2")
                if error:
                    print(f"{fixture['id']} error {error}")
                    failed = True
                    continue
                if one != two:
                    print(f"{fixture['id']} fail nondeterministic tree {one[:12]} != {two[:12]}")
                    failed = True
                    continue
                entry["tree"] = one
            fixtures[fixture["id"]] = entry
            print(f"{fixture['id']} ok {a[:12]}")
        if failed:
            print("# golden.json not written")
            return 1
        self.save({"poppler": self.poppler.version(), "fixtures": fixtures})
        return 0

    def verify(self, binary, require, golden):
        """Checks every fixture; yields (fixture, candidate pdf, status, detail)."""
        for fixture in self.fixtures:
            entry = golden["fixtures"].get(fixture["id"])
            candidate, error = self.render(binary, fixture, "candidate")
            if error:
                yield fixture, None, "error", error
                continue
            if entry is None:
                yield fixture, candidate, "fail", "no golden entry; run record"
                continue
            digest = sha256(candidate)
            if digest == entry["pdf"]:
                yield fixture, candidate, "ok", "bytes"
                continue
            if require == "bytes":
                yield fixture, candidate, "fail", f"pdf {digest[:12]} != {entry['pdf'][:12]}"
                continue
            yield (fixture, candidate) + self.visual(fixture, candidate, entry)

    def visual(self, fixture, candidate, entry):
        commit = entry["baseline"]
        try:
            binary = pathlib.Path(self.baseline_bin(checked_commit(commit)))
        except ValueError as error:
            return "error", f"golden.json baseline: {error}"
        if not binary.is_file():
            return "error", f"no baseline binary {binary}; run golden.py baseline {commit} on the host"
        baseline, error = self.render(binary, fixture, "baseline")
        if error:
            return "error", f"baseline {commit}: {error}"
        # A baseline moved by accept-visual must still render the PDF that was accepted.
        expected = entry.get("baseline_pdf")
        if expected and sha256(baseline) != expected:
            return "fail", (f"baseline {commit} renders {sha256(baseline)[:12]}, not the accepted "
                            f"{expected[:12]}")
        for old in self.out.glob(f"{fixture['id']}-p*-diff.png"):
            old.unlink()
        try:
            result = compare_pdfs(baseline, candidate, self.poppler, self.limits, self.out / fixture["id"])
        except (RuntimeError, ValueError) as error:  # poppler cannot read one of the PDFs
            return "error", str(error).splitlines()[0]
        if result.failures:
            return "fail", "; ".join(result.failures)
        return "ok", (f"visual {result.pages} pages, pixels {result.page_fraction:.4%}, "
                      f"tile {result.tile_fraction:.1%}, ink {result.band:.0f}, words {result.word_shift:.3f} pt")

    def verify_tree(self, binary, golden):
        """Compares only the compiled tree of every html fixture; yields (fixture, status, detail)."""
        for fixture in self.fixtures:
            if fixture["kind"] != "html":
                yield fixture, "ok", "not an html fixture"
                continue
            entry = golden["fixtures"].get(fixture["id"])
            digest, error = self.tree(binary, fixture, "candidate")
            if error:
                yield fixture, "error", error
            elif entry is None:
                yield fixture, "fail", "no golden entry; run record"
            elif "tree" not in entry:
                yield fixture, "fail", "no tree hash; run record"
            elif digest == entry["tree"]:
                yield fixture, "ok", "tree"
            else:
                yield fixture, "fail", f"tree {digest[:12]} != {entry['tree'][:12]}"

    def stale(self, golden):
        """Reports golden.json entries whose fixture is no longer in the corpus."""
        ids = {fixture["id"] for fixture in self.fixtures}
        missing = [name for name in golden["fixtures"] if name not in ids]
        for name in missing:
            print(f"{name} fail in golden.json but not in the corpus")
        return bool(missing)

    def check(self, binary, require):
        golden = self.load()
        failed = self.stale(golden)
        if require == "tree":
            results = self.verify_tree(binary, golden)
        else:
            results = ((fixture, status, detail) for fixture, _, status, detail in self.verify(binary, require, golden))
        for fixture, status, detail in results:
            print(f"{fixture['id']} {status} {detail}")
            failed |= status != "ok"
        return 1 if failed else 0

    def accept_bytes(self, binary):
        golden = self.load()
        failed, changed = self.stale(golden), False
        for fixture, candidate, status, detail in self.verify(binary, "visual", golden):
            print(f"{fixture['id']} {status} {detail}")
            if status != "ok":
                failed = True
                continue
            entry = golden["fixtures"][fixture["id"]]
            # The tree moves only together with a PDF that passed, never on its own; when it
            # cannot be compiled the fixture is left as it was.
            digest = None
            if fixture["kind"] == "html":
                digest, error = self.tree(binary, fixture, "candidate")
                if error:
                    print(f"{fixture['id']} error tree: {error}")
                    failed = True
                    continue
            if detail != "bytes":
                entry["pdf"] = sha256(candidate)
                changed = True
            if digest is not None and entry.get("tree") != digest:
                entry["tree"] = digest
                changed = True
        if changed:
            self.save(golden)
        return 1 if failed else 0

    def accept_visual(self, binary, fixture_id, reason, commit):
        """`binary` must be a build of `commit`, from a clean tree: visual() checks later that the
        commit's build still renders the accepted PDF."""
        golden = self.load()
        fixture = next((f for f in self.fixtures if f["id"] == fixture_id), None)
        if fixture is None:
            print(f"{fixture_id} error not in the corpus")
            return 1
        candidate, error = self.render(binary, fixture, "candidate")
        if error:
            print(f"{fixture_id} error {error}")
            return 1
        digest = sha256(candidate)
        entry = {"baseline": commit, "pdf": digest, "baseline_pdf": digest, "reason": reason}
        if fixture["kind"] == "html":
            entry["tree"], error = self.tree(binary, fixture, "candidate")
            if error:
                print(f"{fixture_id} error tree: {error}")
                return 1
        golden["fixtures"][fixture_id] = entry
        if golden["poppler"] is None:
            golden["poppler"] = self.poppler.version()
        self.save(golden)
        print(f"{fixture_id} ok baseline {commit}; build it with golden.py baseline {commit}")
        return 0


def current_commit(env):
    """The commit accept-visual records: FIDELITY_COMMIT (run.sh exports the host's HEAD) or git.
    Refuses a tree with uncommitted changes (FIDELITY_DIRTY=1, or git status on the host), whose
    output that commit could not reproduce; golden.json itself does not count."""
    dirty = env.get("FIDELITY_DIRTY")
    if dirty is None:
        status = subprocess.run(["git", "-C", str(ROOT), "status", "--porcelain", "--", ".",
                                 ":!bench/fidelity/golden.json"], capture_output=True, text=True)
        dirty = "1" if status.returncode != 0 or status.stdout.strip() else "0"
    if dirty != "0":
        raise SystemExit("golden.py: the tree has uncommitted changes; commit them first so the recorded "
                         "commit reproduces the accepted output")
    commit = env.get("FIDELITY_COMMIT")
    if not commit:
        result = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--short=7", "HEAD"], capture_output=True,
                                text=True)
        if result.returncode != 0:
            raise SystemExit("golden.py: cannot tell the current commit; set FIDELITY_COMMIT")
        commit = result.stdout.strip()
    try:
        return checked_commit(commit)
    except ValueError as error:
        raise SystemExit(f"golden.py: {error}")


def build_baseline(commit):
    """Builds `commit` with its scripts/build-binary.sh in a temporary worktree under target/."""
    cached = baseline_binary(commit)  # refuses anything but a commit id
    if cached.is_file():
        print(f"{commit} ok cached {cached.relative_to(ROOT)}")
        return cached
    worktree = ROOT / "target/fidelity/worktrees" / commit
    worktree.parent.mkdir(parents=True, exist_ok=True)
    if worktree.exists():
        _remove_worktree(worktree)
    subprocess.run(["git", "-C", str(ROOT), "worktree", "add", "--detach", str(worktree), commit], check=True,
                   stdout=subprocess.DEVNULL)
    try:
        script = worktree / "scripts/build-binary.sh"
        if not script.is_file():
            raise SystemExit(f"golden.py: {commit} has no scripts/build-binary.sh")
        subprocess.run(["sh", str(script)], check=True, stdout=subprocess.DEVNULL)
        built = worktree / "target/static/release/pressjet"
        cached.parent.mkdir(parents=True, exist_ok=True)
        partial = cached.with_suffix(".partial")
        shutil.copyfile(built, partial)
        partial.chmod(0o755)
        partial.replace(cached)
    except BaseException:
        # The build's own error is the one to report; a failed cleanup is only mentioned.
        try:
            _remove_worktree(worktree)
        except Exception as cleanup:  # noqa: BLE001
            print(f"golden.py: could not remove {worktree}: {cleanup}", file=sys.stderr)
        raise
    _remove_worktree(worktree)
    print(f"{commit} ok built {cached.relative_to(ROOT)}")
    return cached


def _remove_worktree(worktree):
    # build-binary.sh runs the compiler as root, so its target directory is removed by a container.
    if (worktree / "target").exists():
        subprocess.run(["docker", "run", "--rm", "-v", f"{worktree}:/w", "--entrypoint", "rm",
                        "rust:1.100-alpine", "-rf", "/w/target"], check=True)
    subprocess.run(["git", "-C", str(ROOT), "worktree", "remove", "--force", str(worktree)], check=True)


def main(argv=None, *, poppler=None, fixtures=None, golden_path=GOLDEN, out=None, baseline_bin=baseline_binary,
         env=None):
    env = os.environ if env is None else env
    parser = argparse.ArgumentParser(prog="golden.py")
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("baseline", help="build a commit's binary into target/fidelity/bin").add_argument("commit")
    commands = {
        "record": sub.add_parser("record", help="write golden.json from a binary's output"),
        "check": sub.add_parser("check", help="compare a binary's output with golden.json"),
        "accept-bytes": sub.add_parser("accept-bytes", help="take new hashes of visually equivalent output"),
        "accept-visual": sub.add_parser("accept-visual", help="move one fixture's baseline to this commit"),
    }
    for command in commands.values():
        command.add_argument("binary")
        command.add_argument("--allow-host-poppler", action="store_true",
                             help="run with this machine's poppler instead of the pinned image's")
    commands["check"].add_argument("--require", choices=("bytes", "visual", "tree"), required=True)
    commands["accept-visual"].add_argument("--fixture", required=True)
    commands["accept-visual"].add_argument("--reason", required=True)
    args = parser.parse_args(argv)

    if args.command == "baseline":
        try:
            build_baseline(args.commit)
        except ValueError as error:
            print(f"golden.py: {error}", file=sys.stderr)
            return 2
        return 0
    if not env.get("PRESSJET_FIDELITY_CONTAINER") and not args.allow_host_poppler:
        print("golden.py: run inside the pinned image (bench/fidelity/run.sh) so poppler is the same everywhere, "
              "or pass --allow-host-poppler", file=sys.stderr)
        return 2

    poppler = poppler or Poppler()
    out = pathlib.Path(out or env.get("FIDELITY_OUT") or ROOT / "target/fidelity")
    if fixtures is None:
        import build_corpus
        fixtures = build_corpus.load(out / "corpus")
    if not fixtures:
        print("golden.py: the corpus has no fixtures", file=sys.stderr)
        return 1
    gate = Gate(fixtures, golden_path, out, poppler, baseline_bin)
    recorded = gate.load()["poppler"]
    header = f"# golden.py {args.command}; poppler {poppler.version()}"
    if recorded and recorded != poppler.version():
        header += f" (golden.json recorded with {recorded})"
    if args.allow_host_poppler:
        header += "; host poppler allowed"
    print(header, flush=True)

    if args.command == "record":
        return gate.record(args.binary)
    if args.command == "check":
        return gate.check(args.binary, args.require)
    if args.command == "accept-bytes":
        return gate.accept_bytes(args.binary)
    return gate.accept_visual(args.binary, args.fixture, args.reason, current_commit(env))


if __name__ == "__main__":
    sys.exit(main())
