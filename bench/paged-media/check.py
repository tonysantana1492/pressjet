#!/usr/bin/env python3
"""Assert page content and position with Poppler from PDFs produced by the public CLI."""
import argparse
import json
import re
import shutil
from pathlib import Path
import subprocess
import tempfile
import xml.etree.ElementTree as ET

FIXTURES = Path(__file__).with_name("fixtures")


def extract(pdf):
    output = subprocess.check_output(["pdftotext", "-bbox", pdf, "-"])
    return [[(word.text, float(word.attrib["yMin"]), float(word.attrib["yMax"]))
             for word in page.findall(".//{*}word")]
            for page in ET.fromstring(output).findall(".//{*}page")]


def text(page):
    return " ".join(word for word, _, _ in page)


def render(binary, source, pdf):
    subprocess.run([binary, "render", source, "-o", pdf, "--quiet"], check=True)
    return extract(pdf)


def check(binary, out):
    def fixture(name):
        return render(binary, FIXTURES / f"{name}.html", out / f"{name}.pdf")

    pages = fixture("string-set")
    assert len(pages) == 2
    for page, heading in zip(pages, ("Installation", "Configuration"), strict=True):
        found = [top for word, top, _ in page if word == heading]
        assert len(found) == 2 and min(found) < 32, found

    selected = fixture("string-selection")
    assert len(selected) == 3
    for page, expected in zip(selected, (
        ("First=Alpha", "Start=", "Last=Beta", "Except="),
        ("First=Gamma", "Start=Gamma", "Last=Gamma", "Except="),
        ("First=Gamma", "Start=Gamma", "Last=Gamma", "Except=Gamma"),
    ), strict=True):
        margin_words = {word for word, top, _ in page if top < 36 or top > 244}
        assert set(expected) == margin_words, (expected, margin_words)

    headings = fixture("running-element-sections")
    assert len(headings) == 3
    assert " ".join(word for word, top, _ in headings[0] if top < 36) == "Front banner Second banner"
    assert text(headings[1]).count("Chapter banner") == 2
    assert text(headings[2]).count("Chapter banner") == 3

    scoped = " ".join(text(page) for page in fixture("counters"))
    for value in (
        "I. Introduction", "II. Operations", "Figure 1.1 Diagram A",
        "Figure 1.2 Diagram B", "Figure 2.1 Diagram C", "(figure 2)",
        "(section 1.1)", "1.1 Child entry", "2 Second entry",
    ):
        assert value in scoped, (value, scoped)

    layouts = fixture("named-pages")
    assert len(layouts) == 3
    assert " ".join(word for word, top, _ in layouts[0] if top < 30) == "Portrait FIRST"
    assert "Appendix (page II)" in text(layouts[0])
    assert "BLANK" in text(layouts[1]) and "Wiring diagram" not in text(layouts[1])
    assert "Wiring diagram" in text(layouts[2])
    assert "Appendix page 2" in text(layouts[2])
    sizes = ET.fromstring(subprocess.check_output(
        ["pdftotext", "-bbox", out / "named-pages.pdf", "-"],
    )).findall(".//{*}page")
    assert [round(float(page.attrib["width"])) for page in sizes] == [360, 480, 480]

    index_pages = fixture("figure-table-index")
    assert len(index_pages) == 3
    index_text = text(index_pages[0])
    assert "Figure 1" in index_text and "Connection diagram" in index_text
    assert "Table 1" in index_text and "Supply voltage" in index_text
    assert any(word.endswith("2") for word, *_ in index_pages[0])
    assert any(word.endswith("3") for word, *_ in index_pages[0])
    assert next(top for word, top, _ in layouts[0] if word == "Cover") > 45

    notes = fixture("endnotes")
    assert len(notes) == 2
    assert "Quoted sentence.[1]" in text(notes[0])
    assert "Supporting detail" not in text(notes[0])
    assert "(1) Local detail" in text(notes[0])
    assert "Local detail" not in text(notes[1])
    assert "Sources and notes" in text(notes[1])
    assert "[1] Supporting detail" in text(notes[1])

    formatted = fixture("formatted-notes")
    assert len(formatted) == 1
    assert "First call[1]. Second call[2]." in text(formatted[0])
    assert "[1] Safety alert in the manual." in text(formatted[0])
    assert "[2] Revision note." in text(formatted[0])

    pages = fixture("running-element-control")
    assert len(pages) == 2 and all("Operator Guide" in text(page) for page in pages)

    pages = fixture("footnote")
    assert len(pages) == 2
    assert "Rated" not in text(pages[0])
    assert text(pages[1]).count("Rated") == 1
    assert any("[1]" in word and top < 100 for word, top, _ in pages[1])
    assert any(word == "Rated" and top > 170 for word, top, _ in pages[1])

    for name, destination in (("target-counter", 2), ("target-counter-extra-page", 3)):
        pages = fixture(name)
        assert len(pages) == destination
        assert f"(see page {destination})" in text(pages[0]), text(pages[0])
        assert "Supply voltage" in text(pages[-1])

    rtl = fixture("rtl-paged-media")
    assert len(rtl) == 2
    for page, title in zip(rtl, ("دليل", "נספח"), strict=True):
        assert any(word in {title, title[::-1]} and top < 30 for word, top, _ in page)
    assert any(word in {"[2]", "]2["} for word, _, _ in rtl[0])
    assert any(word in {"הערה", "הרעה"} and top > 200 for word, top, _ in rtl[0])

    # Two-digit physical pages, a self-reference and a reference inside a table.
    digits = out / "reference-digits.html"
    for destination in (9, 10, 9):
        digits.write_text("""<!doctype html><meta charset="utf-8"><style>
@page { size: 420pt 280pt; margin: 26pt; }
body { margin: 0; font: 10pt sans-serif; font-variant-numeric: proportional-nums; }
.new { break-before: page; }
a::after { content: " [" target-counter(attr(href), page) "]"; }
</style><p id="start"><a href="#start">Self</a></p>
<table><tbody><tr><td><a href="#end">Table</a></td></tr></tbody></table>"""
                          + '<div class="new">Spacer</div>' * (destination - 2)
                          + '<h2 class="new" id="end">Destination</h2>')
        pages = render(binary, digits, out / f"reference-digits-{destination}.pdf")
        assert len(pages) == destination and "Destination" in text(pages[-1])
        assert "Self [1]" in text(pages[0]) and f"Table [{destination}]" in text(pages[0])

    repeated_targets = out / "many-to-one.html"
    repeated_targets.write_text("""<!doctype html><meta charset="utf-8"><style>
@page { size: 420pt 280pt; margin: 26pt; }
body { margin: 0; font: 10pt sans-serif; }
h2 { break-before: page; margin: 0; }
a::after { content: " [" target-counter(attr(href), page) "]"; }
</style>"""
                                + "".join("<h2>Index</h2><p>" + " ".join(
                                    f'<a href="#end">Ref-{i}-{j}</a>' for j in range(20))
                                    + "</p>" for i in range(100))
                                + '<h2 id="end">Destination</h2>')
    pages = render(binary, repeated_targets, out / "many-to-one.pdf")
    assert len(pages) == 101 and "Destination" in text(pages[-1])
    for i, page in enumerate(pages[:-1]):
        assert text(page).count("[101]") == 20, (i + 1, text(page))

    pages = fixture("index")
    assert len(pages) == 3
    entries = pages[0]
    assert "Power and setup" in text(entries) and "Operating limits" in text(entries)
    assert any(word.endswith("2") for word, *_ in entries)
    assert any(word.endswith("3") for word, *_ in entries)
    raster = subprocess.check_output([
        "pdftoppm", "-r", "72", "-gray", "-f", "1", "-l", "1", "-singlefile",
        out / "index.pdf",
    ])
    header = re.match(rb"P5\s+(\d+)\s+(\d+)\s+255\s", raster)
    assert header
    width = int(header.group(1))
    pixels = memoryview(raster)[header.end():]
    # The leader's repeated glyphs share one logical character. Count their painted
    # dots in the whitespace between the title and page number.
    dark = [any(pixels[y * width + x] < 160 for y in range(85, 102)) for x in range(155, 300)]
    assert sum(before and not after for before, after in zip(dark, dark[1:])) >= 12

    continued = out / "continuation.html"
    source = (FIXTURES / "footnote.html").read_text()
    long_note = " ".join(f"part-{i:03}" for i in range(140))
    continued.write_text(source.replace("Rated for 24 V only.", long_note))
    pages = render(binary, continued, out / "continuation.pdf")
    assert len(pages) > 2 and "part-000" in text(pages[1])
    all_words = [word for page in pages for word, *_ in page]
    assert all(all_words.count(f"part-{i:03}") == 1 for i in range(140))

    # A late call forces a cut before the citation even though the call alone fits.
    late = out / "late-note.html"
    late.write_text(source.replace('<h1 class="new-page">Power</h1>', '<p>Fill line.</p>' * 4 + '<div style="height:3pt"></div>'))
    late_without_note = out / "late-without-note.html"
    late_without_note.write_text(late.read_text().replace('<span class="note">Rated for 24 V only.</span>', ''))
    control = render(binary, late_without_note, out / "late-without-note.pdf")
    assert "Use the included adapter" in text(control[0])
    pages = render(binary, late, out / "late-note.pdf")
    assert len(pages) == 2 and "Rated" not in text(pages[0])
    assert any(word == "Rated" and y > 170 for word, y, _ in pages[1])
    assert any("[1]" in word and y < 100 for word, y, _ in pages[1])

    for name in ("string-set", "footnote", "target-counter", "index"):
        native = out / f"{name}.json"
        native.write_bytes(subprocess.check_output([binary, "compile", FIXTURES / f"{name}.html"]))
        assert render(binary, native, out / f"{name}-native.pdf") == extract(out / f"{name}.pdf")

    table = out / "table-notes.html"
    note_rows = (5, 9, 15, 20)
    rows = []
    for index in range(1, 23):
        marker = f'<span class="note">Detail-{index}</span>' if index in note_rows else ""
        rows.append(f"<tr><td>Part-{index}{marker}</td><td>4</td></tr>")
    table.write_text("""<!doctype html><meta charset="utf-8"><style>
@page { size: 360pt 230pt; margin: 25pt; }
body { margin: 0; font: 10pt sans-serif; }
table { width: 100%; border-collapse: collapse; }
td, th { padding: 6pt; border-bottom: 1px solid #ddd; }
.note { float: footnote; }
</style><table><thead><tr><th>Part</th><th>Count</th></tr></thead><tbody>"""
                     + "".join(rows) + "</tbody></table>")
    table_pages = render(binary, table, out / "table-notes.pdf")
    assert len(table_pages) > 1
    assert all("Part Count" in text(page) for page in table_pages)
    for marker, row in enumerate(note_rows, 1):
        matches = [page for page in table_pages if f"Detail-{row}" in text(page)]
        assert len(matches) == 1 and f"Part-{row}[{marker}]" in text(matches[0])

    tagged = json.loads((out / "footnote.json").read_text())
    tagged["layout"]["properties"].update(
        conformance=["pdf-ua-2", "pdf-a-4"], created="2026-12-08T17:00:00Z",
    )
    pdf_ua2 = out / "footnote-ua2.json"
    pdf_ua2.write_text(json.dumps(tagged))
    pages = render(binary, pdf_ua2, out / "footnote-ua2.pdf")
    assert any(word == "Rated" and top > 170 for word, top, _ in pages[1])

    for name in ("endnotes", "figure-table-index"):
        tagged = json.loads(subprocess.check_output([binary, "compile", FIXTURES / f"{name}.html"]))
        tagged["layout"]["properties"].update(
            conformance=["pdf-ua-2", "pdf-a-4"], created="2026-12-08T17:00:00Z",
        )
        source = out / f"{name}-ua2.json"
        source.write_text(json.dumps(tagged))
        assert len(render(binary, source, out / f"{name}-ua2.pdf")) >= 2

    # VIII wraps this citation and moves the destination to IX. IX fits and moves it back.
    cycle = subprocess.run(
        [binary, "check", FIXTURES / "page-reference-cycle.html", "--json"],
        text=True, capture_output=True, timeout=10,
    )
    assert cycle.returncode and "pagination cycle" in (cycle.stdout + cycle.stderr), cycle

    repeated = out / "repeated-destination.html"
    repeated.write_text((FIXTURES / "target-counter-extra-page.html").read_text()
                        .replace('class="new-page">Safety', 'class="new-page" id="specs">Safety'))
    result = subprocess.run([binary, "check", repeated, "--json"], text=True, capture_output=True)
    assert "duplicate_generated_destination" in (result.stdout + result.stderr), result

    missing = out / "missing.html"
    missing.write_text((FIXTURES / "target-counter.html").read_text().replace('id="specs"', 'id="other"'))
    result = subprocess.run([binary, "check", missing, "--json"], text=True, capture_output=True)
    assert result.returncode and "no rendered destination" in (result.stdout + result.stderr), result

    hidden = out / "hidden-destination.html"
    hidden.write_text((FIXTURES / "target-counter.html").read_text()
                      .replace('id="specs"', 'id="specs" style="visibility:hidden"'))
    result = subprocess.run([binary, "check", hidden, "--json"], text=True, capture_output=True)
    assert "hidden_generated_destination" in (result.stdout + result.stderr), result

    supported = (FIXTURES / "target-counter.html").read_text()
    unsupported = out / "unsupported.html"
    unsupported.write_text(supported.replace("attr(href), page", "attr(href), page, invalid-format"))
    result = subprocess.run([binary, "check", unsupported, "--json"], text=True, capture_output=True)
    assert "unsupported_generated_content" in (result.stdout + result.stderr), result


