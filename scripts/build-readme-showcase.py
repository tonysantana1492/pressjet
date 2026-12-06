"""Writes the README showcase documents to web/assets/showcase as PressJet native JSON.

    python3 scripts/build-readme-showcase.py

Then render each one with the Beta 9 image, for example
`pressjet render report.json -o report.pdf --png report --scale 1.5`, and write the contract's
layout with `pressjet inspect contract.json --json-report > inspect.json`. Seal it with

    python3 scripts/build-readme-showcase.py seal http://127.0.0.1:18081 <key> inspect.json

against a local `pressjet serve` that has PRESSJET_SIGNING_KEYS and the throwaway
spec/fixtures/test-signer.p12 (passphrase pressjet-test). Three signers accept through the
Signing API with drawn signature and initials PNGs, and seal writes contract-signed.pdf and its
evidence. Needs Pillow.
"""
import base64
import hashlib
import io
import json
import math
import pathlib
import random

import sys
import urllib.error
import urllib.request

from PIL import Image, ImageDraw, ImageFilter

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


SEAL = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 120">'
    + "".join(f'<circle cx="{60 + 52 * __import__("math").cos(i * 0.2618):.2f}" '
              f'cy="{60 + 52 * __import__("math").sin(i * 0.2618):.2f}" r="9" fill="#ff6038"/>'
              for i in range(24))
    + '<circle cx="60" cy="60" r="50" fill="#ff6038"/>'
    '<circle cx="60" cy="60" r="42" fill="none" stroke="#ffefe0" stroke-width="1.5" stroke-dasharray="3 3"/>'
    '<circle cx="60" cy="60" r="34" fill="#172822"/>'
    '<path d="M44 61 L55 72 L77 49" stroke="#ffefe0" stroke-width="7" fill="none" '
    'stroke-linecap="round" stroke-linejoin="round"/>'
    "</svg>"
)


def edge_code(doc, ident, side, margin):
    """A PDF417 strip running up the whole side margin of every page: the document id, the page
    and the SHA-256 of the document's own source, with a rotated caption beside it."""
    digest = hashlib.sha256(json.dumps(doc, sort_keys=True).encode()).hexdigest()
    length, thick = 700, 24
    centre = margin / 2 if side == "left" else 595 - margin / 2
    code = {"type": "view", "properties": {"fixed": True, "style": {
        "position": "absolute", "left": centre - length / 2 - 6, "top": 421 - thick / 2,
        "width": length, "height": thick, "transform": "rotate(-90deg)"}},
        "children": [node("barcode", {"format": "pdf417", "columns": 22, "errorCorrection": 2,
                                      "value": f"{ident}|P{{pageNumber}}/{{totalPages}}|SHA256:{digest[:40]}",
                                      "alt": f"Document code: {ident}, page and source digest",
                                      "style": {"width": length, "height": thick}})]}
    caption = {"type": "view", "properties": {"fixed": True, "style": {
        "position": "absolute", "left": centre + thick / 2 - length / 2 - 1, "top": 421 - 5,
        "width": length, "height": 10, "transform": "rotate(-90deg)", "alignItems": "center"}},
        "children": [node("text", {"pageNumberText":
                                   f"{ident} · page {{pageNumber}} of {{totalPages}} · SHA-256 {digest[:16]}",
                                   "style": {"fontSize": 6, "color": MUTED, "letterSpacing": 0.4}}, "")]}
    doc["children"][0]["children"][:0] = [code, caption]
    return doc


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
    return edge_code({"type": "document", "properties": {
        "title": "Quayside Freight · Q3 2026 operations report", "lang": "en"},
        "children": [page]}, "QF-Q3-2026", "right", 48)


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


SIGNERS = [
    ("signer-1", "Marta de Vries", "Managing Director", "Quayside Freight B.V.", "Carrier"),
    ("signer-2", "Jonas Peeters", "Head of Procurement", "Harbor Supply B.V.", "Customer"),
    ("signer-3", "Elena Kowalska", "Finance Director", "Baltic Tools Sp. z o.o.", "Guarantor"),
]


