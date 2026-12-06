"""Writes the README showcase documents to web/assets/showcase as PressJet native JSON.

    python3 scripts/build-readme-showcase.py

Then render each one with the Beta 9 image, for example
`pressjet render report.json -o report.pdf --png report --scale 1.5`. The contract's two
signature fields are signed with POST /v1/sign (field "carrier", then "customer", each with
visible lines) by a local server holding the throwaway spec/fixtures/test-signer.p12
(passphrase pressjet-test). Needs Pillow for the raster heat map.
"""
import base64
import io
import json
import math
import pathlib
import random

from PIL import Image

OUT = pathlib.Path(__file__).resolve().parent.parent / "web/assets/showcase"
ORANGE, INK, CREAM, MUTED, LINE = "#ff6038", "#172822", "#ffefe0", "#5b6b66", "#e3e7e5"
FONT = "Archivo"

LOGO = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">'
    '<rect width="64" height="64" rx="14" fill="#172822"/>'
    '<path d="M12 40 L52 40 L46 50 L18 50 Z" fill="#ff6038"/>'
    '<rect x="18" y="26" width="10" height="12" fill="#ffefe0"/>'
    '<rect x="30" y="20" width="10" height="18" fill="#ffefe0"/>'
    '<rect x="42" y="30" width="6" height="8" fill="#ff6038"/>'
    '<path d="M8 54 Q18 50 28 54 T48 54 T60 54" stroke="#ffefe0" stroke-width="2" fill="none"/>'
    "</svg>"
)

ROUTE_MAP = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 120">'
    '<rect width="240" height="120" rx="8" fill="#f4f6f5"/>'
    '<path d="M0 84 C40 70 60 96 100 80 S170 50 240 66 L240 120 L0 120 Z" fill="#dfe8f1"/>'
    '<path d="M24 34 C70 20 110 60 150 40 S210 30 222 86" stroke="#ff6038" stroke-width="3" '
    'fill="none" stroke-dasharray="6 4" stroke-linecap="round"/>'
    '<circle cx="24" cy="34" r="6" fill="#172822"/><circle cx="150" cy="40" r="5" fill="#172822"/>'
    '<circle cx="222" cy="86" r="7" fill="#ff6038" stroke="#fff" stroke-width="2"/>'
    '<text x="18" y="20" font-size="9" font-family="Archivo" fill="#172822">Rotterdam</text>'
    '<text x="132" y="30" font-size="9" font-family="Archivo" fill="#172822">Hamburg</text>'
    '<text x="164" y="104" font-size="9" font-family="Archivo" fill="#172822">Gdańsk</text>'
    "</svg>"
)


def node(kind, props=None, *children):
    return {"type": kind, "properties": props or {}, "children": list(children)}


def text(content, **style):
    return node("text", {"style": style} if style else {}, content)


def view(style, *children):
    return node("view", {"style": style}, *children)


def heatmap_png():
    """A raster PNG: pickups per hour and weekday, drawn as a smooth heat map."""
    random.seed(7)
    w, h, cols, rows = 480, 140, 24, 7
    img = Image.new("RGB", (w, h), "white")
    px = img.load()
    def level(c, r):
        peak = math.exp(-((c - 10) ** 2) / 18) + 0.7 * math.exp(-((c - 16) ** 2) / 10)
        return min(1.0, peak * (1.0 if r < 5 else 0.35) + random.random() * 0.08)
    grid = [[level(c, r) for c in range(cols)] for r in range(rows)]
    cream, orange, ink = (255, 239, 224), (255, 96, 56), (23, 40, 34)
    for y in range(h):
        for x in range(w):
            c, r = x * cols / w, y * rows / h
            c0, r0 = min(int(c), cols - 1), min(int(r), rows - 1)
            v = grid[r0][c0]
            a = cream if v < 0.5 else orange
            b = orange if v < 0.5 else ink
            t = v * 2 if v < 0.5 else (v - 0.5) * 2
            gap = (x % (w // cols) == 0) or (y % (h // rows) == 0)
            px[x, y] = (255, 255, 255) if gap else tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))
    buf = io.BytesIO()
    img.save(buf, "PNG", optimize=True)
    return "data:image/png;base64," + base64.b64encode(buf.getvalue()).decode()


def header():
    return view(
        {"position": "absolute", "top": 22, "left": 48, "right": 48, "flexDirection": "row",
         "alignItems": "center", "gap": 8, "paddingBottom": 8, "borderBottomWidth": 0.75,
         "borderBottomColor": LINE},
        node("svg", {"src": LOGO, "style": {"width": 18, "height": 18}}),
        text("Quayside Freight", fontWeight=700, fontSize=10, color=INK),
        view({"flex": 1}),
        text("Q3 2026 · Operations report", fontSize=8.5, color=MUTED),
    ) | {"properties": {"fixed": True, "style": {
        "position": "absolute", "top": 22, "left": 48, "right": 48, "flexDirection": "row",
        "alignItems": "center", "gap": 8, "paddingBottom": 8, "borderBottomWidth": 0.75,
        "borderBottomColor": LINE}}}


