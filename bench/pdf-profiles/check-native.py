#!/usr/bin/env python3
"""Validate the native PDF/UA-2 output with veraPDF's independent profile."""
import argparse
import base64
import json
from functools import partial
from pathlib import Path
import re
import shutil
import struct
import subprocess
from tempfile import TemporaryDirectory
import zlib

VERAPDF = "verapdf/cli@sha256:3252b49319482369382ab44bcc661d5f7ac6f14d0d5d84a62df2d89b936c28c0"


def image_url():
    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(b"\x00\x00\x20\x50"))
    png += chunk(b"IEND", b"")
    return "data:image/png;base64," + base64.b64encode(png).decode()


def node(kind, properties, *children):
    return {"type": kind, "properties": properties, "children": list(children)}


def native():
    page = {"style": {"padding": 32}}
    figure = node("image", {
        "src": image_url(), "alt": "Blue square",
        "style": {"width": 56, "height": 32, "objectFit": "contain", "transform": "translate(6pt, 3pt)"},
    })
    return node("document", {"conformance": "pdf-ua-2", "title": "Native fixture", "lang": "es"},
                node("page", page, node("text", {"role": "heading", "level": 1, "id": "inventory"}, "Inventario"),
                     node("text", {"role": "heading", "level": 2}, "Café de producción"), figure,
                     node("text", {"href": "#details"}, "Go to the second page.")),
                node("page", page, node("text", {"role": "heading", "level": 2, "id": "details"},
                                        "Café de producción"),
                     node("text", {"href": "#inventory"}, "Return to the inventory.")))


def html():
    return {"version": 1, "profile": "pdf-ua-2", "created": "2026-01-01T00:00:00Z", "html": f"""<!doctype html>
<html lang=en><head><title>Accessible inventory</title></head><body>
<h1>Inventory</h1>
<p>Check the <a href="https://example.org/inventory">public inventory</a> for updates.</p>
<ul><li>First entry</li><li>Second entry</li></ul>
<table><thead><tr><th>Region</th><th>Orders</th></tr></thead>
<tbody><tr><td>North</td><td>42</td></tr></tbody></table>
<blockquote>A production note.</blockquote>
<img src="{image_url()}" width="32" height="32" alt="Inventory swatch">
</body></html>"""}


def widget_fixture(profile):
    example = Path(__file__).resolve().parents[2] / "examples/forms/intake.html"
    source = example.read_text() + """
<p lang="en">A supplementary note with <span lang="fr">du texte</span> and <a href="https://example.org/help">form help</a>.</p>
<table>
  <thead>
    <tr><th scope="col" colspan="2">Coverage</th></tr>
    <tr><th scope="col">Option</th><th scope="col" id="status">Status</th></tr>
  </thead>
  <tbody><tr><th scope="row" id="medical">Medical</th><td headers="medical status">Active</td></tr></tbody>
</table>
<h2 style="break-before: page">Seguimiento</h2>
<label for="reference">Referencia</label>
<input id="reference" name="reference" value="2026-A">
"""
    return {"version": 1, "profile": profile, "html": source}


