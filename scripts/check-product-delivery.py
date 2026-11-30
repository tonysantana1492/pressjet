#!/usr/bin/env python3
"""Compare the two-page invoice produced by two PressJet binaries."""

import argparse
import hashlib
import json
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
EXAMPLES = ROOT / "docs" / "agents" / "examples"
TEMPLATE = EXAMPLES / "invoice.template.json"
DATA = EXAMPLES / "invoice.data.json"


def run(*command):
    return subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout


def digest(data):
    return hashlib.sha256(data).hexdigest()


def geometry(pdf):
    xml = ET.fromstring(run("pdftotext", "-bbox-layout", str(pdf), "-"))
    return [
        [[(word.text, tuple(float(word.get(key)) for key in ("xMin", "yMin", "xMax", "yMax")))
          for word in line.iterfind("{*}word")] for line in page.iterfind(".//{*}line")]
        for page in xml.iterfind(".//{*}page")
    ]


def inspect(binary, path):
    version = run(binary, "--version").decode().strip()
    report = json.loads(run(binary, "template", "check", TEMPLATE, DATA))
    if report != {"ok": True, "pageCount": 2, "diagnostics": [], "omitted": 0}:
        raise ValueError(f"{version} produced an unexpected layout report: {report}")
    run(binary, "template", "render", TEMPLATE, DATA, path)
    bbox = geometry(path)
    if len(bbox) != 2 or not all(bbox):
        raise ValueError(f"{version} produced an empty or missing page")
    return {
        "version": version,
        "binarySha256": digest(Path(binary).read_bytes()),
        "pdfSha256": digest(path.read_bytes()),
        "outputBytes": path.stat().st_size,
        "report": report,
    }, bbox


def compare(baseline, candidate):
    for page_no, (before, after) in enumerate(zip(baseline, candidate), 1):
        if [[word for word, _ in line] for line in before] != [
            [word for word, _ in line] for line in after
        ]:
            raise ValueError(f"page {page_no} changed its lines")
        for before_line, after_line in zip(before, after):
            for (word, a), (_, b) in zip(before_line, after_line):
                if any(abs(left - right) > 0.25 for left, right in zip(a, b)):
                    raise ValueError(f"page {page_no} moved {word!r}: {a} → {b}")


def check_extended(binaries, folder):
    fixtures = ROOT / "spec" / "fixtures"
    lease = fixtures / "lease.document.json"
    def fixed_page(number):
        return {
            "type": "page", "properties": {"size": "A5", "style": {"padding": 24}},
            "children": [
                {"type": "text", "properties": {"style": {"fontSize": 16}},
                 "children": [f"Invoice batch · page {number}"]},
                {"type": "text", "properties": {},
                 "children": ["Reference A42 · One item · $24.00"]},
            ],
        }
    cases = [(lease, None)]
    for count in (25, 50, 100, 200):
        source = Path(folder) / f"{count}-pages.json"
        source.write_text(json.dumps({
            "type": "document", "properties": {"title": "Invoice batch"},
            "children": [fixed_page(page) for page in range(1, count + 1)],
        }))
        cases.append((source, count))
    results = []
    for fixture, expected in cases:
        paths = [Path(folder) / name for name in ("extra-baseline.pdf", "extra-candidate.pdf")]
        for binary, path in zip(binaries, paths):
            run(binary, "render", fixture, "--quiet", "-o", path)
        baseline, candidate = (path.read_bytes() for path in paths)
        if baseline != candidate:
            raise ValueError(f"{fixture.name} changed its PDF bytes")
        measured = len(geometry(paths[1]))
        if expected is not None and expected != measured:
            raise ValueError(f"{fixture.name} has {measured} pages instead of {expected}")
        results.append({"fixture": fixture.name, "pages": measured, "pdfSha256": digest(candidate)})
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--rounds", type=int, default=10)
    parser.add_argument("--extended", action="store_true", help="Include the lease and 25–200 page layouts")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be at least 1")
    binaries = [str(args.baseline.resolve()), str(args.candidate.resolve())]
    with tempfile.TemporaryDirectory(prefix="pressjet-fidelity-") as tmp:
        paths = [Path(tmp) / name for name in ("baseline.pdf", "candidate.pdf")]
        before, reference = inspect(binaries[0], paths[0])
        after, measured = inspect(binaries[1], paths[1])
        compare(reference, measured)
        # Pinning rasterizer version is important when the result is archived from another machine.
        for page in (1, 2):
            args_for_page = ("-r", "144", "-f", str(page), "-l", str(page), "-singlefile", "-png")
            images = [run("pdftoppm", *args_for_page, str(path)) for path in paths]
            if images[0] != images[1]:
                raise ValueError(f"page {page} differs in the 144 dpi raster comparison")
        samples = [[], []]
        for round_no in range(args.rounds):
            for index in (range(2) if round_no % 2 == 0 else reversed(range(2))):
                start = time.perf_counter()
                run(binaries[index], "template", "render", TEMPLATE, DATA, paths[index])
                samples[index].append(round((time.perf_counter() - start) * 1000, 3))
        extended = check_extended(binaries, tmp) if args.extended else []
    print(json.dumps({
        "fixture": "invoice",
        "templateSha256": digest(TEMPLATE.read_bytes()),
        "dataSha256": digest(DATA.read_bytes()),
        "baseline": before,
        "candidate": after,
        "rasterDpi": 144,
        "additionalFixtures": extended,
        "cliProcessElapsedMs": {
            label: {"samples": values, "median": statistics.median(values)}
            for label, values in zip(("baseline", "candidate"), samples)
        },
    }, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