def footer():
    return {"type": "view", "properties": {"fixed": True, "style": {
        "position": "absolute", "bottom": 24, "left": 48, "right": 48, "flexDirection": "row",
        "paddingTop": 6, "borderTopWidth": 0.75, "borderTopColor": LINE}},
        "children": [
            text("Confidential · Prepared for the board, October 2026", fontSize=8, color=MUTED),
            view({"flex": 1}),
            node("text", {"pageNumberText": "Page {pageNumber} of {totalPages}",
                          "style": {"fontSize": 8, "color": MUTED}}, ""),
        ]}


def kpi(value, label, delta, good=True):
    return view(
        {"flex": 1, "padding": 10, "backgroundColor": "#f6f7f6",
         "borderTopWidth": 3, "borderTopColor": ORANGE},
        text(label.upper(), fontSize=7, letterSpacing=0.6, color=MUTED),
        text(value, fontSize=19, fontWeight=700, color=INK, marginTop=3),
        text(delta, fontSize=7.5, color="#1f8a5b" if good else "#c2410c", marginTop=2),
    )


def section(title):
    return text(title, fontSize=12, fontWeight=700, color=INK, marginTop=16, marginBottom=6)


def report():
    months = ["Jul", "Aug", "Sep"]
    weeks = [f"W{n}" for n in range(27, 40)]
    random.seed(3)
    lanes = ["Rotterdam → Hamburg", "Hamburg → Gdańsk", "Antwerp → Lyon", "Rotterdam → Milan",
             "Le Havre → Madrid", "Gdańsk → Vilnius", "Hamburg → Prague", "Antwerp → Basel"]
    rows = []
    def status(ok):
        return "On time" if ok else node("text", {"style": {"color": "#c2410c", "fontWeight": 700}}, "Delayed")
    for i in range(64):
        lane = lanes[i % len(lanes)]
        pallets = random.randint(6, 33)
        on_time = random.random() > 0.08 and i not in (5, 23, 41)
        rows.append([f"QF-{26070 + i * 7}", f"{(i % 28) + 1:02d} {months[i % 3]}", lane,
                     str(pallets), f"€{pallets * random.randint(160, 240):,}",
                     status(on_time)])
    table = node("table", {
        "columns": [
            {"header": "Shipment", "width": 70},
            {"header": "Date", "width": 52},
            {"header": "Lane"},
            {"header": "Pallets", "width": 48, "align": "right"},
            {"header": "Revenue", "width": 64, "align": "right"},
            {"header": "Status", "width": 56, "align": "right"},
        ],
        "rows": rows,
        "style": {"fontSize": 8.5},
        "headerStyle": {"backgroundColor": INK, "color": "#ffffff", "paddingVertical": 5,
                        "paddingHorizontal": 6, "borderBottomWidth": 0},
        "rowStyle": {"paddingVertical": 4, "paddingHorizontal": 6, "borderBottomColor": LINE},
        "id": "ledger",
    })

    page = node("page", {"size": "A4", "style": {
        "paddingTop": 64, "paddingBottom": 62, "paddingHorizontal": 48,
        "fontFamily": FONT, "fontSize": 9.5, "color": INK}},
        header(),
        footer(),
        text("Q3 2026 · OPERATIONS", fontSize=8, letterSpacing=1.2, color=ORANGE, fontWeight=700),
        text("Quarterly operations report", fontSize=26, fontWeight=700, letterSpacing=-0.6,
             marginTop=4),
        text("Volumes, punctuality and revenue across the eight European lanes, July to September.",
             fontSize=10.5, color=MUTED, marginTop=4, marginBottom=14),
        view({"flexDirection": "row", "gap": 10},
             kpi("4,812", "Shipments", "▲ 12.4% vs Q2"),
             kpi("96.3%", "On time", "▲ 1.8 pts"),
             kpi("€2.41M", "Revenue", "▲ 9.1% vs Q2"),
             kpi("31 h", "Avg transit", "▼ 2 h faster")),
        view({"flexDirection": "row", "gap": 14, "marginTop": 6},
             view({"flex": 1.4},
                  section("Shipments by month"),
                  node("chart", {"kind": "bar", "alt": "Shipments grew every month in Q3.",
                                 "categories": months,
                                 "series": [{"name": "2026", "values": [1504, 1611, 1697], "color": ORANGE},
                                            {"name": "2025", "values": [1340, 1395, 1452], "color": INK}],
                                 "legend": "top", "valueLabels": True, "dataTable": True,
                                 "axis": {"minimum": 0},
                                 "style": {"width": 280, "height": 150, "fontSize": 7.5}})),
             view({"flex": 1},
                  section("Freight mix"),
                  node("chart", {"kind": "donut", "alt": "Full loads are 46% of freight.",
                                 "categories": ["Full load", "Part load", "Reefer", "Hazmat"],
                                 "series": [{"values": [46, 31, 15, 8]}],
                                 "legend": "right", "dataTable": True,
                                 "style": {"width": 190, "height": 150, "fontSize": 7.5}}))),
        section("On-time rate by week"),
        node("chart", {"kind": "area", "alt": "On-time rate stayed above 94% all quarter.",
                       "categories": weeks,
                       "series": [{"name": "On time %", "values":
                                   [94.8, 95.1, 95.6, 94.9, 96.0, 96.4, 96.1, 96.9, 97.2, 96.8, 97.4, 97.1, 97.6],
                                   "color": ORANGE}],
                       "axis": {"minimum": 92, "maximum": 99}, "dataTable": True,
                       "style": {"width": 499, "height": 110, "fontSize": 7.5}}),
        view({"flexDirection": "row", "gap": 14, "marginTop": 4},
             view({"flex": 1.25},
                  section("Pickups by hour"),
                  node("image", {"src": heatmap_png(), "alt": "Pickups peak at 10:00 on weekdays.",
                                 "style": {"width": 270, "height": 100}}),
                  text("Mon–Sun × 00:00–23:00 · raster PNG", fontSize=7, color=MUTED, marginTop=3)),
             view({"flex": 1},
                  section("Busiest corridor"),
                  node("svg", {"src": ROUTE_MAP, "style": {"width": 215, "height": 112}}))),
        section("Shipment ledger") | {"properties": {"keepWithNext": True, "style": {
            "fontSize": 12, "fontWeight": 700, "color": INK, "marginTop": 16, "marginBottom": 6},
            "break": True}},
        text("Every Q3 shipment. The header row repeats on each page the table reaches.",
             fontSize=9, color=MUTED, marginBottom=8),
        table,
    )
    return {"type": "document", "properties": {
        "title": "Quayside Freight · Q3 2026 operations report", "lang": "en",
        "verification": {"id": "QF-Q3-2026", "url": "https://verify.example/check",
                         "position": "right-edge", "size": 40, "caption": True}},
        "children": [page]}