def check_widgets(path):
    from pypdf import PdfReader

    pdf = PdfReader(path, strict=True)
    root = pdf.root_object["/StructTreeRoot"]
    numbers = root["/ParentTree"]["/Nums"]
    parent = dict(zip(numbers[::2], numbers[1::2]))
    forms = set()
    widget_order = []
    assert len(pdf.pages) == 2
    linked = False
    for page in pdf.pages:
        annotations = page.get("/Annots", [])
        widgets = [ref for ref in annotations if ref.get_object()["/Subtype"] == "/Widget"]
        for ref in annotations:
            annotation = ref.get_object()
            if annotation["/Subtype"] == "/Link":
                element = parent[annotation["/StructParent"]].get_object()
                assert element["/S"] == "/Link"
                linked = True
        if widgets:
            assert page["/Tabs"] == "/S"
        for ref in widgets:
            widget_order.append(ref.idnum)
            widget = ref.get_object()
            field = widget.get("/Parent", widget)
            label = field.get_object()["/TU"]
            assert label.strip() and widget["/Contents"] == label
            element = parent[widget["/StructParent"]]
            form = element.get_object()
            forms.add(element.idnum)
            assert form["/S"] == "/Form"
            assert form["/K"]["/Type"] == "/OBJR"
            assert form["/K"].raw_get("/Obj") == ref
            assert form["/K"].raw_get("/Pg") == page.indirect_reference
    assert linked and len(forms) == 9

    headers = []
    languages = []
    logical_order = []
    header_ids = set()
    cell_headers = []
    pending = [root.raw_get("/K")]
    while pending:
        item = pending.pop().get_object()
        if isinstance(item, list):
            pending.extend(reversed(item))
            continue
        if not isinstance(item, dict):
            continue
        if "/Lang" in item:
            languages.append(item["/Lang"])
        if item.get("/S") == "/Form":
            logical_order.append(item["/K"].raw_get("/Obj").idnum)
        if item.get("/S") == "/TH" and "/ID" in item:
            header_ids.add(item["/ID"])
        if item.get("/S") in ("/TH", "/TD") and "/A" in item:
            attributes = item["/A"]
            if not isinstance(attributes, list):
                attributes = [attributes]
            tables = [attribute.get_object() for attribute in attributes
                      if attribute.get_object().get("/O") == "/Table"]
            if item["/S"] == "/TH":
                headers.extend(tables)
            for table in tables:
                cell_headers.extend(table.get("/Headers", []))
        if "/K" in item:
            pending.append(item.raw_get("/K"))
    assert logical_order == widget_order
    assert {"en", "fr"} <= set(languages)
    assert len(cell_headers) == 2 and set(cell_headers) == header_ids
    assert any(header["/Scope"] == "/Row" for header in headers)
    assert any(header["/Scope"] == "/Column" and header.get("/ColSpan") == 2 for header in headers)


def render(binary, directory, name, request):
    source = directory / f"{name}.json"
    source.write_text(json.dumps(request))
    output = directory / f"{name}.pdf"
    subprocess.run([binary, "render", source, "--quiet", "-o", output], check=True)
    return output


def refused(binary, directory, name, request, expected):
    source = directory / f"{name}.json"
    source.write_text(json.dumps(request))
    result = subprocess.run([binary, "check", source, "--json"], capture_output=True, text=True)
    assert result.returncode == 1 and expected in result.stdout, (name, result.stdout, result.stderr)


def check_figure(pdf, alt):
    figure, = (xref for xref in range(1, pdf.xref_length())
               if pdf.xref_get_key(xref, "S") == ("name", "/Figure"))
    assert pdf.xref_get_key(figure, "Alt") == ("string", alt)
    _, attributes = pdf.xref_get_key(figure, "A")
    match = re.search(r"/BBox\s*\[([^]]+)\]", attributes)
    assert match, attributes
    bounds = [float(value) for value in match[1].split()]
    page = pdf[0]
    image, = page.get_image_info()
    x0, y0, x1, y1 = image["bbox"]
    expected = [x0, page.rect.height - y1, x1, page.rect.height - y0]
    assert len(bounds) == 4 and all(abs(a - b) < 0.01 for a, b in zip(bounds, expected)), (bounds, expected)


def check_readers(native_pdf, html_pdf):
    import pymupdf
    from pypdfium2 import PdfDocument

    headings = [("Inventario", 0), ("Café de producción", 0), ("Café de producción", 1)]
    with pymupdf.open(native_pdf) as pdf:
        assert [(title, page - 1) for _, title, page in pdf.get_toc()] == headings
        assert [link["page"] for link in pdf[0].get_links()] == [1]
        assert [link["page"] for link in pdf[1].get_links()] == [0]
        check_figure(pdf, "Blue square")
    with PdfDocument(native_pdf) as pdf:
        assert [(item.get_title(), item.get_dest().get_index()) for item in pdf.get_toc()] == headings
    with pymupdf.open(html_pdf) as pdf:
        assert [link["uri"] for link in pdf[0].get_links()] == ["https://example.org/inventory"]
        check_figure(pdf, "Inventory swatch")
    print("MuPDF and PDFium resolved headings to both pages. MuPDF checked links and figure geometry.")


