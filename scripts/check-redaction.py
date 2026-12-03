#!/usr/bin/env python3
"""Independently verify local redaction with structural inspection and OCR."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import xml.etree.ElementTree as ET

from pypdf import PdfReader, PdfWriter
from pypdf.annotations import Text
from pypdf.generic import ArrayObject, DecodedStreamObject, DictionaryObject, NameObject, TextStringObject


SECRET = "SECRET-8492"
VISIBLE = "Visible adjacent note"
META = "PRIVATE-METADATA-763"
ATTACHMENT = "PRIVATE-ATTACHMENT-541"
ANNOTATION = "PRIVATE-ANNOTATION-213"
HIDDEN = "PRIVATE-LAYER-992"
OBSOLETE = "OBSOLETE-REVISION-356"
MARKERS = (SECRET, META, ATTACHMENT, ANNOTATION, HIDDEN, OBSOLETE)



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


def verify_output(qpdf, tesseract, target, rotation):
    text = ocr(target, tesseract, rotation)
    assert SECRET not in text and HIDDEN not in text and VISIBLE in text, (target, text)
    assert not run("pdftotext", target, "-").strip()
    run(qpdf, "--check", target)

    pdf = PdfReader(target, strict=True)
    assert len(pdf.pages) == 1 and not pdf.metadata
    assert not pdf.attachments and "/Annots" not in pdf.pages[0]
    assert set(pdf.root_object) == {"/Type", "/Pages"}
    assert not pdf.pages[0]["/Resources"].get("/Font")
    operations = [operator for _, operator in pdf.pages[0].get_contents().operations]
    assert operations == [b"q", b"cm", b"Do", b"Q"]
    graph = json.loads(run(qpdf, "--json", "--json-stream-data=none", target))["qpdf"][1]
    for marker in MARKERS:
        encoded = marker.encode()
        assert encoded not in target.read_bytes()
        assert marker not in json.dumps(graph)
        for object_id in pdf.xref.get(0, {}):
            if not object_id:
                continue
            obj = pdf.get_object(object_id)
            if hasattr(obj, "get_data"):
                assert encoded not in obj.get_data()
    assert target.read_bytes().count(b"%%EOF") == 1


def seed_hidden_layer(writer):
    layer = writer._add_object(DictionaryObject({
        NameObject("/Type"): NameObject("/OCG"),
        NameObject("/Name"): TextStringObject(HIDDEN),
    }))
    writer.root_object[NameObject("/OCProperties")] = DictionaryObject({
        NameObject("/OCGs"): ArrayObject([layer]),
        NameObject("/D"): DictionaryObject({NameObject("/OFF"): ArrayObject([layer])}),
    })
    page = writer.pages[0]
    page["/Resources"][NameObject("/Properties")] = DictionaryObject({NameObject("/Private"): layer})
    font = writer._add_object(DictionaryObject({
        NameObject("/Type"): NameObject("/Font"),
        NameObject("/Subtype"): NameObject("/Type1"),
        NameObject("/BaseFont"): NameObject("/Helvetica"),
    }))
    page["/Resources"]["/Font"][NameObject("/FixtureHidden")] = font
    hidden = DecodedStreamObject()
    hidden.set_data(b"/OC /Private BDC BT /FixtureHidden 26 Tf 60 340 Td (" +
                    HIDDEN.encode() + b") Tj ET EMC\n")
    contents = page.raw_get("/Contents")
    page[NameObject("/Contents")] = ArrayObject([contents, writer._add_object(hidden)])


def plan_workflow(binary, qpdf, tesseract, source, directory, rotation, signed, key):
    keyed = ("--plan-key-file", key)
    selected = directory / f"selectors-{rotation}.json"
    plan = directory / f"plan-{rotation}.json"
    preview = directory / f"preview-{rotation}.pdf"
    target = directory / f"applied-{rotation}.pdf"
    selector = {"type": "text", "text": SECRET} if rotation == 0 else {
        "type": "regex", "pattern": r"SECRET-[0-9]{4}",
    }
    selected.write_text(json.dumps({"version": 1, "selectors": [selector]}))
    run(binary, "redact", "plan", source, selected, plan, *keyed)
    details = json.loads(plan.read_bytes())["details"]
    assert len(details["regions"]) == 1 and not details["unmatchedSelectors"]
    assert all(marker.encode() not in plan.read_bytes() for marker in MARKERS)

    # A plan is accepted only with the key that issued it: not with another file, nor with the
    # per-user key used without --plan-key-file (kept here in a scratch HOME).
    other = directory / f"other-{rotation}.key"
    other.write_bytes(os.urandom(32))
    refused = directory / f"refused-{rotation}.pdf"
    scratch = {**os.environ, "HOME": str(directory / "home")}
    scratch.pop("XDG_CONFIG_HOME", None)
    for extra in ((), ("--plan-key-file", other)):
        failed = subprocess.run([binary, "redact", "apply", source, plan, refused, *extra],
                                capture_output=True, env=scratch)
        assert failed.returncode and b"another plan key" in failed.stderr, failed.stderr
        assert not refused.exists()

    run(binary, "redact", "preview", source, plan, preview, *keyed)
    assert run("pdftotext", preview, "-").strip() == b"REDACTION PREVIEW"
    run(binary, "redact", "apply", source, plan, target, *keyed)
    verify_output(qpdf, tesseract, target, rotation)
    for file in (plan, preview, target):
        assert file.stat().st_mode & 0o077 == 0

    changed = directory / f"changed-{rotation}.pdf"
    changed.write_bytes(source.read_bytes() + b"\n")
    unmatched = directory / f"unmatched-plan-{rotation}.json"
    selected.write_text(json.dumps({"version": 1, "selectors": [{"type": "text", "text": "ABSENT-MARKER"}]}))
    run(binary, "redact", "plan", source, selected, unmatched, *keyed)
    assert json.loads(unmatched.read_bytes())["details"]["unmatchedSelectors"] == [1]

    blocked = directory / f"blocked-{rotation}.json"
    failed = subprocess.run([binary, "redact", "plan", signed, selected, blocked, *keyed],
                            capture_output=True)
    assert failed.returncode and b"requires an unsigned PDF" in failed.stderr and not blocked.exists()

    batch = directory / f"batch-{rotation}.json"
    copied = directory / f"batch-output-{rotation}.pdf"
    batch.write_text(json.dumps({"version": 1, "jobs": [
        {"input": source.name, "plan": plan.name, "output": copied.name},
        {"input": changed.name, "plan": plan.name, "output": f"unapproved-{rotation}.pdf"},
        {"input": source.name, "plan": plan.name, "output": copied.name},
        {"input": source.name, "plan": unmatched.name, "output": f"missing-{rotation}.pdf"},
        {"input": f"../{directory.name}/{source.name}", "plan": plan.name,
         "output": f"outside-{rotation}.pdf"},
        {"input": str(source), "plan": plan.name, "output": f"absolute-{rotation}.pdf"},
        {"input": source.name, "plan": plan.name, "output": f"../escaped-{rotation}.pdf"},
    ]}))
    completed = subprocess.run([binary, "redact", "batch", batch, *keyed], capture_output=True)
    assert completed.returncode == 1
    assert json.loads(completed.stdout)["jobs"] == [
        {"job": 1}, {"job": 2, "error": "redaction_refused"},
        {"job": 3, "error": "output_error"}, {"job": 4, "error": "redaction_refused"},
        {"job": 5, "error": "invalid_path"}, {"job": 6, "error": "invalid_path"},
        {"job": 7, "error": "invalid_path"},
    ]
    for name in ("unapproved", "missing", "outside", "absolute"):
        assert not (directory / f"{name}-{rotation}.pdf").exists()
    assert not (directory.parent / f"escaped-{rotation}.pdf").exists()
    assert copied.read_bytes() == target.read_bytes()
    assert not list(directory.glob(".pressjet-redaction-*.tmp"))


def verify(binary, qpdf, tesseract, source, target, region, rotation):
    text = ocr(source, tesseract, rotation)
    assert SECRET in text and VISIBLE in text and HIDDEN not in text, (source, text)
    region.write_text(json.dumps([rectangle(source)]))
    run(binary, "redact", source, region, target)
    verify_output(qpdf, tesseract, target, rotation)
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
    parser.add_argument("--qpdf", default="qpdf")
    args = parser.parse_args()
    binary = args.binary.resolve()
    signed = Path(__file__).resolve().parents[1] / "web/blog/samples/signed-invoice.pdf"

    with tempfile.TemporaryDirectory(prefix="pressjet-redaction-") as folder:
        directory = Path(folder)
        key = directory / "plan.key"
        key.write_bytes(os.urandom(32))
        key.chmod(0o600)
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
            seed_hidden_layer(writer)
            writer.add_metadata({"/Subject": OBSOLETE})
            writer.write(seed)
            writer = PdfWriter(seed, incremental=True)
            writer.add_metadata({"/Subject": META})
            source = directory / f"source-{rotation}.pdf"
            writer.write(source)
            assert source.read_bytes().startswith(seed.read_bytes())
            writer = PdfWriter(clone_from=seed)
            writer.root_object["/OCProperties"]["/D"][NameObject("/OFF")] = ArrayObject()
            shown = directory / f"layer-visible-{rotation}.pdf"
            writer.write(shown)
            assert HIDDEN in ocr(shown, args.tesseract, rotation)
            verify(binary, args.qpdf, args.tesseract, source, directory / f"redacted-{rotation}.pdf",
                   directory / "region.json", rotation)
            plan_workflow(binary, args.qpdf, args.tesseract, source, directory, rotation, signed, key)
            print(f"OCR, PDF structure and CLI workflows passed for the {rotation}° source with an incremental update")


if __name__ == "__main__":
    main()
