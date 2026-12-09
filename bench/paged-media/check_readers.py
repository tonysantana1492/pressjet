#!/usr/bin/env python3
"""Check clickable page and structure destinations in the generated PDF fixtures."""
import argparse
import ctypes
from contextlib import closing
from pathlib import Path

import pymupdf
from pypdf import PdfReader
from pypdf.generic import ArrayObject, DictionaryObject
from pypdfium2 import PdfDocument, raw


def pdfium_pages(path):
    with PdfDocument(path) as document:
        result = []
        for index in range(len(document)):
            with closing(document[index]) as page:
                start = ctypes.c_int()
                link = raw.FPDF_LINK()
                targets = []
                while raw.FPDFLink_Enumerate(page.raw, ctypes.byref(start), ctypes.byref(link)):
                    action = raw.FPDFLink_GetAction(link)
                    destination = (raw.FPDFAction_GetDest(document.raw, action) if action
                                   else raw.FPDFLink_GetDest(document.raw, link))
                    assert destination, (path, index)
                    targets.append(raw.FPDFDest_GetDestPageIndex(document.raw, destination))
                result.append(set(targets))
        return result


def verify(path, page_targets, structure_targets):
    with pymupdf.open(path) as document:
        links = [page.get_links() for page in document]
        assert [{link["page"] for link in page} for page in links] == page_targets, path
        assert all(link["kind"] == pymupdf.LINK_GOTO for page in links for link in page), path
    assert pdfium_pages(path) == page_targets, path

    if structure_targets is not None:
        reader = PdfReader(path)
        roles = []
        for page in reader.pages:
            targets = set()
            for annotation in page.get("/Annots", []):
                action = annotation.get_object()["/A"]
                assert action["/S"] == "/GoTo" and action["/D"] and action["/SD"], path
                target = action["/SD"][0].get_object()
                role = target["/S"]
                note_type = target["/A"]["/NoteType"] if role == "/FENote" else None
                targets.add((role, note_type))
            roles.append(targets)
        assert roles == structure_targets, (path, roles)
    print(f"{path.name}: MuPDF and PDFium resolved all links")


def tagged_roles(item):
    item = item.get_object()
    if isinstance(item, ArrayObject):
        for child in item:
            yield from tagged_roles(child)
    elif isinstance(item, DictionaryObject):
        if "/S" in item:
            yield str(item["/S"]), str(item.get("/ID", ""))
        if "/K" in item:
            yield from tagged_roles(item["/K"])


def verify_note_order(path):
    reader = PdfReader(path)
    tree = reader.trailer["/Root"]["/StructTreeRoot"]
    roles = list(tagged_roles(tree["/K"]))
    for index, (role, identifier) in enumerate(roles):
        if role == "/FENote":
            prefix, _, endnote = identifier.rsplit("-", 2)
            assert ("/Link", f"{prefix}-1-{endnote}") in roles[:index], path


def verify_note_styles(path):
    with pymupdf.open(path) as document:
        page = document[0]
        assert any(link.get("uri") == "https://example.org/manual" for link in page.get_links())
        spans = {span["text"]: span["font"] for block in page.get_text("dict")["blocks"]
                 for line in block.get("lines", []) for span in line["spans"]}
        assert "Bold" in spans["Safety alert"] and "Italic" in spans["Revision note"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pdfs", type=Path, help="Output directory of check.py")
    args = parser.parse_args()
    cases = {
        "footnote": ([set(), {1}], [set(), {("/FENote", "/Footnote"), ("/Link", None)}]),
        "endnotes": ([{0, 1}, {0}], [{("/FENote", "/Footnote"), ("/FENote", "/Endnote"),
                                      ("/Link", None)}, {("/Link", None)}]),
        "figure-table-index": ([{1, 2}, set(), set()], [{("/Caption", None)}, set(), set()]),
    }
    for name, (pages, roles) in cases.items():
        verify(args.pdfs / f"{name}.pdf", pages, None)
        verify(args.pdfs / f"{name}-ua2.pdf", pages, roles)
    verify_note_order(args.pdfs / "footnote-ua2.pdf")
    verify_note_order(args.pdfs / "endnotes-ua2.pdf")
    verify_note_styles(args.pdfs / "formatted-notes.pdf")
    print("Note calls precede their bodies in reading order. Inline styles and the note link survive.")


if __name__ == "__main__":
    main()