def contract():
    """Three signers. Boxes with ids init-N and sig-N mark where the Signing API places each mark."""
    clauses = [
        ("Services", "The Carrier shall transport the Customer's consignments on the lanes listed in "
         "Schedule A, collect each consignment within the agreed pickup window and deliver it to the "
         "named consignee together with its transport documents."),
        ("Service levels", "The Carrier shall deliver at least 95% of consignments within the "
         "transit times of Schedule A in each calendar quarter, measured from collection to proof "
         "of delivery. Below that level the Customer earns the service credits of Schedule C."),
        ("Rates and invoicing", "Rates are those in Schedule B and are fixed for the first term. "
         "The Carrier invoices weekly; the Customer pays each invoice within thirty days of its "
         "date. Late payments accrue interest at the statutory commercial rate."),
        ("Fuel and tolls", "A fuel surcharge applies each month according to the index in Schedule "
         "B. Road tolls are passed through at cost and itemised on each invoice."),
        ("Liability", "The Carrier's liability for loss of or damage to goods is governed by the "
         "CMR Convention and limited to 8.33 SDR per kilogram of gross weight, unless a higher "
         "value is declared in writing before collection and the agreed supplement is paid."),
        ("Insurance", "The Carrier maintains carrier's liability insurance of at least EUR "
         "1,000,000 per event and provides a certificate of insurance on request."),
        ("Guarantee", "The Guarantor guarantees the Customer's payment obligations under this "
         "agreement up to EUR 250,000 and waives any requirement that the Carrier first pursue "
         "the Customer."),
        ("Confidentiality", "Each party keeps the other's rates, volumes and customer data "
         "confidential during this agreement and for three years after it ends."),
        ("Term and termination", "This agreement runs for twelve months from the effective date "
         "and renews for successive twelve-month terms unless a party gives sixty days' written "
         "notice. Either party may terminate at once for a material breach not cured within "
         "thirty days of notice."),
        ("Governing law", "This agreement is governed by the laws of the Netherlands. The courts "
         "of Rotterdam have exclusive jurisdiction over any dispute arising from it."),
    ]
    initials = {"type": "view", "properties": {"fixed": True, "style": {
        "position": "absolute", "bottom": 26, "left": 72, "right": 56, "flexDirection": "row",
        "alignItems": "flex-end", "gap": 10, "paddingTop": 8, "borderTopWidth": 0.75,
        "borderTopColor": LINE}}, "children": [
            view({"flex": 1},
                 text("QF-MSA-2026-118 · Freight services agreement", fontSize=7.5, color=MUTED),
                 node("text", {"pageNumberText": "Page {pageNumber} of {totalPages}",
                               "style": {"fontSize": 7.5, "color": MUTED, "marginTop": 2}}, "")),
            text("INITIALS", fontSize=6.5, letterSpacing=1, color=MUTED, fontWeight=700,
                 marginBottom=14),
            *[view({"alignItems": "center"},
                   node("view", {"id": f"init-{i}", "style": {
                       "width": 52, "height": 26, "borderWidth": 0.75, "borderColor": "#b9c2bf",
                       "borderStyle": "dashed", "borderRadius": 3}}),
                   text(role, fontSize=6.5, color=MUTED, marginTop=2))
              for i, (_, _, _, _, role) in enumerate(SIGNERS, 1)],
        ]}

    def party(role, company, person, title):
        return view({"flex": 1, "padding": 9, "backgroundColor": "#f6f7f6",
                     "borderTopWidth": 2, "borderTopColor": ORANGE},
                    text(role.upper(), fontSize=6.5, letterSpacing=1, color=ORANGE, fontWeight=700),
                    text(company, fontWeight=700, fontSize=9.5, marginTop=3),
                    text(f"{person}, {title}", fontSize=8, color=MUTED, marginTop=1))

    def signature_row(i, signer):
        _, name, title, company, role = signer
        return view({"flexDirection": "row", "gap": 18, "paddingVertical": 14,
                     "borderBottomWidth": 0.75, "borderBottomColor": LINE},
            view({"width": 18, "height": 18, "borderRadius": 9, "backgroundColor": INK,
                  "alignItems": "center", "justifyContent": "center", "marginTop": 2},
                 text(str(i), color="#ffffff", fontWeight=700, fontSize=8.5)),
            view({"width": 230},
                 node("view", {"id": f"sig-{i}", "style": {"width": 230, "height": 62}}),
                 view({"borderTopWidth": 1, "borderTopColor": INK, "paddingTop": 3},
                      text(f"Signature of the {role.lower()}", fontSize=7, color=MUTED))),
            view({"flex": 1, "paddingTop": 6},
                 text(role.upper(), fontSize=6.5, letterSpacing=1, color=ORANGE, fontWeight=700),
                 text(name, fontWeight=700, fontSize=11, marginTop=2),
                 text(title, fontSize=8.5, color=MUTED),
                 text(company, fontSize=8.5, color=MUTED),
                 text(f"Signs {['first', 'second', 'third'][i - 1]}", fontSize=7.5, color=MUTED,
                      marginTop=4)))

    page = node("page", {"size": "A4", "style": {
        "paddingTop": 52, "paddingBottom": 78, "paddingLeft": 72, "paddingRight": 56,
        "fontFamily": FONT, "fontSize": 9.5, "lineHeight": 1.45, "color": INK}},
        initials,
        view({"flexDirection": "row", "alignItems": "center", "gap": 8},
             node("svg", {"src": LOGO, "style": {"width": 22, "height": 22}}),
             text("Quayside Freight", fontWeight=700, fontSize=11), view({"flex": 1}),
             text("Agreement QF-MSA-2026-118", fontSize=8.5, color=MUTED)),
        text("Freight services agreement", fontSize=24, fontWeight=700, letterSpacing=-0.5,
             marginTop=22),
        text("Effective 1 December 2026, between the three parties below.", color=MUTED,
             fontSize=10.5, marginTop=3, marginBottom=12),
        view({"flexDirection": "row", "gap": 8},
             *[party(role, company, name, title) for _, name, title, company, role in SIGNERS]),
        *[view({"flexDirection": "row", "gap": 10, "marginTop": 9},
               text(f"{i}.", fontWeight=700, color=ORANGE, width=16),
               view({"flex": 1}, text(t, fontWeight=700), text(b, marginTop=1)))
          for i, (t, b) in enumerate(clauses, 1)],
        text("Signatures", fontSize=18, fontWeight=700, marginTop=20) | {"properties": {
            "keepWithNext": True,
            "style": {"fontSize": 18, "fontWeight": 700, "marginTop": 20}}},
        text("Each party signs below and initials every page. PressJet records each acceptance, "
             "draws the marks, then certifies the whole PDF once with Quayside Freight's "
             "certificate and issues a signed evidence file.", color=MUTED, marginTop=4,
             marginBottom=8),
        *[signature_row(i, signer) for i, signer in enumerate(SIGNERS, 1)],
        view({"flexDirection": "row", "gap": 16, "alignItems": "center", "marginTop": 22,
              "padding": 14, "backgroundColor": CREAM, "borderRadius": 8},
             node("svg", {"src": SEAL, "alt": "Certification seal", "style": {"width": 64, "height": 64}}),
             view({"flex": 1},
                  text("CERTIFIED BY QUAYSIDE FREIGHT B.V.", fontSize=7, letterSpacing=1,
                       color=ORANGE, fontWeight=700),
                  text("Sealed with a PAdES certification signature", fontWeight=700,
                       fontSize=11, marginTop=2),
                  text("One certification by the organisation's certificate covers the whole PDF "
                       "and every mark on it; any later change breaks it. A CMS-signed evidence "
                       "file records each acceptance: name, time, IP address, consent text and "
                       "the SHA-256 of the PDF each party reviewed.", fontSize=8.5, color=MUTED,
                       marginTop=3))),
    )
    return edge_code({"type": "document", "properties": {
        "title": "Freight services agreement QF-MSA-2026-118", "lang": "en"},
        "children": [page]}, "QF-MSA-2026-118", "left", 72)