def validate_profiles(image, out):
    names = ("footnote-ua2.pdf", "endnotes-ua2.pdf", "figure-table-index-ua2.pdf")
    with tempfile.TemporaryDirectory() as folder:
        fixtures = Path(folder)
        # The validator uses an unprivileged container user. Only stage the synthetic inputs.
        fixtures.chmod(0o755)
        for name in names:
            shutil.copyfile(out / name, fixtures / name)
            (fixtures / name).chmod(0o644)
        for profile in ("ua2", "4"):
            result = subprocess.run(
                ["docker", "run", "--rm", "--network", "none", "-v", f"{fixtures}:/pdf:ro",
                 image, "--flavour", profile, "--format", "text",
                 *(f"/pdf/{name}" for name in names)],
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=300,
            )
            print(result.stdout, end="")
            assert result.returncode == 0, result.stdout
            assert sum(line.startswith("PASS ") for line in result.stdout.splitlines()) == len(names), result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda value: Path(value).resolve())
    parser.add_argument("--out", type=Path)
    parser.add_argument("--verapdf", metavar="DOCKER_IMAGE", help="Validate PDF/UA-2 and PDF/A-4")
    args = parser.parse_args()

    def run(out):
        check(args.binary, out)
        if args.verapdf:
            validate_profiles(args.verapdf, out)

    if args.out:
        args.out.mkdir(parents=True, exist_ok=True)
        run(args.out)
    else:
        with tempfile.TemporaryDirectory() as folder:
            run(Path(folder))
    print("Paged-media PDF text, positions, controls and diagnostics passed.")


if __name__ == "__main__":
    main()