def validate(directory, image, profile, outputs, executable=None):
    arguments = ["--flavour", profile, "--format", "json"]
    if executable:
        command = [executable, *arguments, *outputs]
    else:
        command = ["docker", "run", "--rm", "--tmpfs", "/tmp:rw,size=128m", "-v", f"{directory}:/fixtures:ro",
                   image, *arguments, *[f"/fixtures/{p.name}" for p in outputs]]
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    assert result.stdout.startswith("{"), result.stderr
    jobs = json.loads(result.stdout)["report"]["jobs"]
    assert len(jobs) == len(outputs), jobs
    for job in jobs:
        validation, = job["validationResult"]
        if not validation["compliant"]:
            failed = [(item["clause"], item["description"]) for item in
                      validation["details"].get("ruleSummaries", []) if item["ruleStatus"] == "FAILED"]
            raise AssertionError((job["itemDetails"]["name"], profile, failed))
        print(f"{job['itemDetails']['name']}: veraPDF accepted profile {profile}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--verapdf", default=VERAPDF, help="Docker image for veraPDF")
    parser.add_argument("--verapdf-executable", type=Path, help="Use an installed veraPDF CLI")
    parser.add_argument("--check-readers", action="store_true", help="Verify navigation in MuPDF and PDFium")
    parser.add_argument("--artifacts", type=Path, help="Save the verified PDFs in this folder")
    args = parser.parse_args()
    binary = args.binary.resolve()
    with TemporaryDirectory(prefix="pressjet-ua2-") as folder:
        directory = Path(folder)
        directory.chmod(0o755)
        outputs = [
            render(binary, directory, "native", native()),
            render(binary, directory, "html", html()),
        ]
        missing_alt = native()
        del missing_alt["children"][0]["children"][2]["properties"]["alt"]
        refused(binary, directory, "missing-alt", missing_alt, "pdf-ua-2 needs alternative text")
        non_heading = native()
        non_heading["children"][0]["children"][2]["properties"]["id"] = "image"
        refused(binary, directory, "non-heading-destination", non_heading, "named destinations need a heading")
        unsupported = native()
        unsupported["properties"]["conformance"] = ["pdf-ua-2", "pdf-a-2b"]
        refused(binary, directory, "incompatible", unsupported, "conformance")
        combined_native = native()
        combined_native["properties"].update(
            conformance=["pdf-a-4", "pdf-ua-2"], created="2026-01-01T00:00:00Z",
        )
        combined_html = html()
        combined_html["conformance"] = "pdf-a-4"
        combined = [
            render(binary, directory, "native-archive", combined_native),
            render(binary, directory, "html-archive", combined_html),
        ]
        file_contents = b"Data for the accessible archive\n"
        combined_native["properties"]["conformance"] = ["pdf-ua-2", "pdf-a-4f"]
        combined_native["properties"]["associatedFiles"] = [{
            "name": "source.txt", "mediaType": "text/plain", "description": "Source text",
            "relationship": "source", "base64": base64.b64encode(file_contents).decode(),
        }]
        with_file = render(binary, directory, "native-archive-file", combined_native)
        for output in [*outputs, *combined, with_file]:
            assert output.read_bytes().startswith(b"%PDF-2.0"), output.name
        check_profile = partial(validate, directory, args.verapdf, executable=args.verapdf_executable)
        check_profile("ua2", [*outputs, *combined, with_file])
        check_profile("4", combined)
        check_profile("4f", [with_file])
        unresolved = widget_fixture("pdf-ua-2")
        unresolved["html"] = unresolved["html"].replace('headers="medical status"', 'headers="missing"')
        refused(binary, directory, "unresolved-table", unresolved, "header reference must resolve")
        cycle = widget_fixture("pdf-ua-2")
        cycle["html"] = cycle["html"].replace('id="status"', 'id="status" headers="status"')
        refused(binary, directory, "table-cycle", cycle, "references contain a cycle")
        widgets = []
        for version in [1, 2]:
            output = render(binary, directory, f"ua{version}-widgets", widget_fixture(f"pdf-ua-{version}"))
            check_profile(f"ua{version}", [output])
            if args.check_readers:
                check_widgets(output)
            widgets.append(output)
        if args.check_readers:
            check_readers(*outputs)
            check_readers(*combined)
            import pymupdf
            with pymupdf.open(with_file) as pdf:
                assert pdf.embfile_get("source.txt") == file_contents
        if args.artifacts:
            args.artifacts.mkdir(parents=True, exist_ok=True)
            for output in [*outputs, *combined, with_file]:
                shutil.copyfile(output, args.artifacts / f"ua2-{output.name}")
            for output in widgets:
                shutil.copyfile(output, args.artifacts / output.name)


if __name__ == "__main__":
    main()