# Pen signatures for the contract: a cursive-like stroke drawn as a variable-width polyline.


def _catmull(points, steps=14):
    out = []
    pts = [points[0]] + points + [points[-1]]
    for i in range(1, len(pts) - 2):
        p0, p1, p2, p3 = pts[i - 1], pts[i], pts[i + 1], pts[i + 2]
        for s in range(steps):
            t = s / steps
            t2, t3 = t * t, t * t * t
            out.append(tuple(0.5 * ((2 * p1[k]) + (-p0[k] + p2[k]) * t
                                    + (2 * p0[k] - 5 * p1[k] + 4 * p2[k] - p3[k]) * t2
                                    + (-p0[k] + 3 * p1[k] - 3 * p2[k] + p3[k]) * t3) for k in range(2)))
    out.append(points[-1])
    return out


def _fit(strokes, width, height, pad=0.06):
    xs = [p[0] for s in strokes for p in s]; ys = [p[1] for s in strokes for p in s]
    w, h = max(xs) - min(xs), max(ys) - min(ys)
    k = min(width * (1 - 2 * pad) / w, height * (1 - 2 * pad) / h)
    ox = (width - w * k) / 2 - min(xs) * k; oy = (height - h * k) / 2 - min(ys) * k
    return [[(x * k + ox, y * k + oy) for x, y in s] for s in strokes], k


