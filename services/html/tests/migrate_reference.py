"""Local, reviewed layout profiles for the two published invoice templates."""

import argparse
import base64
import io
import json
import sys
from pathlib import Path
from xml.etree import ElementTree as ET

from tinyhtml5.parser import HTMLParser

from import_invoice import (
    MAX_BYTES,
    MAX_MARKUP_OPENERS,
    ProfileError,
    compact,
    table_rows,
)

REFERENCES = Path(__file__).with_name("references")


def parse(source, family):
    if len(source) > MAX_BYTES or source.count(b"<") > MAX_MARKUP_OPENERS:
        raise ProfileError("input exceeds the pilot size or markup limit")
    parser = HTMLParser(namespace_html_elements=False)
    try:
        html = source.decode("utf-8")
    except UnicodeDecodeError:
        raise ProfileError("expected UTF-8") from None
    if family == "anvil":
        html = "<!doctype html>" + html  # The publisher ships a body fragment.
    root = parser.parse(io.StringIO(html))
    if parser.errors:
        raise ProfileError(f"invalid HTML at {parser.errors[0][0]}")
    return root


def validate(actual, expected, family, inside_head=False):
    """Only text slots and the reviewed item-row loop may vary after template review."""
    inside_head = inside_head or expected.tag == "head"
    if (
        actual.tag != expected.tag
        or actual.attrib != expected.attrib
        or bool(compact(actual.tail)) != bool(compact(expected.tail))
        or bool(compact(actual.text)) != bool(compact(expected.text))
        or (inside_head and expected.tag != "title" and actual.text != expected.text)
    ):
        raise ProfileError("markup or stylesheet differs from the reviewed template")
    rows = list(expected)
    if family == "anvil" and expected.tag == "tbody" and rows and len(rows[0]) == 4:
        if not len(actual):
            raise ProfileError("empty item list")
        rows = [rows[0]] * len(actual)
    if family == "sparksuite" and any(c.get("class") == "item last" for c in rows):
        first = next(i for i, c in enumerate(rows) if c.get("class") == "item")
        count = len(actual) - first - 1  # One trailing total row.
        if count < 1:
            raise ProfileError("empty item list")
        rows = rows[:first] + [rows[first]] * (count - 1) + rows[-2:]
    if len(actual) != len(rows):
        raise ProfileError("document sections differ from the reviewed template")
    for child, prototype in zip(actual, rows):
        validate(child, prototype, family, inside_head)


def value(cell):
    return compact(" ".join(cell.itertext()))


def node(kind, style, children, **properties):
    return {"type": kind, "properties": {"style": style, **properties}, "children": children}


def text(content, **style):
    return node("text", style, [content])


def image(family, name, width, height):
    # Only profile constants select files. HTML never supplies a path.
    data = base64.b64encode((REFERENCES / family / name).read_bytes()).decode("ascii")
    return node("image", {"width": width, "height": height}, [], src=data)


def table(widths, data, header=None, styles=None):
    """Use the same validated column and header translation as the HTML importer."""
    element = ET.Element("table")
    cols = ET.SubElement(element, "colgroup")
    for width in widths:
        ET.SubElement(cols, "col", style=f"width:{width}%")
    groups = []
    if header is not None:
        groups.append(("thead", [header]))
    groups.append(("tbody", data))
    for tag, records in groups:
        group = ET.SubElement(element, tag)
        for record in records:
            row = ET.SubElement(group, "tr")
            for i, content in enumerate(record):
                cell = ET.SubElement(row, "th" if tag == "thead" else "td")
                if styles:
                    cell.set("style", styles(i, tag == "thead"))
                cell.text = content
    return table_rows(element, [])


def row(children, **style):
    return node("view", {"flexDirection": "row", **style}, children, wrap=False)