def label():
    tracking = "QF1Z 4470 9182 6604"
    addr = lambda title, *lines: view({"flex": 1},
        text(title, fontSize=6.5, letterSpacing=1, color=MUTED, fontWeight=700),
        *[text(l, fontSize=9.5 if i else 11, fontWeight=700 if i == 0 else 400, marginTop=1)
          for i, l in enumerate(lines)])
    page = node("page", {"size": "4in 6in", "style": {
        "padding": 16, "fontFamily": FONT, "fontSize": 9, "color": INK}},
        view({"flexDirection": "row", "alignItems": "center", "gap": 8, "paddingBottom": 8,
              "borderBottomWidth": 2, "borderBottomColor": INK},
             node("svg", {"src": LOGO, "style": {"width": 30, "height": 30}}),
             view({"flex": 1},
                  text("Quayside Freight", fontWeight=700, fontSize=13),
                  text("EXPRESS · PRIORITY 1", fontSize=7, letterSpacing=1.2, color=ORANGE, fontWeight=700)),
             view({"backgroundColor": INK, "paddingVertical": 6, "paddingHorizontal": 10, "borderRadius": 4},
                  text("P1", color="#ffffff", fontWeight=700, fontSize=18))),
        view({"flexDirection": "row", "gap": 10, "paddingVertical": 10,
              "borderBottomWidth": 0.75, "borderBottomColor": LINE},
             addr("FROM", "Harbor Supply B.V.", "Waalhaven Z.z. 19", "3089 JH Rotterdam, NL"),
             addr("SHIP TO", "Baltic Tools Sp. z o.o.", "ul. Elbląska 135", "80-718 Gdańsk, PL")),
        view({"flexDirection": "row", "gap": 10, "paddingVertical": 10, "alignItems": "center",
              "borderBottomWidth": 0.75, "borderBottomColor": LINE},
             node("barcode", {"format": "qr", "value": "https://track.example/QF1Z447091826604",
                              "errorCorrection": "M", "style": {"width": 92}}),
             view({"flex": 1, "gap": 4},
                  text("WEIGHT  18.4 kg", fontSize=8.5),
                  text("PIECES  1 of 2", fontSize=8.5),
                  text("SERVICE  Next day", fontSize=8.5),
                  text("REF  PO-77812", fontSize=8.5)),
             node("barcode", {"format": "datamatrix", "value": "QF1Z447091826604|PL80718|P1",
                              "style": {"width": 58}})),
        text("TRACKING", fontSize=6.5, letterSpacing=1, color=MUTED, fontWeight=700, marginTop=10),
        node("barcode", {"format": "code128", "value": "QF1Z447091826604",
                         "style": {"width": 256, "height": 62, "marginTop": 4}}),
        text(tracking, fontSize=12, fontWeight=700, letterSpacing=1.5, textAlign="center", marginTop=4),
        text("CUSTOMS · PDF417", fontSize=6.5, letterSpacing=1, color=MUTED, fontWeight=700, marginTop=12),
        node("barcode", {"format": "pdf417",
                         "value": "QF1Z447091826604|NL|PL|HS8205.59|18.4KG|EUR 1240.00|DDP",
                         "columns": 5, "errorCorrection": 3,
                         "style": {"width": 256, "height": 56, "marginTop": 4}}),
    )
    return {"type": "document", "properties": {"title": "Shipping label QF1Z 4470 9182 6604"},
            "children": [page]}