def _ink(draw, curve, scale, k, base_w):
    n = len(curve)
    for i in range(n - 1):
        p = math.sin(math.pi * i / max(1, n - 1)) ** 0.6
        w = (0.55 + 0.9 * p) * base_w * k * scale
        a = (curve[i][0] * scale, curve[i][1] * scale)
        b = (curve[i + 1][0] * scale, curve[i + 1][1] * scale)
        draw.line([a, b], fill=(22, 38, 112, 255), width=max(1, round(w)))
        draw.ellipse([b[0] - w / 2, b[1] - w / 2, b[0] + w / 2, b[1] + w / 2], fill=(22, 38, 112, 255))


def _word(rng, x, base, letters, height, slant):
    """Control points for one handwritten word: a capital loop, then lower-case humps and loops."""
    pts = []
    # Capital: tall loop.
    cap = height * rng.uniform(1.8, 2.4)
    variant = rng.randrange(3)
    if variant == 0:    # looped capital
        pts += [(x, base), (x + 4, base - cap * 0.6), (x + 10, base - cap), (x + 16, base - cap * 0.7),
                (x + 8, base - cap * 0.35), (x + 2, base - cap * 0.55), (x + 14, base)]
    elif variant == 1:  # tall stroke with a bowl (D, P, J)
        pts += [(x + 2, base + 4), (x + 6, base - cap), (x + 20, base - cap * 0.75),
                (x + 18, base - cap * 0.2), (x + 4, base - cap * 0.1), (x + 16, base)]
    else:               # double hump (M, W, K)
        pts += [(x, base), (x + 5, base - cap), (x + 9, base - cap * 0.3), (x + 14, base - cap * 0.9),
                (x + 18, base - cap * 0.2), (x + 20, base)]
    x += 18
    for _ in range(letters):
        kind = rng.random()
        w = rng.uniform(7, 11)
        if kind < 0.22:      # ascender loop (l, b, h)
            pts += [(x + w * 0.3, base - height * 2.1), (x + w * 0.1, base - height * 1.6),
                    (x + w * 0.6, base), ]
        elif kind < 0.36:    # descender loop (g, y, j)
            pts += [(x + w * 0.4, base - height), (x + w * 0.6, base + height * 1.1),
                    (x + w * 0.2, base + height * 0.9), (x + w * 0.8, base - height * 0.2)]
        else:                # hump (n, m, u, e)
            pts += [(x + w * 0.35, base - height * rng.uniform(0.85, 1.15)), (x + w * 0.75, base)]
        x += w
    return [(px - (base - py) * slant, py) for px, py in pts], x


def signature_png(name, seed, width=420, height=130, ink=(22, 38, 112)):
    rng = random.Random(seed)
    scale = 3
    img = Image.new("RGBA", (width * scale, height * scale), (255, 255, 255, 0))
    draw = ImageDraw.Draw(img)
    words = name.split()
    x, base = 14.0, height * 0.62
    strokes = []
    for i, word in enumerate(words):
        letters = max(2, min(len(word) - 1, 7 if i == len(words) - 1 else 3))
        pts, x = _word(rng, x, base + rng.uniform(-3, 3), letters, rng.uniform(13, 16), 0.32)
        strokes.append(pts)
        x += rng.uniform(10, 16)
    # Flourish under the name.
    end = x
    strokes.append([(end - 6, base - 10), (end + 6, base + 6), (end - 30, base + 20),
                    (width * 0.25, base + 16), (16, base + 22)])
    fitted, k = _fit([_catmull(pts) for pts in strokes], width, height)
    for curve in fitted:
        _ink(draw, curve, scale, k, 1.6)
    img = img.filter(ImageFilter.GaussianBlur(0.6)).resize((width, height), Image.LANCZOS)
    buf = io.BytesIO()
    img.save(buf, "PNG", optimize=True)
    return buf.getvalue()


def initials_png(initials, seed, width=150, height=70, ink=(22, 38, 112)):
    rng = random.Random(seed)
    scale = 3
    img = Image.new("RGBA", (width * scale, height * scale), (255, 255, 255, 0))
    draw = ImageDraw.Draw(img)
    x, base = 12.0, height * 0.7
    pts = []
    for ch in initials:
        word, x = _word(rng, x, base, 1, 12, 0.35)
        pts += word
        x += 6
    pts += [(x + 4, base - 6), (x - 10, base + 8), (12, base + 6)]
    fitted, k = _fit([_catmull(pts)], width, height, 0.1)
    _ink(draw, fitted[0], scale, k, 1.5)
    img = img.filter(ImageFilter.GaussianBlur(0.6)).resize((width, height), Image.LANCZOS)
    buf = io.BytesIO()
    img.save(buf, "PNG", optimize=True)
    return buf.getvalue()


