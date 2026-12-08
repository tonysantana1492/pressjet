#!/usr/bin/env python3
"""Scale headers, forward references and same-page footnotes on the native engine."""
import argparse
import csv
from pathlib import Path
import statistics
import subprocess

from check import extract, text

CASES = [(10, 20, 10), (100, 500, 200), (500, 2500, 1000),
         (1000, 10000, 5000), (5000, 50000, 20000), (10000, 100000, 50000)]

STYLE = """<!doctype html><meta charset="utf-8"><title>Paged media scale</title><style>
@page { size: 380pt 410pt; margin: 30pt; @top-left { content: string(section); } }
body { margin: 0; font: 10pt sans-serif; }
h1 { font-size: 14pt; break-before: page; margin: 0 0 6pt; string-set: section content(); }
p { margin: 0 0 2pt; }
a.ref::after { content: " [" target-counter(attr(href), page) "]"; }
.note { float: footnote; }
</style>"""


def distribute(total, pages, page):
    return total * page // pages - total * (page - 1) // pages


def fixture(pages, refs, notes):
    yield STYLE
    for page in range(1, pages + 1):
        yield f'<h1 id="s{page}">Section-{page}</h1>\n'
        target = pages + 1 - page
        for i in range(distribute(refs, pages, page)):
            yield f'<p><a class="ref" href="#s{target}">Ref-{page}-{i}</a></p>\n'
        for i in range(distribute(notes, pages, page)):
            yield f'<p>Call-{page}-{i}<span class="note">Note-{page}-{i}</span></p>\n'


def verify(pdf, count, refs, notes):
    pages = extract(pdf)
    assert len(pages) == count, (len(pages), count)
    note_number = 0
    for number, page in enumerate(pages, 1):
        words = text(page)
        assert any(word == f"Section-{number}" and y < 30 for word, y, _ in page), number
        for i in range(distribute(refs, count, number)):
            assert f"Ref-{number}-{i} [{count + 1 - number}]" in words, (number, i, words)
        for i in range(distribute(notes, count, number)):
            note_number += 1
            assert any(word == f"Call-{number}-{i}[{note_number}]" and y < 250
                       for word, y, _ in page), (number, i)
            matching = [y for word, y, _ in page if word == f"Note-{number}-{i}"]
            assert len(matching) == 1 and matching[0] > 275, (number, i, matching)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda value: Path(value).resolve())
    parser.add_argument("output", type=Path)
    parser.add_argument("--up-to", type=int, default=10000)
    parser.add_argument("--runs", type=int, default=3)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    with (args.output / "scale.csv").open("w", newline="") as output:
        writer = csv.writer(output)
        writer.writerow(["pages", "references", "footnotes", "median_seconds", "peak_rss_kib", "pdf_bytes", "runs", "status"])
        for pages, refs, notes in CASES:
            if pages > args.up_to:
                continue
            source = args.output / f"scale-{pages}.html"
            with source.open("w") as contents:
                contents.writelines(fixture(pages, refs, notes))
            pdf = source.with_suffix(".pdf")
            timing = source.with_suffix(".time")
            runs = []
            status = "passed"
            try:
                for _ in range(args.runs):
                    subprocess.run(["/usr/bin/time", "-f", "%e %M", "-o", timing, args.binary,
                                    source, pdf, str(pages + 10),
                                    str(max(20_000, 12 * (pages + refs + notes)))],
                                   check=True, timeout=180)
                    elapsed, rss = timing.read_text().split()
                    runs.append((float(elapsed), int(rss)))
                verify(pdf, pages, refs, notes)
            except (subprocess.SubprocessError, AssertionError) as error:
                status = f"failed: {error}"
            row = [pages, refs, notes, statistics.median(x[0] for x in runs) if runs else "",
                   max((x[1] for x in runs), default=""), pdf.stat().st_size if pdf.exists() else "",
                   len(runs), status]
            writer.writerow(row)
            output.flush()
            print(*row, flush=True)


if __name__ == "__main__":
    main()
