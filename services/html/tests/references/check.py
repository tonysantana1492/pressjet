"""Check invoice rows and report the position of the total on each rendered first page."""

import re
import subprocess
import sys
from collections import Counter
from pathlib import Path
from xml.etree import ElementTree

ANVIL_ROWS = (
    "2 Blue large widgets $15.00 $30.00",
    "4 Green medium widgets $10.00 $40.00",
    "5 Red small widgets with logo $7.00 $35.00",
)
SPARKSUITE_ROWS = (
    "Website design $300.00",
    "Hosting (3 months) $75.00",
    "Domain name (1 year) $10.00",
)


def check(path, rows, total):
    text = subprocess.check_output(["pdftotext", "-layout", str(path), "-"], text=True)
    lines = [" ".join(line.split()) for line in text.splitlines()]
    monetary_lines = [line for line in lines if re.search(r"\$[0-9]", line)]
    if monetary_lines[:-1] != list(rows) or monetary_lines[-1].split()[-1:] != [total]:
        raise ValueError(f"{path.name}: unexpected items, amounts or total")
    xml = subprocess.check_output(["pdftotext", "-bbox", str(path), "-"])
    pages = ElementTree.fromstring(xml).findall(".//{*}page")
    if len(pages) != 1:
        raise ValueError(f"{path.name}: expected one page")
    words = [w for w in pages[0].iterfind(".//{*}word") if w.text == total]
    if len(words) != 1:
        raise ValueError(f"{path.name}: expected one total")
    right = float(words[0].get("xMax"))
    top = float(words[0].get("yMin"))
    print(
        f"{path.name}: items and total verified; total right edge {right:.1f} pt, top {top:.1f} pt"
    )
    return right, top


def words(path):
    data = subprocess.check_output(["pdftotext", "-bbox", str(path), "-"])
    return ElementTree.fromstring(data).findall(".//{*}word")


def compare(reference, native, rows, total):
    check(native, rows, total)
    expected, actual = words(reference), words(native)
    if Counter(w.text for w in expected) != Counter(w.text for w in actual):
        raise ValueError(f"{native.name}: missing, repeated or changed words")
    # Right-aligned financial columns should stay within 3 pt horizontally and one
    # normal text line vertically. Compare every amount, not just the grand total.
    for source in expected:
        if not source.text.startswith("$"):
            continue
        matches = [w for w in actual if w.text == source.text]
        if len(matches) != 1:
            raise ValueError(f"{native.name}: ambiguous financial anchor")
        dx, dy = (float(matches[0].get(k)) - float(source.get(k)) for k in ("xMax", "yMin"))
        if abs(dx) > 3 or abs(dy) > 12:
            raise ValueError(f"{native.name}: {source.text} shifted by {dx:.1f}, {dy:.1f} pt")
        if source.text == total:
            print(f"{native.name}: total moved {dx:+.1f} pt horizontally, {dy:+.1f} pt vertically")


def make_long():
    source = (Path(__file__).parent / "anvil/invoice.html").read_text()
    start = source.index("<tbody>", source.index('class="heading-quantity"'))
    end = source.index("</tbody>", start)
    rows = "".join(
        f"<tr><td>1</td><td>Item-{i} {'descriptive text ' * 22}</td>"
        '<td class="right">$1.00</td><td class="bold">$1.00</td></tr>'
        for i in range(10)
    )
    return (source[:start] + "<tbody>" + rows + source[end:]).replace("$105.00", "$10.00")


def check_continuation(path):
    raw = subprocess.check_output(["pdftotext", "-layout", str(path), "-"], text=True)
    pages = raw.rstrip("\f\n").split("\f")
    if len(pages) < 2 or re.findall(r"Item-\d+", raw) != [f"Item-{i}" for i in range(10)]:
        raise ValueError("incorrect pagination or line item order")
    if raw.split().count("descriptive") != 220 or raw.split().count("text") != 220:
        raise ValueError("wrapped descriptions lost content")
    for number, page in enumerate(pages, 1):
        count = page.count("Item-")
        if page.count("SUBTOTAL") != int(count > 0) or page.count("$1.00") != count * 2:
            raise ValueError("missing table header, detached amount or duplicate header")
        if page.count(f"Page {number} of {len(pages)}") != 1:
            raise ValueError("incorrect page footer")
    if raw.count("$10.00") != 1 or "$10.00" not in pages[-1]:
        raise ValueError("total must occur once on the final page")
    print(
        f"{path.name}: 10 rows, all descriptions, amounts, headers and footers on {len(pages)} pages"
    )


if __name__ == "__main__":
    if sys.argv[1:] == ["--make-long"]:
        print(make_long())
        sys.exit(0)
    directory = Path(sys.argv[1])
    for family, rows, total in (
        ("sparksuite", SPARKSUITE_ROWS, "$385.00"),
        ("anvil", ANVIL_ROWS, "$105.00"),
    ):
        check(directory / f"{family}.pdf", rows, total)
        compare(directory / f"{family}.pdf", directory / f"{family}-native.pdf", rows, total)
        compare(directory / f"{family}.pdf", directory / f"{family}-common.pdf", rows, total)
    check_continuation(directory / "long-common.pdf")
    check(directory / "items.pdf", ANVIL_ROWS, "$105.00")
    check_continuation(directory / "long.pdf")
