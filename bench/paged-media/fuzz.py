#!/usr/bin/env python3
"""Exercise combinations of paged CSS with a reproducible sequence of documents."""
import argparse
from pathlib import Path
import random
import tempfile

from check import render, text

STYLE = """<!doctype html><html lang="en"><meta charset="utf-8"><title>Editorial fixture</title>
<style>
@page { size: 340pt 290pt; margin: 30pt;
  @top-left { content: string(section) " · " counter(page); }
}
body { margin: 0; font: 10pt sans-serif; }
h2 { font-size: 15pt; string-set: section content(); margin: 0 0 6pt; }
section { break-before: page; }
p { margin: 0 0 3pt; }
a::after { content: " [" target-counter(attr(href), page) "]"; }
.note { float: footnote; }
</style>"""


def run(binary, seed, count):
    rng = random.Random(seed)
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory)
        for index in range(count):
            expected = []
            notes = 0
            count_pages = rng.randrange(3, 14)
            html = [STYLE]
            for page in range(1, count_pages + 1):
                html.append(f'<section><h2 id="p{page}">Section-{page}</h2>')
                refs, calls = [], []
                for line in range(rng.randrange(1, 6)):
                    if rng.choice((True, False)):
                        target = rng.randrange(1, count_pages + 1)
                        label = f"Ref-{page}-{line}"
                        html.append(f'<p><a href="#p{target}">{label}</a></p>')
                        refs.append(f"{label} [{target}]")
                    else:
                        notes += 1
                        label = f"Call-{page}-{line}"
                        detail = f"Detail-{page}-{line}"
                        html.append(f'<p>{label}<span class="note">{detail}</span></p>')
                        calls.append((f"{label}[{notes}]", detail))
                expected.append((refs, calls))
                html.append("</section>")
            source = path / "case.html"
            source.write_text("".join(html))
            pages = render(binary, source, path / "case.pdf")
            assert len(pages) == count_pages, (seed, index)
            for number, (page, (refs, calls)) in enumerate(zip(pages, expected, strict=True), 1):
                assert any(word == f"Section-{number}" and top < 30 for word, top, _ in page), (seed, index, number)
                words = text(page)
                for ref in refs:
                    assert ref in words, (seed, index, number, ref, words)
                for call, note in calls:
                    assert call in words and words.count(note) == 1, (seed, index, number, call, note)
                    assert any(word == note and top > 180 for word, top, _ in page)
    print(f"Passed {count} generated documents (seed {seed}).")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda value: Path(value).resolve())
    parser.add_argument("--seed", type=int, default=1066)
    parser.add_argument("--count", type=int, default=40)
    args = parser.parse_args()
    run(args.binary, args.seed, args.count)


if __name__ == "__main__":
    main()
