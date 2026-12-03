"""Check split tables, decimal amounts and visible type against the printed pixels."""
import math
import re
import subprocess
import xml.etree.ElementTree as ET


ROWS = [(f"SKU-{i:03}", f"€{i * 3}.25") for i in range(1, 81)]


def table_html():
    """The 80-row table document, shared with the fidelity corpus."""
    rows = ROWS
    return ("""<meta charset="utf-8"><style>
      @page {size: Letter; margin: 36pt}
      body {font-family: Archivo; font-size: 10pt} table {width:100%; border-collapse:collapse}
      td,th {padding:6pt; text-align:left} tr {break-inside:avoid}
      </style><table><thead><tr><th>Artículo</th><th>Importe</th></tr></thead><tbody>"""
      + "".join(f"<tr><td>{sku}</td><td>{value}</td></tr>" for sku, value in rows)
      + "</tbody></table><p>Autorización final</p>")


def check_invoice(binary, out):
    rows = ROWS
    source = out / "table.html"
    pdf = out / "table.pdf"
    source.write_text(table_html())
    subprocess.run([binary, "render", str(source), "-o", str(pdf), "--quiet"], check=True)
    xml = ET.fromstring(subprocess.check_output(["pdftotext", "-bbox", pdf, "-"]))
    pages = xml.findall(".//{*}page")
    if len(pages) < 2:
        raise ValueError("expected the table to cross a page boundary")
    seen = []
    for number, page in enumerate(pages, 1):
        words = page.findall(".//{*}word")
        text = [word.text for word in words]
        if text.count("Importe") != 1 or text.count("Artículo") != 1:
            raise ValueError(f"table header missing or duplicated on page {number}")
        if text.count("Autorización") != int(number == len(pages)):
            raise ValueError("authorization must follow the last item")
        image = subprocess.check_output(["pdftoppm", "-gray", "-r", "72", "-f", str(number),
                                         "-l", str(number), "-singlefile", pdf])
        header = re.match(rb"P5\s+(\d+)\s+(\d+)\s+255\s", image)
        width, height = map(int, header.groups())
        pixels = memoryview(image)[header.end():]
        items = [w for w in words if w.text.startswith("SKU-")]
        amounts = [w for w in words if w.text.startswith("€")]
        if len(items) != len(amounts) or not items:
            raise ValueError(f"incomplete table on page {number}")
        bottom = max(float(w.get("yMax")) for w in words if w.text in ("Artículo", "Importe"))
        for item, amount in zip(items, amounts):
            if abs(float(item.get("yMin")) - float(amount.get("yMin"))) > 1:
                raise ValueError("amount moved off its row")
            if float(item.get("xMax")) >= float(amount.get("xMin")) or float(item.get("yMin")) <= bottom:
                raise ValueError("table rows or columns overlap")
            bottom = max(float(w.get("yMax")) for w in (item, amount))
            seen.append((item.text, amount.text))
        for word in words:
            x, y, right, lower = (float(word.get(key)) for key in ("xMin", "yMin", "xMax", "yMax"))
            if not (0 <= x < right <= width and 0 <= y < lower <= height):
                raise ValueError(f"{word.text} falls outside page {number}")
            ink = any(min(pixels[line * width + int(x):line * width + math.ceil(right)]) < 128
                      for line in range(int(y), math.ceil(lower)))
            if not ink:
                raise ValueError(f"{word.text} is missing from the rasterized page {number}")
    if seen != rows:
        raise ValueError("source items or decimal amounts differ in print")
