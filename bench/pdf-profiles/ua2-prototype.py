#!/usr/bin/env python3
"""Transform the one-page PDF/UA-1 test fixture for a PDF/UA-2 writer experiment."""
import argparse
from pathlib import Path

from pypdf import PdfWriter
from pypdf.generic import ArrayObject, DecodedStreamObject, DictionaryObject, NameObject, TextStringObject


def tag_in_namespace(element, namespace):
    element = element.get_object()
    if isinstance(element, ArrayObject):
        for item in element:
            tag_in_namespace(item, namespace)
    elif isinstance(element, DictionaryObject) and "/S" in element:
        if element["/S"] not in {"/Document", "/H1", "/P"}:
            raise ValueError(f"Unexpected role in the one-page fixture: {element['/S']}")
        element[NameObject("/NS")] = namespace
        if "/K" in element:
            tag_in_namespace(element["/K"], namespace)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--page-destination", action="store_true", help="Retain the invalid outline destination")
    args = parser.parse_args()

    writer = PdfWriter(clone_from=args.source)
    catalog = writer.root_object
    root = catalog["/StructTreeRoot"]
    heading = root["/K"][0].get_object()["/K"][0]
    item = catalog["/Outlines"]["/First"]
    if len(writer.pages) != 1 or heading.get_object()["/S"] != "/H1" or "/Next" in item:
        parser.error("Use the one-page heading and paragraph fixture from this directory")

    writer.pdf_header = "%PDF-2.0"
    namespace = writer._add_object(DictionaryObject({
        NameObject("/Type"): NameObject("/Namespace"),
        NameObject("/NS"): TextStringObject("http://iso.org/pdf2/ssn"),
    }))
    root[NameObject("/Namespaces")] = ArrayObject([namespace])
    tag_in_namespace(root["/K"], namespace)
    root.pop("/RoleMap", None)
    if not args.page_destination:
        # The bookmark targets the heading's structure element rather than a page object.
        item[NameObject("/Dest")] = ArrayObject([heading, *item["/Dest"][1:]])

    metadata = catalog["/Metadata"].get_data()
    if b"<pdfuaid:part>1</pdfuaid:part>" not in metadata:
        parser.error("The source needs the fixture's PDF/UA-1 metadata")
    metadata = metadata.replace(b"<pdfuaid:part>1</pdfuaid:part>",
                               b"<pdfuaid:part>2</pdfuaid:part><pdfuaid:rev>2024</pdfuaid:rev>")
    metadata = metadata.replace(b"<pdf:PDFVersion>1.7</pdf:PDFVersion>", b"<pdf:PDFVersion>2.0</pdf:PDFVersion>")
    stream = DecodedStreamObject()
    stream.set_data(metadata)
    stream[NameObject("/Type")] = NameObject("/Metadata")
    stream[NameObject("/Subtype")] = NameObject("/XML")
    catalog[NameObject("/Metadata")] = writer._add_object(stream)
    writer.write(args.output)


if __name__ == "__main__":
    main()
