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


def gradients():
    """A PDF/A-2b and PDF/UA-1 page of gradient backgrounds: opaque, fading and radial stops in
    rounded and bordered boxes, one through a transparent stop."""
    def card(image, **style):
        return node("view", {"style": {"height": 72, "borderRadius": 12, "backgroundImage": image, **style}})

    return node("document", {"conformance": ["pdf-a-2b", "pdf-ua-1"], "title": "Gradient fixture",
                             "lang": "en", "created": "2026-01-01T00:00:00Z"},
                node("page", {"style": {"padding": 32, "gap": 12}},
                     node("text", {"role": "heading", "level": 1}, "Gradients"),
                     card("linear-gradient(90deg, #0ea5e9 0%, #6366f1 100%)"),
                     card("linear-gradient(to bottom right, rgba(14, 165, 233, 0.2), #6366f1 60%, red 60%)",
                          backgroundColor="#fef3c7", borderWidth="2 solid #1e293b"),
                     card("radial-gradient(circle at 25% 75%, #ffffff, transparent 50%, rgba(0, 0, 0, 0.5))",
                          opacity=0.8),
                     node("text", {}, "Each band above is decoration.")))


def shadows():
    """A PDF/A-2b and PDF/UA-1 page of box shadows: blurred, sharp, spread and layered shadows on
    rounded boxes, a translucent box, and twenty rows that share one mask."""
    def card(shadow, **style):
        return node("view", {"style": {"height": 56, "borderRadius": 12, "backgroundColor": "#ffffff",
                                       "boxShadow": shadow, **style}})

    rows = [node("view", {"style": {"height": 10, "backgroundColor": "#f8fafc", "borderRadius": 3,
                                    "boxShadow": "0 1pt 3pt rgba(15, 23, 42, 0.2)"}}) for _ in range(20)]
    return node("document", {"conformance": ["pdf-a-2b", "pdf-ua-1"], "title": "Shadow fixture",
                             "lang": "en", "created": "2026-01-01T00:00:00Z"},
                node("page", {"style": {"padding": 32, "gap": 16}},
                     node("text", {"role": "heading", "level": 1}, "Shadows"),
                     card("0 4pt 12pt rgba(0, 0, 0, 0.25)"),
                     card("0 1pt 2pt 1pt #0000004d, 0 12pt 24pt -4pt rgba(99, 102, 241, 0.4)"),
                     card("6pt 6pt #1e293b", borderWidth="2 solid #1e293b", borderRadius=0),
                     card("0 0 16pt 4pt rgba(14, 165, 233, 0.6)", backgroundColor="rgba(255, 255, 255, 0.5)",
                          opacity=0.8),
                     node("view", {"style": {"gap": 6}}, *rows),
                     node("text", {}, "Each shadow above is decoration.")))


