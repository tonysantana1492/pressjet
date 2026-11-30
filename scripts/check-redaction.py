#!/usr/bin/env python3
"""Independently verify local redaction with structural inspection and OCR."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import xml.etree.ElementTree as ET

from pypdf import PdfReader, PdfWriter
from pypdf.annotations import Text


SECRET = "SECRET-8492"
VISIBLE = "Visible adjacent note"
META = "PRIVATE-METADATA-763"
ATTACHMENT = "PRIVATE-ATTACHMENT-541"
ANNOTATION = "PRIVATE-ANNOTATION-213"


def run(*command):
    return subprocess.check_output(command)


def ocr(pdf, tesseract, rotation):
    image = pdf.with_suffix(".ppm")
    run("pdftoppm", "-singlefile", "-r", "180", pdf, image.with_suffix(""))
    if rotation:
        # The test rotates the page clockwise. Return its raster to upright for OCR.
        header, size, depth, raw = image.read_bytes().split(b"\n", 3)
        width, height = map(int, size.split())
        assert header == b"P6" and depth == b"255" and len(raw) == width * height * 3
        upright = bytearray(len(raw))
        for column in range(width):
            for row in range(height):
                before = (row * width + column) * 3
                after = ((width - 1 - column) * height + row) * 3
                upright[after:after + 3] = raw[before:before + 3]
        image.write_bytes(f"P6\n{height} {width}\n255\n".encode() + upright)
    return run(tesseract, image, "stdout", "--psm", "11").decode().strip()


def rectangle(pdf):
    word = next(item for item in ET.fromstring(run("pdftotext", "-bbox", "-cropbox", pdf, "-"))
                .iter("{http://www.w3.org/1999/xhtml}word") if item.text == SECRET)
    x1, y1, x2, y2 = (float(word.get(key)) for key in ("xMin", "yMin", "xMax", "yMax"))
    return {"page": 1, "x": x1 - 3, "y": y1 - 3, "width": x2 - x1 + 6, "height": y2 - y1 + 6}


def verify(binary, tesseract, source, target, region, rotation):
    text = ocr(source, tesseract, rotation)
    assert SECRET in text and VISIBLE in text, (source, text)
    region.write_text(json.dumps([rectangle(source)]))
    run(binary, "redact", source, region, target)
    text = ocr(target, tesseract, rotation)
    assert SECRET not in text and VISIBLE in text, (target, text)
    assert not run("pdftotext", target, "-").strip()

    pdf = PdfReader(target)
    assert len(pdf.pages) == 1 and not pdf.metadata
    assert not pdf.attachments and "/Annots" not in pdf.pages[0]
    operations = [operator for _, operator in pdf.pages[0].get_contents().operations]
    assert operations == [b"q", b"cm", b"Do", b"Q"]
    assert all(marker.encode() not in target.read_bytes() for marker in (SECRET, META, ATTACHMENT, ANNOTATION))
    before = target.read_bytes()
    region.write_text('[{"page":2,"x":1,"y":1,"width":1,"height":1}]')
    missing = target.with_name("invalid.pdf")
    for output in (target, missing):
        failed = subprocess.run([binary, "redact", source, region, output], capture_output=True)
        assert failed.returncode != 0
    assert target.read_bytes() == before and not missing.exists()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--tesseract", default="tesseract")
    args = parser.parse_args()
    binary = args.binary.resolve()

    with tempfile.TemporaryDirectory(prefix="pressjet-redaction-") as folder:
        directory = Path(folder)
        layout = directory / "source.json"
        plain = directory / "plain.pdf"
        layout.write_text(json.dumps({
            "type": "document", "properties": {"title": META}, "children": [{
                "type": "page", "properties": {"style": {"padding": 32}}, "children": [
                    {"type": "text", "properties": {"style": {"fontSize": 22}}, "children": [value]}
                    for value in (SECRET, VISIBLE)
                ],
            }],
        }))
        run(binary, "render", layout, "-o", plain, "--quiet")
        for rotation in (0, 90):
            seed = directory / f"seed-{rotation}.pdf"
            writer = PdfWriter(clone_from=plain)
            writer.pages[0].rotate(rotation)
            if rotation:
                writer.pages[0].cropbox.lower_left = (8, 9)
                writer.pages[0].cropbox.upper_right = (604, 783)
            writer.add_attachment("original.txt", ATTACHMENT.encode())
            writer.add_annotation(0, Text(rect=(400, 400, 420, 420), text=ANNOTATION))
            writer.write(seed)
            writer = PdfWriter(seed, incremental=True)
            writer.add_metadata({"/Subject": META})
            source = directory / f"source-{rotation}.pdf"
            writer.write(source)
            assert source.read_bytes().startswith(seed.read_bytes())
            verify(binary, args.tesseract, source, directory / f"redacted-{rotation}.pdf", directory / "region.json", rotation)
            print(f"OCR and structure passed for the {rotation}° source with an incremental update")


if __name__ == "__main__":
    main()
