#!/usr/bin/env python3
"""Local pilots for reviewable OCR and measured lossless PDF optimization."""

import argparse
import base64
import csv
import hashlib
import io
import json
import math
import os
import re
import subprocess
import tempfile
import time
from pathlib import Path

import pymupdf
from pypdf import PdfReader
from pypdf.errors import PdfReadError
from pypdf.generic import IndirectObject

MAX_BYTES = 32 * 1024 * 1024
MAX_PAGES = 40
MAX_PIXELS = 48_000_000
OCR_DPI = 200
REVIEW_DPI = 144
FONT_PATH = Path(__file__).resolve().parents[2] / "crates/pressjet-engine/fonts/Archivo_400Regular.ttf"
REPORT_TEMPLATE = Path(__file__).with_name("ocr-review.html")
WORK_TIMEOUT = 60


def digest(data):
    return hashlib.sha256(data).hexdigest()


def load_bytes(path, limit=MAX_BYTES):
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"{path.name} exceeds the pilot size limit.")
    return data


def publish(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, prefix=".pressjet-", delete=False) as stream:
        temporary = Path(stream.name)
        try:
            stream.write(data)
            stream.flush()
            os.link(temporary, path)
        finally:
            temporary.unlink(missing_ok=True)


def external(arguments, data=None, timeout=WORK_TIMEOUT):
    run = subprocess.run(arguments, input=data, capture_output=True, timeout=timeout, check=False)
    if run.returncode:
        detail = run.stderr.decode("utf-8", "replace").strip().splitlines()
        raise ValueError(detail[-1] if detail else f"{arguments[0]} failed.")
    return run.stdout


def require_unsigned(data):
    if not data.startswith(b"%PDF-"):
        raise ValueError("Choose a PDF document.")
    reader = PdfReader(io.BytesIO(data), strict=True)
    if reader.is_encrypted:
        raise ValueError("Password-protected PDFs are outside the processing pilot.")
    if len(reader.pages) > MAX_PAGES:
        raise ValueError(f"The pilot accepts up to {MAX_PAGES} pages.")
    root = reader.trailer["/Root"]
    if "/Perms" in root or "/DSS" in root or "/Prev" in reader.trailer or b"/ByteRange" in data:
        raise ValueError("The source contains signature evidence or incremental revisions.")
    for field in (reader.get_fields() or {}).values():
        if field.get("/FT") == "/Sig":
            raise ValueError("The source has a signature field.")
    return reader


def pixel_budget(document, numbers, dpi):
    area = sum(
        math.ceil(document[number - 1].rect.width * dpi / 72)
        * math.ceil(document[number - 1].rect.height * dpi / 72)
        for number in numbers
    )
    if area > MAX_PIXELS:
        raise ValueError("The selected pages exceed the rendering budget.")


def page_numbers(value, maximum):
    if not value:
        return list(range(1, maximum + 1))
    selected = set()
    for part in value.split(","):
        match = re.fullmatch(r"\s*(\d+)(?:\s*-\s*(\d+))?\s*", part)
        if not match:
            raise ValueError("Use page numbers or ranges such as 1,3-5.")
        start, stop = (int(match[1]), int(match[2] or match[1]))
        if not 1 <= start <= stop <= maximum:
            raise ValueError("Page selection is outside the document.")
        selected.update(range(start, stop + 1))
    return sorted(selected)


def load_scan(data):
    reader = require_unsigned(data)
    root = reader.trailer["/Root"]
    if len(reader.pages) == 0:
        raise ValueError("The PDF has no pages.")
    if "/AcroForm" in root or "/StructTreeRoot" in root or "/OutputIntents" in root:
        raise ValueError("OCR pilot accepts scans without interactive forms, tags or output intents.")
    return pymupdf.open(stream=data, filetype="pdf")


def require_image_page(page):
    if page.get_text().strip() or not page.get_image_info():
        raise ValueError(f"Page {page.number + 1} must be a scan without selectable text.")


