"""Compares lease PDFs with a reference rendering of the same lease, with poppler only.

    python3 bench/leases/compare.py <reference.pdf> <candidate.pdf> [...]

Every candidate is compared with the first file, which is normally Gotenberg's rendering of the
print HTML. Nothing here uses Pressjet. Printed as one JSON line per candidate:

| Field | Meaning |
| --- | --- |
| `pages` | the candidate's page count, and the reference's |
| `same_text` | the body text matches word for word, ignoring whitespace, list markers, footers, repeated table headers and hidden signature markers |
| `page_starts` | pages that begin with the same three words as the reference's page of that number |
| `footers` | pages whose footer has the lease id and the right "Page X of Y" |
| `stranded_headings` | numbered headings that end a page that is not the last |
| `justified` | the share of long lines (more than 8 words, not the last of a paragraph) that reach the right margin |
| `markers` | signature places found: hidden `[[sig:…]]` text markers, or named destinations (`id`) |
"""

import json
import re
import subprocess
import sys

FOOTER = re.compile(r"[A-Z]{2}-\d{4}-\d{4}\s*·\s*Initials\s*_+")
NUMBER = re.compile(r"Page\s+(\d+)\s+of\s+(\d+)")
HEADING = re.compile(r"^(\d+\.\s+\S.*|Rent schedule|Signatures)$")
HEADERS = ["Month Due Amount", "Item Estimated repair cost"]
LINE = re.compile(r'<line xMin="([\d.]+)" yMin="([\d.]+)" xMax="([\d.]+)" yMax="([\d.]+)">(.*?)</line>', re.S)
WORD = re.compile(r"<word[^>]*>(.*?)</word>")
PAGE = re.compile(r"<page[^>]*>(.*?)</page>", re.S)


def lines(pdf):
    """Every page as a list of (left, top, right, text) lines, top to bottom."""
    xml = subprocess.run(["pdftotext", "-bbox-layout", pdf, "-"], capture_output=True, text=True, check=True).stdout
    pages = []

    for body in PAGE.findall(xml):
        found = []

        for left, top, right, _, words in LINE.findall(body):
            text = " ".join(WORD.findall(words)).replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
            found.append((float(left), float(top), float(right), text))

        pages.append(sorted(found, key=lambda line: (round(line[1], 1), line[0])))

    return pages


def body(page):
    return [line for line in page if not FOOTER.search(line[3]) and not NUMBER.search(line[3])]


def words(pages):
    text = " ".join(line[3] for page in pages for line in body(page))

    for header in HEADERS:
        text = text.replace(header, " ")

    # Hidden signature markers are placement aids, not lease text.
    text = re.sub(r"\[\[[a-z]+:[a-z0-9]+\]\]", " ", text)

    return "".join(text.replace("•", " ").split())


def start(page):
    found = [line[3] for line in body(page) if not line[3].startswith("[[")]
    # A list marker is drawn as text by some renderers and not by others.
    words = [word for word in " ".join(found).split() if word not in ("•", "◦", "▪")]

    return " ".join(words[:3])


def justified(pages):
    reached = total = 0

    for page in pages:
        lines_ = body(page)
        right = max((line[2] for line in lines_), default=0)

        for index, line in enumerate(lines_[:-1]):
            following = lines_[index + 1]
            continues = following[1] - line[1] < 16 and abs(following[0] - line[0]) < 2

            if len(line[3].split()) > 8 and continues:
                total += 1
                reached += right - line[2] < 1.5

    return round(reached / total, 3) if total else None


def signature_pages(pages, pdf):
    """Named signature targets, including their page and any duplicate occurrences."""
    markers = sorted((number, name) for number, page in enumerate(pages, 1)
                     for *_, text in page for name in re.findall(r"\[\[((?:sig|dmg):[a-z0-9]+)\]\]", text))
    if markers:
        return markers
    listed = subprocess.check_output(["pdfinfo", "-dests", pdf], text=True)
    return sorted((int(page), name) for page, name in
                  re.findall(r'^\s*(\d+)\s+.*"((?:sig|dmg):[^"]+)"$', listed, re.M))


def compare(reference, candidate):
    ref, got = lines(reference), lines(candidate)
    total = len(got)
    footers = sum(
        1 for number, page in enumerate(got, 1)
        if any(FOOTER.search(line[3]) for line in page)
        and any((m := NUMBER.search(line[3])) and m.groups() == (str(number), str(total)) for line in page)
    )
    stranded = sum(
        1 for page in got[:-1] if (b := [line for line in body(page) if not line[3].startswith("[[")])
        and HEADING.match(b[-1][3].strip())
    )

    markers = signature_pages(got, candidate)
    return {
        "file": candidate,
        "pages": [total, len(ref)],
        "same_text": words(ref) == words(got),
        "page_starts": [sum(start(a) == start(b) for a, b in zip(ref, got)), len(ref)],
        "footers": [footers, total],
        "stranded_headings": stranded,
        "justified": [justified(got), justified(ref)],
        "markers": len(markers),
        "same_signature_pages": markers == signature_pages(ref, reference),
    }


def main():
    reference, *candidates = sys.argv[1:]

    for candidate in candidates:
        print(json.dumps(compare(reference, candidate), ensure_ascii=False))


if __name__ == "__main__":
    main()