def contract():
    clauses = [
        ("Services", "The Carrier shall transport the Customer's consignments between the lanes "
         "listed in Schedule A, collecting each consignment within the agreed pickup window and "
         "delivering it to the named consignee."),
        ("Rates and invoicing", "Rates are those in Schedule B. The Carrier invoices weekly; the "
         "Customer pays each invoice within thirty days of its date. Late payments accrue "
         "interest at the statutory rate."),
        ("Liability", "The Carrier's liability for loss or damage is governed by the CMR "
         "Convention and limited to 8.33 SDR per kilogram of gross weight, unless a higher value "
         "is declared in writing before collection."),
        ("Term and termination", "This agreement runs for twelve months from the effective date "
         "and renews for successive twelve-month terms unless either party gives sixty days' "
         "written notice."),
        ("Governing law", "This agreement is governed by the laws of the Netherlands. The courts "
         "of Rotterdam have exclusive jurisdiction."),
    ]
    def sign_block(role, name, field):
        return view({"flex": 1},
            text(role.upper(), fontSize=7, letterSpacing=1, color=MUTED, fontWeight=700),
            node("field", {"kind": "signature", "name": field, "label": f"{role} signature",
                           "style": {"width": 215, "height": 70, "marginTop": 6}}),
            view({"marginTop": 6},
                 text(name, fontWeight=700), text(role, color=MUTED, fontSize=8.5)))
    page = node("page", {"size": "A4", "style": {
        "paddingTop": 56, "paddingBottom": 56, "paddingHorizontal": 56,
        "fontFamily": FONT, "fontSize": 9.5, "lineHeight": 1.45, "color": INK}},
        view({"flexDirection": "row", "alignItems": "center", "gap": 8},
             node("svg", {"src": LOGO, "style": {"width": 22, "height": 22}}),
             text("Quayside Freight", fontWeight=700, fontSize=11), view({"flex": 1}),
             text("Agreement QF-MSA-2026-118", fontSize=8.5, color=MUTED)),
        text("Freight services agreement", fontSize=24, fontWeight=700, letterSpacing=-0.5,
             marginTop=24),
        text("Between Quayside Freight B.V. (the Carrier) and Harbor Supply B.V. (the Customer), "
             "effective 1 November 2026.", color=MUTED, fontSize=10.5, marginTop=4, marginBottom=10),
        *[view({"flexDirection": "row", "gap": 10, "marginTop": 8},
               text(f"{i}.", fontWeight=700, color=ORANGE, width=14),
               view({"flex": 1}, text(t, fontWeight=700), text(b, marginTop=2)))
          for i, (t, b) in enumerate(clauses, 1)],
        view({"marginTop": 18, "padding": 10, "backgroundColor": CREAM, "borderRadius": 6},
             text("Signed electronically with PAdES signatures. Each signature covers the whole "
                  "document; any later change invalidates it.", fontSize=8.5)),
        view({"flexDirection": "row", "gap": 28, "marginTop": 22},
             sign_block("Carrier", "Marta de Vries", "carrier"),
             sign_block("Customer", "Jonas Peeters", "customer")),
    )
    return {"type": "document", "properties": {"title": "Freight services agreement QF-MSA-2026-118",
                                               "lang": "en", "verification": {
        "id": "QF-MSA-2026-118", "url": "https://verify.example/check",
        "position": "bottom-right", "size": 54, "caption": True}}, "children": [page]}


for name, doc in {"report": report(), "label": label(), "contract": contract()}.items():
    (OUT / f"{name}.json").write_text(json.dumps(doc, ensure_ascii=False, indent=1))
    print(name)