def vectors():
    """A PDF/A-2b and PDF/UA-1 page of native SVG: gradients through clip paths, a clip path of
    several shapes, a symbol used twice, a style sheet, and text set by the engine."""
    chart = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 120">
  <defs>
    <linearGradient id="sky" x2="0" y2="1"><stop offset="0" stop-color="#0ea5e9"/>
      <stop offset="1" stop-color="#6366f1" stop-opacity="0.2"/></linearGradient>
    <radialGradient id="sun" cx="0.3" cy="0.3" r="0.7" fx="0.25" fy="0.25">
      <stop offset="0" stop-color="#fde68a"/><stop offset="1" stop-color="#f97316"/></radialGradient>
    <clipPath id="card"><rect width="240" height="120" rx="14"/></clipPath>
    <clipPath id="dots"><circle cx="170" cy="40" r="14"/><circle cx="196" cy="40" r="14"/></clipPath>
    <symbol id="bar" viewBox="0 0 10 40"><rect width="10" height="40" rx="2"/></symbol>
  </defs>
  <style>.bar { fill: url(#sun) } .label { font: bold 14px Archivo, sans-serif; fill: #0f172a }</style>
  <g clip-path="url(#card)">
    <rect width="240" height="120" fill="url(#sky)"/>
    <rect x="150" y="20" width="70" height="40" fill="#ffffff" clip-path="url(#dots)"/>
    <use href="#bar" class="bar" x="24" y="50" width="16" height="50"/>
    <use href="#bar" class="bar" x="48" y="70" width="16" height="30"/>
  </g>
  <g transform="translate(80 0)">
    <text class="label" x="0" y="80">Revenue <tspan fill="#be123c" font-weight="400">+12%</tspan></text>
    <text x="150" y="108" font-size="11" text-anchor="end" font-family="Courier">Q4 2026</text>
  </g>
</svg>"""
    return node("document", {"conformance": ["pdf-a-2b", "pdf-ua-1"], "title": "Vector fixture",
                             "lang": "en", "created": "2026-01-01T00:00:00Z"},
                node("page", {"style": {"padding": 32, "gap": 12}},
                     node("text", {"role": "heading", "level": 1}, "Vectors"),
                     node("svg", {"src": chart, "alt": "Revenue up 12% in Q4 2026",
                                  "style": {"width": 360, "height": 180}}),
                     node("text", {}, "The chart above has its own text.")))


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


def spans_fixture(profile):
    return {"version": 1, "profile": profile, "html": """<!doctype html>
<html lang=en><head><title>Table spans</title><style>
table { width: 100%; border-collapse: collapse }
th, td { text-align: left; padding: 4pt; border: 1pt solid #888 }
</style></head><body><h1>Table spans</h1>
<table><thead>
 <tr><th scope="col" rowspan="2">Group</th><th scope="col" colspan="2">Scores</th></tr>
 <tr><th scope="col">First</th><th scope="col">Second</th></tr>
</thead><tbody>
 <tr><th scope="row" rowspan="0" style="background: #dd2211">North</th><td>Alpha</td><td>Beta</td></tr>
 <tr><td>Gamma</td><td>Delta</td></tr>
</tbody><tbody>
 <tr><th scope="row">South</th><td>Epsilon</td><td>Zeta</td></tr>
</tbody></table></body></html>"""}


def check_spans(path):
    import pymupdf
    from pypdf import PdfReader

    pdf = PdfReader(path, strict=True)
    roles = []
    spans = []
    pending = [pdf.root_object["/StructTreeRoot"].raw_get("/K")]
    while pending:
        item = pending.pop().get_object()
        if isinstance(item, list):
            pending.extend(reversed(item))
        elif isinstance(item, dict):
            roles.append(item.get("/S"))
            if item.get("/S") == "/TH" and "/A" in item:
                entries = item["/A"]
                attrs = entries if isinstance(entries, list) else [entries]
                for ref in attrs:
                    attr = ref.get_object()
                    if attr.get("/O") == "/Table":
                        spans.append((attr.get("/RowSpan", 1), attr.get("/ColSpan", 1)))
            if "/K" in item:
                pending.append(item.raw_get("/K"))
    assert roles.count("/TR") == 5
    assert spans.count((2, 1)) == 2 and spans.count((1, 2)) == 1, spans
    with pymupdf.open(path) as rendered:
        page = rendered[0]
        words = {word[4]: word[:4] for word in page.get_text("words")}
        assert abs(words["Alpha"][0] - words["Gamma"][0]) < 0.1
        assert abs(words["Beta"][0] - words["Delta"][0]) < 0.1
        assert abs(words["Group"][0] - words["South"][0]) < 0.1
        assert words["Gamma"][1] > words["Alpha"][1]
        red, = [path["rect"] for path in page.get_drawings()
                if path.get("fill") and path["fill"][0] > 0.8 and path["fill"][1] < 0.2]
        assert red.y0 < words["Alpha"][1] < words["Gamma"][3] < red.y1


def check_paginated_spans(binary, directory):
    import pymupdf

    request = spans_fixture("pdf-ua-2")
    groups = "".join(f"<tbody><tr><th scope='row' rowspan='2'>Region{index}</th>"
                     f"<td>A{index}</td><td>B{index}</td></tr>"
                     f"<tr><td>C{index}</td><td>D{index}</td></tr></tbody>" for index in range(12))
    request["html"] = request["html"].replace("</table>", groups + "</table>")
    request["stylesheets"] = ["@page { size: 340pt 160pt; margin: 14pt }"]
    path = render(binary, directory, "paged-rowspans", request)
    with pymupdf.open(path) as pdf:
        pages = [page.get_text().split() for page in pdf]
        assert len(pages) > 1 and all("Group" in words for words in pages)
        for index in range(12):
            region, = [words for words in pages if f"Region{index}" in words]
            assert {f"A{index}", f"B{index}", f"C{index}", f"D{index}"} <= set(region)


def check_flattened(path):
    import pymupdf
    from pypdf import PdfReader

    pdf = PdfReader(path, strict=True)
    assert "/AcroForm" not in pdf.root_object
    root = pdf.root_object["/StructTreeRoot"]
    parents = root["/ParentTree"]["/Nums"]
    entries = dict(zip(parents[::2], parents[1::2]))
    forms = []
    for page in pdf.pages:
        for ref in page.get("/Annots", []):
            annotation = ref.get_object()
            assert annotation["/Subtype"] == "/Link"
            assert entries[annotation["/StructParent"]].get_object()["/S"] == "/Link"
        for index, ref in enumerate(entries[page["/StructParents"]].get_object()):
            element = ref.get_object()
            if not isinstance(element, dict) or element.get("/S") != "/Form":
                continue
            assert element["/K"]["/Type"] == "/MCR"
            assert element["/K"]["/MCID"] == index
            assert element["/K"].raw_get("/Pg") == page.indirect_reference
            assert element["/A"]["/O"] == "/PrintField" and element["/A"]["/Desc"].strip()
            if element["/A"]["/Role"] in ("/cb", "/rb"):
                checked = "/Checked" if pdf.pdf_header == "%PDF-2.0" else "/checked"
                assert element["/A"][checked] in ("/on", "/off")
            forms.append(element["/A"]["/Role"])
    assert len(forms) == 9 and {"/tv", "/cb", "/rb"} <= set(forms)
    with pymupdf.open(path) as rendered:
        assert "José García" in rendered[0].get_text()
        assert "2026-A" in rendered[1].get_text()


def check_widgets(path):
    from pypdf import PdfReader

    pdf = PdfReader(path, strict=True)
    root = pdf.root_object["/StructTreeRoot"]
    numbers = root["/ParentTree"]["/Nums"]
    parent = dict(zip(numbers[::2], numbers[1::2]))
    forms = set()
    option_labels = set()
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
            assert label.strip() and widget["/Contents"].strip()
            if field.get_object()["/T"] == "contact":
                assert label == "Contacto preferido"
                option_labels.add(widget["/Contents"])
            else:
                assert widget["/Contents"] == label
            element = parent[widget["/StructParent"]]
            form = element.get_object()
            forms.add(element.idnum)
            assert form["/S"] == "/Form"
            assert form["/Alt"] == widget["/Contents"]
            assert form["/K"]["/Type"] == "/OBJR"
            assert form["/K"].raw_get("/Obj") == ref
            assert form["/K"].raw_get("/Pg") == page.indirect_reference
    assert linked and len(forms) == 9
    assert option_labels == {"Correo", "Teléfono"}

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
        painted = render(binary, directory, "gradients", gradients())
        shadowed = render(binary, directory, "shadows", shadows())
        drawn = render(binary, directory, "vectors", vectors())
        check_profile("2b", [painted, shadowed, drawn])
        check_profile("ua1", [painted, shadowed, drawn])
        unresolved = widget_fixture("pdf-ua-2")
        unresolved["html"] = unresolved["html"].replace('headers="medical status"', 'headers="missing"')
        refused(binary, directory, "unresolved-table", unresolved, "header reference must resolve")
        cycle = widget_fixture("pdf-ua-2")
        cycle["html"] = cycle["html"].replace('id="status"', 'id="status" headers="status"')
        refused(binary, directory, "table-cycle", cycle, "references contain a cycle")
        widgets = []
        for version in [1, 2]:
            output = render(binary, directory, f"ua{version}-widgets", widget_fixture(f"pdf-ua-{version}"))
            spans = render(binary, directory, f"ua{version}-rowspans", spans_fixture(f"pdf-ua-{version}"))
            flattened = directory / f"ua{version}-flattened.pdf"
            subprocess.run([binary, "form", "flatten", output, flattened], check=True)
            # veraPDF runs under a separate container UID. Only the synthetic fixture is shared.
            flattened.chmod(0o644)
            check_profile(f"ua{version}", [output, spans, flattened])
            if args.check_readers:
                check_widgets(output)
                check_spans(spans)
                check_flattened(flattened)
            widgets.extend([output, spans, flattened])
        if args.check_readers:
            check_readers(*outputs)
            check_readers(*combined)
            check_paginated_spans(binary, directory)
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
