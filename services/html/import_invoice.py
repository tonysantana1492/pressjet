# SPDX-License-Identifier: Apache-2.0
"""Convert a small, populated HTML invoice on stdin to a Pressjet document."""

import io
import json
import re
import sys

from tinyhtml5.parser import HTMLParser

from invoice_css import ProfileError, append_rules, declarations

MAX_BYTES = 16_384
MAX_MARKUP_OPENERS = 256
HTML_SPACE = re.compile(r"[ \t\n\f\r]+")
BLOCKS = {"h1", "h2", "p"}


def compact(text):
    return HTML_SPACE.sub(" ", text or "").strip(" ")


def text_style(tag, attributes, rules):
    style = {"marginBottom": 8} if tag in BLOCKS else {}
    if tag == "th":
        style.update(fontWeight="bold", textAlign="center")
    if tag in {"h1", "h2"}:
        style.update(fontSize=20 if tag == "h1" else 16, fontWeight="bold")
    classes = set(HTML_SPACE.split(attributes.get("class", "")))
    for specificity, name, values in rules:
        if (specificity == 0 and name == tag) or (specificity == 1 and name in classes):
            style.update(values)
    style.update(declarations(attributes.get("style", "")))
    return style


def table_rows(table, rules):
    """Map an explicit percentage column grid to one nested, paginating view."""
    if table.attrib or compact(table.text) or compact(table.tail):
        raise ProfileError("unsupported table attributes or mixed content")
    groups = list(table)
    if [g.tag for g in groups] not in (["colgroup", "thead", "tbody"], ["colgroup", "tbody"]):
        raise ProfileError("table needs explicit columns and a body, with an optional header")
    for group in groups:
        if group.attrib or compact(group.text) or compact(group.tail):
            raise ProfileError("unsupported table group attributes or text")
    widths = []
    for column in groups[0]:
        if (
            column.tag != "col"
            or set(column.attrib) != {"style"}
            or len(column)
            or compact(column.text)
            or compact(column.tail)
        ):
            raise ProfileError("expected an explicitly sized column")
        match = re.fullmatch(r" *width *: *([1-9][0-9]?|100)% *;? *", column.get("style"))
        if not match:
            raise ProfileError("expected an integer percentage width")
        widths.append(int(match[1]))
    if not 1 <= len(widths) <= 12 or sum(widths) != 100:
        raise ProfileError("expected up to 12 columns totaling 100 percent")
    rows = []
    for group in groups[1:]:
        header = group.tag == "thead"
        if not len(group) or (header and len(group) != 1):
            raise ProfileError("expected one header row and a nonempty table body")
        for row in group:
            if (
                row.tag != "tr"
                or row.attrib
                or compact(row.text)
                or compact(row.tail)
                or len(row) != len(widths)
            ):
                raise ProfileError("table row does not match the declared grid")
            cells = []
            for cell, width in zip(row, widths):
                if (
                    cell.tag != ("th" if header else "td")
                    or len(cell)
                    or compact(cell.tail)
                    or cell.attrib.keys() - {"style", "class"}
                ):
                    raise ProfileError("unsupported cell content, attributes or span")
                style = text_style(cell.tag, cell.attrib, rules)
                style["width"] = f"{width}%"
                cells.append(
                    {
                        "type": "text",
                        "properties": {"style": style},
                        "children": [compact(cell.text)],
                    }
                )
            properties = {"style": {"flexDirection": "row"}, "wrap": False}
            if header:
                properties["fixed"] = True
            rows.append({"type": "view", "properties": properties, "children": cells})
    return {"type": "view", "properties": {}, "children": rows}


def import_invoice(data):
    if len(data) > MAX_BYTES or data.count(b"<") > MAX_MARKUP_OPENERS:
        raise ProfileError("input exceeds the pilot size or markup limit")
    try:
        source = data.decode("utf-8", errors="strict")
    except UnicodeDecodeError:
        raise ProfileError("expected UTF-8") from None
    parser = HTMLParser(namespace_html_elements=False)
    # A text stream makes a short string unambiguously content, never a filename.
    root = parser.parse(io.StringIO(source))
    if parser.errors:
        (line, column), _, _ = parser.errors[0]
        raise ProfileError(f"HTML parse error at line {line}, column {column}")

    if root.tag != "html" or [e.tag for e in root] != ["head", "body"]:
        raise ProfileError("expected an HTML document with a head and body")
    head, body = root
    if any(e.attrib or compact(e.text) or compact(e.tail) for e in (root, head, body)):
        raise ProfileError("unsupported document attributes or text outside blocks")
    title = None
    rules = []
    for element in head:
        if element.attrib or len(element) or compact(element.tail):
            raise ProfileError("unsupported head markup")
        if element.tag == "title" and title is None:
            title = compact(element.text)
        elif element.tag == "style":
            append_rules(element.text or "", rules)
        else:
            raise ProfileError("expected a title or internal stylesheet")
    rules.sort(key=lambda rule: rule[0])  # Stable sort preserves source order within a priority.

    children = []
    for index, block in enumerate(body, 1):
        if block.tag == "table":
            children.append(table_rows(block, rules))
            continue
        if (
            block.tag not in BLOCKS
            or len(block)
            or compact(block.tail)
            or block.attrib.keys() - {"style", "class"}
        ):
            raise ProfileError(f"unsupported markup at body block {index}")
        try:
            style = text_style(block.tag, block.attrib, rules)
        except ProfileError as error:
            raise ProfileError(f"body block {index}: {error}") from None
        value = compact(block.text)
        if not value:
            raise ProfileError(f"expected text at body block {index}")
        children.append({"type": "text", "properties": {"style": style}, "children": [value]})
    if not children:
        raise ProfileError("expected at least one invoice block")
    page = {
        "type": "page",
        "properties": {"size": "A4", "style": {"padding": 40}},
        "children": children,
    }
    properties = {"title": title} if title is not None else {}
    return {"type": "document", "properties": properties, "children": [page]}


if __name__ == "__main__":
    try:
        document = import_invoice(sys.stdin.buffer.read(MAX_BYTES + 1))
    except ProfileError as error:
        sys.exit(f"invoice import: {error}")
    print(json.dumps(document, ensure_ascii=False))