def seal(SERVER, KEY, INSPECT):
    """Signs contract.pdf as three signers through the Signing API and writes the sealed PDF."""
    SHOWCASE = OUT
    DOC = json.loads((OUT / "contract.json").read_text())
    SIGNER_LOGINS = [
        ("Marta de Vries", "marta@quayside.example", "203.0.113.21"),
        ("Jonas Peeters", "jonas@harborsupply.example", "198.51.100.34"),
        ("Elena Kowalska", "elena@baltictools.example", "192.0.2.57"),
    ]


    def call(route, payload):
        req = urllib.request.Request(f"{SERVER}/v1/signing/{route}", json.dumps(payload).encode(),
                                     {"Authorization": f"Bearer {KEY}", "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                return json.loads(r.read())
        except urllib.error.HTTPError as e:
            sys.exit(f"{route}: {e.code} {e.read()[:800].decode(errors='replace')}")


    def node(nid):
        n = INSPECT["nodes"][str(nid)]
        return DOC if "parent" not in n else node(n["parent"])["children"][n["index"]]


    fields = []
    def walk(boxes, page):
        for b in boxes:
            ident = node(b["id"]).get("properties", {}).get("id", "")
            if ident.startswith(("init-", "sig-")):
                kind, n = ident.split("-")
                fields.append({"role": f"signer-{n}", "mark": "initials" if kind == "init" else "signature",
                               "page": page, "x": round(b["x"] + 2, 2), "y": round(b["y"] + 2, 2),
                               "width": b["width"] - 4, "height": b["height"] - 4})
            walk(b.get("children", []), page)
    for p in INSPECT["pages"]:
        walk(p["boxes"], p["number"])
    print(len(fields), "boxes")

    pdf = (SHOWCASE / "contract.pdf").read_bytes()
    prepared = call("prepare", {"pdf": base64.b64encode(pdf).decode(), "fields": fields})
    opened = call("open", {"revision": prepared["revision"], "recipients": [s[1] for s in SIGNER_LOGINS]})
    envelope = opened["envelope"]
    tokens = {}
    def collect(effects):
        for e in effects:
            if e["kind"] == "invite":
                tokens[e["participantId"]] = e["token"]
    collect(opened["effects"])
    ids = {p["email"]: p["id"] for p in envelope["participants"]}

    images, prior = [], None
    for i, (name, email, ip) in enumerate(SIGNER_LOGINS):
        token = tokens[ids[email]]
        view = call("view", {"envelope": envelope, "token": token})
        sig = signature_png(name, 11 + i * 7)
        ini = initials_png("".join(w[0] for w in name.split() if w[0].isupper()), 5 + i)
        images += [sig, ini]
        decision = {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"],
                    "consentVersion": view["consentVersion"], "consent": True, "action": "accept",
                    "name": name, "initials": "".join(w[0] for w in name.split() if w[0].isupper()),
                    "priorAcceptanceId": prior}
        result = call("decide", {"envelope": envelope, "token": token, "decision": decision,
                                 "client": {"ipAddress": ip, "userAgent": "Mozilla/5.0 (README showcase)"},
                                 "signatureImage": base64.b64encode(sig).decode(),
                                 "initialsImage": base64.b64encode(ini).decode()})
        envelope = result["transition"]["envelope"]
        collect(result["transition"]["effects"])
        prior = result["receipt"]["receiptId"]
        print("accepted", name, prior)

    sealed = call("seal", {"envelope": envelope, "pdf": base64.b64encode(pdf).decode(),
                           "images": [base64.b64encode(x).decode() for x in images]})
    (SHOWCASE / "contract-signed.pdf").write_bytes(base64.b64decode(sealed["pdf"]))
    (SHOWCASE / "contract-signed.evidence.p7m").write_bytes(base64.b64decode(sealed["evidence"]))
    print("sealed", sealed["transition"]["envelope"]["status"])


if len(sys.argv) == 5 and sys.argv[1] == "seal":
    seal(sys.argv[2], sys.argv[3], json.loads(pathlib.Path(sys.argv[4]).read_text()))
else:
    for name, doc in {"report": report(), "label": label(), "contract": contract()}.items():
        (OUT / f"{name}.json").write_text(json.dumps(doc, ensure_ascii=False, indent=1))
        print(name)