def read_words(tsv):
    words = []
    lines = {}
    rows = csv.DictReader(io.StringIO(tsv), delimiter="\t", quoting=csv.QUOTE_NONE)
    if not {"level", "text", "left", "top", "width", "height", "conf", "block_num", "par_num", "line_num"}.issubset(rows.fieldnames or []):
        raise ValueError("Tesseract did not return word positions.")
    for row in rows:
        if row["level"] != "5" or not row["text"].strip():
            continue
        line_key = tuple(row[key] for key in ("block_num", "par_num", "line_num"))
        line = lines.setdefault(line_key, len(lines))
        words.append({
            "text": row["text"],
            "line": line,
            "box": [int(row[key]) for key in ("left", "top", "width", "height")],
            "confidence": float(row["conf"]),
        })
    return words


def check_word(word, width, height):
    if not isinstance(word, dict):
        raise ValueError("Invalid reviewed word.")
    text = word.get("text")
    line = word.get("line")
    if type(line) is not int or not 0 <= line < 2000:
        raise ValueError("Invalid word reading order.")
    box = word.get("box")
    if not isinstance(text, str) or len(text) > 200 or any(c in text for c in "\r\n\t\0"):
        raise ValueError("Use up to 200 characters for each reviewed word.")
    if not isinstance(box, list) or len(box) != 4 or any(type(point) is not int for point in box):
        raise ValueError("Invalid word geometry.")
    x, y, w, h = box
    if not (0 <= x < x + w <= width and 0 <= y < y + h <= height):
        raise ValueError("A word is outside the source page.")


def prepare_ocr(args):
    source = load_bytes(args.input)
    started = time.monotonic()
    pages = []
    with load_scan(source) as document:
        selection = page_numbers(args.pages, len(document))
        pixel_budget(document, selection, OCR_DPI)
        for number in selection:
            page = document[number - 1]
            require_image_page(page)
            image = page.get_pixmap(dpi=OCR_DPI, colorspace=pymupdf.csGRAY)
            command = [args.tesseract, "stdin", "stdout", "-l", args.language]
            if args.tessdata:
                command.extend(("--tessdata-dir", str(args.tessdata)))
            tsv = external([*command, "-c", "tessedit_create_tsv=1"], image.tobytes("png"), timeout=30).decode()
            words = read_words(tsv)
            if len(words) > 2000:
                raise ValueError(f"Page {number} exceeds the word budget.")
            for word in words:
                check_word(word, image.width, image.height)
            pages.append({
                "page": number, "width": image.width, "height": image.height,
                "image": base64.b64encode(image.tobytes("jpeg", jpg_quality=78)).decode(),
                "words": words, "reviewed": False,
            })
            print(f"Page {number} · {len(words)} words", flush=True)
    bundle = {
        "version": 1, "kind": "pressjet-ocr-review", "sourceSha256": digest(source),
        "dpi": OCR_DPI, "language": args.language, "pages": pages,
    }
    data = json.dumps(bundle, ensure_ascii=False).replace("<", r"\u003c")
    report = REPORT_TEMPLATE.read_text(encoding="utf-8").replace("REVIEW_DATA_PLACEHOLDER", data)
    publish(args.review, report.encode())
    print(json.dumps({"pageCount": len(pages), "language": args.language,
                      "elapsedMs": round((time.monotonic() - started) * 1000), "sourceSha256": digest(source)}))


def word_lines(words):
    lines = {}
    for word in words:
        if word["text"].strip():
            lines.setdefault(word["line"], []).append(word)
    return lines.values()


def attach_text(page, words, font):
    ratio = 72 / OCR_DPI
    matrix = page.derotation_matrix
    for line in word_lines(words):
        text = " ".join(word["text"].strip() for word in line)
        boxes = [word["box"] for word in line]
        x = min(box[0] for box in boxes)
        y = min(box[1] for box in boxes)
        width_limit = max(box[0] + box[2] for box in boxes) - x
        height = max(box[1] + box[3] for box in boxes) - y
        if any(not font.has_glyph(ord(character)) for character in text):
            raise ValueError(f"A reviewed word on page {page.number + 1} contains unsupported characters.")
        width = max(font.text_length(text, fontsize=1), .01)
        size = min(height * ratio * .92, width_limit * ratio / width)
        baseline = pymupdf.Point(x * ratio, (y + height * .86) * ratio) * matrix
        inserted = page.insert_text(baseline, text, fontsize=size, fontname="PressJetOCR",
                                    fontfile=str(FONT_PATH), render_mode=3, rotate=page.rotation)
        if inserted < 1:
            raise ValueError(f"Could not place reviewed text on page {page.number + 1}.")


