#!/usr/bin/env python3
"""Check clickable page and structure destinations in the generated PDF fixtures."""
import argparse
import ctypes
from contextlib import closing
from pathlib import Path

import pymupdf
from pypdf import PdfReader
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


if __name__ == "__main__":
    main()