def anvil(body):
    counter, _, info, items, payment, footer = body
    # The client spans two source rows; the second address line occupies the right column.
    info_rows = [[value(c) for c in tr] for tr in info[0]]
    info_rows[1].insert(0, "")

    def info_style(i, _):
        align = "left" if i == 0 else "right"
        return f"font-size:10.5pt;padding-top:3pt;padding-bottom:3pt;text-align:{align}"

    def item_style(i, header):
        align = "right" if i >= 2 else "left"
        size, top, bottom = (8, 8, 12) if header else (10.5, 12, 12)
        weight = "bold" if header or i == 3 else "normal"
        return (
            f"text-align:{align};font-size:{size}pt;padding-top:{top}pt;"
            f"padding-bottom:{bottom}pt;font-weight:{weight}"
        )

    grid = table(
        [9, 60, 16, 15],
        [[value(c) for c in tr] for tr in items[1]],
        [value(c).upper() for c in items[0][0]],
        item_style,
    )
    grid["properties"]["style"] = {"marginTop": 52.5, "marginBottom": 52.5}
    payment_row = payment[1][0]

    def payment_style(i, header):
        if header:
            return item_style(i, True)
        return [
            "font-size:8pt",
            "font-size:16pt",
            "font-size:18pt;color:#fb7578;font-weight:bold;text-align:right",
        ][i]

    payment_grid = table(
        [40, 34, 26],
        [
            [value(payment_row[0][0]), value(payment_row[1]), value(payment_row[2])],
            [value(payment_row[0][1]), "", ""],
        ],
        [value(c).upper() for c in payment[0][0]],
        payment_style,
    )
    # Page numbers come from the renderer, including after the item table expands.
    page_label = (
        compact(counter.text) + " {pageNumber} " + compact(counter[0].tail) + " {totalPages}"
    )
    payment_grid["properties"]["style"] = {
        "borderBottomWidth": 1.5,
        "borderBottomColor": "#dddddd",
        "paddingBottom": 12,
    }
    info_table = table([50, 50], info_rows, styles=info_style)
    info_table["children"][0]["children"][0]["properties"]["style"]["fontSize"] = 16
    payment_grid["children"][1]["properties"]["style"]["paddingTop"] = 12
    for grid_with_header in (grid, payment_grid):
        grid_with_header["children"][0]["properties"]["style"].update(
            borderBottomWidth=1.5, borderBottomColor="#dddddd"
        )
    return [
        info_table,
        grid,
        payment_grid,
        row(
            [
                image("anvil", "heart.png", 12, 12),
                text(value(footer[1]), fontSize=12, marginLeft=4),
            ],
            marginTop=26,
        ),
        node(
            "text",
            {"position": "absolute", "left": 51, "bottom": 35, "fontSize": 8},
            [value(footer[0])],
            fixed=True,
        ),
        node(
            "text",
            {"position": "absolute", "right": 51, "bottom": 35, "fontSize": 8},
            [],
            fixed=True,
            pageNumberText=page_label,
        ),
    ], {
        "fontFamily": "Courier",
        "paddingLeft": 51,
        "paddingRight": 51,
        "paddingTop": 107,
        "paddingBottom": 48,
    }


def sparksuite(body):
    rows = list(body[0][0][0])
    _, dates = rows[0][0][0][0][0]
    left, right = rows[1][0][0][0][0]

    def lines(cell, align):
        return node(
            "view",
            {"width": "50%"},
            [
                text(compact(line), fontSize=12, textAlign=align, lineHeight=1.5)
                for line in cell.itertext()
                if compact(line)
            ],
        )

    def prices(i, header):
        align = "right" if i else "left"
        return f"font-size:12pt;text-align:{align};padding-top:6pt;padding-bottom:8pt"

    payment = table([50, 50], [[value(c) for c in rows[3]]], [value(c) for c in rows[2]], prices)
    items = table(
        [50, 50], [[value(c) for c in tr] for tr in rows[5:-1]], [value(c) for c in rows[4]], prices
    )
    items["properties"]["style"] = {"marginTop": 16}
    for grid in (payment, items):
        grid["children"][0]["properties"]["style"]["backgroundColor"] = "#eeeeee"
    for item_row in items["children"][1:-1]:
        item_row["properties"]["style"].update(borderBottomWidth=0.75, borderBottomColor="#eeeeee")
    content = [
        # The reference's automatic table layout resolves the 898 × 106 logo to
        # roughly 13 pt wide (5010 ppi). Preserve its printed size and aspect.
        row(
            [
                node(
                    "view", {"width": "50%"}, [image("sparksuite", "logo.png", 13, 13 * 106 / 898)]
                ),
                lines(dates, "right"),
            ],
            alignItems="center",
        ),
        row([lines(left, "left"), lines(right, "right")], marginTop=31, marginBottom=34),
        payment,
        items,
        text(value(rows[-1]), fontSize=12, textAlign="right", fontWeight="bold"),
    ]
    frame = node("view", {"padding": 25, "borderWidth": 0.75, "borderColor": "#eeeeee"}, content)
    return [frame], {
        "color": "#555555",
        "paddingLeft": 64.25,
        "paddingRight": 65.25,
        "paddingTop": 70.25,
        "paddingBottom": 60,
    }


def migrate(source, family):
    if family not in {"anvil", "sparksuite"}:
        raise ProfileError("unknown invoice profile")
    approved = parse((REFERENCES / family / "invoice.html").read_bytes(), family)
    root = parse(source, family)
    validate(root, approved, family)
    body = root.find("body")
    if family == "anvil":
        children, margins = anvil(body)
    else:
        children, margins = sparksuite(body)
    title = root.findtext("./head/title")
    return {
        "type": "document",
        "properties": {"title": title} if title else {},
        "children": [node("page", margins, children, size="A4")],
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=["anvil", "sparksuite"])
    args = parser.parse_args()
    try:
        doc = migrate(sys.stdin.buffer.read(MAX_BYTES + 1), args.profile)
    except ProfileError as error:
        sys.exit(f"invoice migration: {error}")
    print(json.dumps(doc, ensure_ascii=False))