def apply_ocr(args):
    source = load_bytes(args.input)
    review = json.loads(load_bytes(args.review, 8 * 1024 * 1024))
    if not isinstance(review, dict) or (
        review.get("kind"), review.get("version"), review.get("sourceSha256"), review.get("dpi")
    ) != ("pressjet-ocr-review", 1, digest(source), OCR_DPI):
        raise ValueError("The review belongs to a different PDF or format.")
    selected = review.get("pages")
    if not isinstance(selected, list) or not selected or len(selected) > MAX_PAGES:
        raise ValueError("The OCR review must include pages.")
    seen = set()
    with load_scan(source) as document:
        before = render_hashes(document)
        font = pymupdf.Font(fontfile=str(FONT_PATH))
        for entry in selected:
            if not isinstance(entry, dict) or type(entry.get("page")) is not int or entry.get("reviewed") is not True:
                raise ValueError("Mark every selected page reviewed before exporting.")
            number = entry["page"]
            if not 1 <= number <= len(document) or number in seen:
                raise ValueError("The review contains an invalid or duplicate page.")
            seen.add(number)
            page = document[number - 1]
            require_image_page(page)
            width = math.ceil(page.rect.width * OCR_DPI / 72)
            height = math.ceil(page.rect.height * OCR_DPI / 72)
            words = entry.get("words")
            if not isinstance(words, list) or len(words) > 2000:
                raise ValueError("The reviewed page exceeds the word budget.")
            for word in words:
                check_word(word, width, height)
            attach_text(page, words, font)
        document.subset_fonts()
        result = document.tobytes(garbage=3, deflate=True)
    with pymupdf.open(stream=result, filetype="pdf") as document:
        if render_hashes(document) != before:
            raise ValueError("The text layer changed the visible pages.")
        for entry in selected:
            expected = " ".join(word["text"].strip() for line in word_lines(entry["words"]) for word in line)
            extracted = document[entry["page"] - 1].get_text()
            if " ".join(expected.split()) != " ".join(extracted.split()):
                raise ValueError(f"Some reviewed text was not recoverable on page {entry['page']}.")
    publish(args.output, result)
    print(json.dumps({"sourceSha256": digest(source), "pdfSha256": digest(result),
                      "pagesWithOcr": sorted(seen), "bytes": len(result), "pagePixelsIdentical": True}))


def render_hashes(document):
    pixel_budget(document, range(1, len(document) + 1), REVIEW_DPI)
    hashes = []
    for page in document:
        image = page.get_pixmap(dpi=REVIEW_DPI)
        hashes.append(digest(image.samples_mv))
    return hashes


def tag_fingerprint(reader):
    root = reader.trailer["/Root"].get("/StructTreeRoot")
    if root is None:
        return None
    page_ids = {page.indirect_reference.idnum: index for index, page in enumerate(reader.pages, 1)}
    seen = set()

    def walk(value, depth):
        if depth > 100:
            raise ValueError("The tag tree exceeds the review depth budget.")
        if isinstance(value, IndirectObject):
            if value.idnum in seen:
                raise ValueError("A tag tree cycle prevents verification.")
            seen.add(value.idnum)
            try:
                return walk(value.get_object(), depth + 1)
            finally:
                seen.remove(value.idnum)
        if isinstance(value, dict):
            keys = ("/S", "/Type", "/Alt", "/ActualText", "/T", "/Lang", "/MCID")
            label = {key: str(value[key]) for key in keys if key in value}
            if "/Pg" in value:
                page = value.raw_get("/Pg")
                label["page"] = page_ids.get(page.idnum) if isinstance(page, IndirectObject) else None
            if "/K" in value:
                label["children"] = walk(value.raw_get("/K"), depth + 1)
            return label
        if isinstance(value, list):
            return [walk(item, depth + 1) for item in value]
        return str(value)

    return walk(root, 0)


def properties(data):
    reader = require_unsigned(data)
    with pymupdf.open(stream=data, filetype="pdf") as document:
        pages = []
        for page in document:
            pages.append({
                "rotation": page.rotation, "mediaBox": list(page.mediabox), "cropBox": list(page.cropbox),
                "textSha256": digest(page.get_text().encode()), "label": page.get_label(),
                "fonts": sorted([list(font[1:]) for font in page.get_fonts()]),
                "images": [{key: item[key] for key in ("bbox", "width", "height", "bpc", "cs-name")}
                           for item in page.get_image_info()],
                "links": [{key: str(value) for key, value in link.items() if key not in {"xref", "id"}}
                          for link in page.get_links()],
            })
        root = reader.trailer["/Root"]
        tags = tag_fingerprint(reader)
        return {
            "pages": pages, "pixelSha256": render_hashes(document),
            "metadata": {key: value for key, value in document.metadata.items() if key != "format"},
            "outlines": document.get_toc(),
            "xmpSha256": digest(document.get_xml_metadata().encode()),
            "attachments": {name: digest(document.embfile_get(name)) for name in document.embfile_names()},
            "formFields": {name: {key: str(field[key]) for key in ("/FT", "/V", "/DV", "/Ff") if key in field}
                           for name, field in (reader.get_fields() or {}).items()},
            "tagTreeSha256": None if tags is None else digest(json.dumps(tags, sort_keys=True).encode()),
            "profileIntents": "/OutputIntents" in root,
        }


def inspect_properties(args):
    source = load_bytes(args.input)
    print(json.dumps({"bytes": len(source), "sha256": digest(source), **properties(source)},
                     ensure_ascii=False, indent=2))


def optimize(args):
    source = load_bytes(args.input)
    before = properties(source)
    if before["profileIntents"]:
        raise ValueError("Declared output intents require separate profile validation.")
    started = time.monotonic()
    checked = [args.qpdf, "--check"]
    with tempfile.TemporaryDirectory(prefix="pressjet-optimize-") as scratch:
        original = Path(scratch) / "source.pdf"
        original.write_bytes(source)
        candidate = Path(scratch) / "candidate.pdf"
        external([*checked, str(original)])
        external([
            args.qpdf, "--object-streams=generate", "--compress-streams=y", "--decode-level=generalized",
            "--recompress-flate", "--compression-level=9", str(original), str(candidate),
        ])
        external([*checked, str(candidate)])
        result = load_bytes(candidate)
    if properties(result) != before:
        raise ValueError("The optimize candidate changed verified PDF properties.")
    smaller = len(result) < len(source)
    report = {
        "sourceBytes": len(source), "candidateBytes": len(result), "savedBytes": max(0, len(source) - len(result)),
        "sourceSha256": digest(source), "candidateSha256": digest(result),
        "elapsedMs": round((time.monotonic() - started) * 1000), "saved": smaller,
        "samePagePixelsAtDpi": REVIEW_DPI, "properties": before,
    }
    if smaller:
        publish(args.output, result)
    print(json.dumps(report, ensure_ascii=False, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    prepare = commands.add_parser("ocr-prepare", help="recognize scanned pages and create a local review")
    prepare.add_argument("input", type=Path)
    prepare.add_argument("review", type=Path, help="new HTML file to open on this device")
    prepare.add_argument("--language", default="eng")
    prepare.add_argument("--pages")
    prepare.add_argument("--tesseract", default="tesseract")
    prepare.add_argument("--tessdata", type=Path)
    prepare.set_defaults(run=prepare_ocr)
    apply = commands.add_parser("ocr-apply", help="add the reviewed text layer to a new PDF")
    apply.add_argument("input", type=Path)
    apply.add_argument("review", type=Path, help="approved JSON downloaded from the local review")
    apply.add_argument("output", type=Path)
    apply.set_defaults(run=apply_ocr)
    inspect = commands.add_parser("inspect", help="inspect PDF properties before optimization")
    inspect.add_argument("input", type=Path)
    inspect.set_defaults(run=inspect_properties)
    measure = commands.add_parser("optimize", help="measure and save a smaller verified PDF")
    measure.add_argument("input", type=Path)
    measure.add_argument("output", type=Path)
    measure.add_argument("--qpdf", default="qpdf")
    measure.set_defaults(run=optimize)
    args = parser.parse_args()
    try:
        args.run(args)
    except KeyboardInterrupt:
        raise SystemExit("Document pilot cancelled.") from None
    except (OSError, ValueError, PdfReadError, pymupdf.FileDataError, subprocess.TimeoutExpired) as error:
        raise SystemExit(f"Document pilot: {error}") from None


if __name__ == "__main__":
    main()
