# SPDX-License-Identifier: Apache-2.0
"""Compile populated print HTML into positioned Pressjet text, images and page boxes."""

import argparse
import base64
import io
import json
import logging
import math
import subprocess
import sys
from contextlib import contextmanager
from functools import lru_cache
from pathlib import Path
from urllib.parse import urljoin

from weasyprint import CSS, HTML
from weasyprint.formatting_structure import boxes

from print_input import (
    BASE,
    MAX_BYTES,
    Assets,
    ProfileError,
    check_css,
    check_size,
    collecting,
    inspect_tree,
)

PT = 0.75
SIZES = {"A4": (595.28, 841.89), "LETTER": (612, 792), "LEGAL": (612, 1008), "A5": (419.53, 595.28)}


def pt(x):
    if not math.isfinite(x) or abs(x) > 12000:
        raise ProfileError("layout coordinate exceeds the pilot range")
    return round(x * PT, 4)


def color(value):
    rgb = value.to("srgb")
    r, g, b = (round(max(0, min(1, v)) * 255) for v in rgb.coordinates)
    return f"rgba({r},{g},{b},{rgb.alpha})"


GENERIC = {"serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui"}
# Families fontconfig deliberately serves with a metric-compatible Liberation face.
METRIC_ALIASES = {
    "helvetica": "liberation sans",
    "arial": "liberation sans",
    "times": "liberation serif",
    "times new roman": "liberation serif",
    "times-roman": "liberation serif",
    "courier": "liberation mono",
    "courier new": "liberation mono",
}


@lru_cache(maxsize=64)
def native_font(families):
    first = families[0] if families else "serif"
    if first.lower() not in GENERIC:
        installed = subprocess.check_output(
            ["fc-match", "--format=%{family}", "--", first], timeout=2, text=True
        )
        served = [name.strip().lower() for name in installed.split(",")]
        if first.lower() not in served and METRIC_ALIASES.get(first.lower()) not in served:
            # Never print in another typeface than the one asked for.
            shown = first if first.isascii() and len(first) <= 48 else "the first family"
            raise ProfileError(f"the font {shown} is not installed in the HTML service")
    found = subprocess.check_output(
        ["fc-match", "--format=%{family}", "--", ",".join(families)], timeout=2, text=True
    )
    try:
        return {
            "Liberation Sans": "Helvetica",
            "Liberation Mono": "Courier",
            "Liberation Serif": "Times-Roman",
        }[found]
    except KeyError:
        raise ProfileError("layout requires a font unavailable in Pressjet") from None


def node(kind, style, children=(), **props):
    return {"type": kind, "properties": {"style": style, **props}, "children": list(children)}


def position(x, y, w, h):
    return {"position": "absolute", "left": pt(x), "top": pt(y), "width": pt(w), "height": pt(h)}


def collapsed_lines(table):
    """Use the resolved CSS grid edges, including header/footer rows in page fragments."""
    vertical, horizontal = table.collapsed_border_grid
    rows = [r for group in table.children for r in group.children]
    if not rows or not table.column_positions:
        return
    xs = [*table.column_positions, table.column_positions[-1] + table.column_widths[-1]]
    ys = [r.position_y for r in rows] + [rows[-1].position_y + rows[-1].height]
    headers = len(table.children[0].children) if table.children[0].is_header else 0
    footers = len(table.children[-1].children) if table.children[-1].is_footer else 0

    def index(y, across):
        if headers and y < headers + int(across):
            return y
        if footers and y >= len(rows) - footers:
            return y + len(vertical) - len(rows)
        return y + (table.skipped_rows - headers if table.skipped_rows else 0)

    for across in (False, True):
        for y in range(len(rows) + int(across)):
            if across and (
                (y == 0 and table.skip_cell_border_top)
                or (y == len(rows) and table.skip_cell_border_bottom)
            ):
                continue
            edges = (horizontal if across else vertical)[index(y, across)]
            for x, (_, (kind, width, c)) in enumerate(edges):
                if not width or not c.alpha:
                    continue
                if kind != "solid":
                    raise ProfileError("unsupported collapsed border style")
                rect = (
                    (xs[x], ys[y] - width / 2, xs[x + 1] - xs[x], width)
                    if across
                    else (xs[x] - width / 2, ys[y], width, ys[y + 1] - ys[y])
                )
                yield node("view", {**position(*rect), "backgroundColor": color(c)})


def paint_box(b, page, assets, budget, children, collapsed):
    if isinstance(b, boxes.TableBox) and b.style["border_collapse"] == "collapse":
        collapsed.extend(collapsed_lines(b))
    if b.style["visibility"] != "visible":
        return
    if isinstance(b, boxes.TextBox):
        size = b.style["font_size"]
        if size <= 0 or not b.text.strip():
            return
        if b.style["direction"] != "ltr" or b.style["font_style"] != "normal":
            raise ProfileError("unsupported text direction or font style")
        # The three native metric-compatible families use a 0.9 em ascent. Give
        # a pre-broken run room to absorb shaping/rounding differences.
        style = position(
            b.position_x,
            b.position_y + b.baseline - 0.9 * size,
            min(page.width * 2, b.width + size * 2),
            b.height + size,
        )
        style.update(
            fontFamily=native_font(tuple(b.style["font_family"])),
            fontSize=pt(size),
            fontWeight=b.style["font_weight"],
            color=color(b.style["color"]),
        )
        spacing = b.style["letter_spacing"]
        if isinstance(spacing, (int, float)):
            style["letterSpacing"] = pt(spacing)
        children.append(node("text", style, [b.text]))
    elif isinstance(b, boxes.ReplacedBox):
        key = urljoin(BASE, b.element.get("src", ""))
        if key not in assets.images:
            raise ProfileError("unsupported generated image")
        data = assets.images[key][0]
        budget["images"] += len(data)
        if budget["images"] > 4_000_000:
            raise ProfileError("page image budget exceeded")
        children.append(
            node(
                "image",
                position(b.content_box_x(), b.content_box_y(), b.width, b.height),
                src=base64.b64encode(data).decode("ascii"),
            )
        )
    elif not isinstance(b, (boxes.TextBox, boxes.LineBox)):
        style = position(
            b.border_box_x(), b.border_box_y(), b.border_width(), b.border_height()
        )
        bg = b.style["background_color"]
        if bg == "currentcolor":
            bg = b.style["color"]
        if bg.alpha:
            style["backgroundColor"] = color(bg)
        if "backgroundColor" in style:
            children.append(node("view", style))
        x, y, w, h = b.border_box_x(), b.border_box_y(), b.border_width(), b.border_height()
        for side in ("top", "bottom", "left", "right"):
            width = getattr(b, f"border_{side}_width")
            kind = b.style[f"border_{side}_style"]
            if width and kind not in {"solid", "hidden", "none"}:
                raise ProfileError("only solid borders can be painted")
            if width and kind == "solid":
                c = b.style[f"border_{side}_color"]
                edge = {
                    "top": (x, y, w, width),
                    "bottom": (x, y + h - width, w, width),
                    "left": (x, y, width, h),
                    "right": (x + w - width, y, width, h),
                }[side]
                fill = position(*edge)
                fill["backgroundColor"] = color(b.style["color"] if c == "currentcolor" else c)
                children.append(node("view", fill))


def page_nodes(page, assets, budget, fragments):
    children = []
    collapsed = []
    count = 0
    for box in page._page_box.descendants():
        fragment = fragments.get(box.element)
        if fragment:
            count += fragment.box_count
            if count > 12001 or len(children) + fragment.node_count > 6000:
                raise ProfileError("page box budget exceeded")
            children.extend(fragment.paint(box.position_y, page))
        else:
            count += 1
            if count > 12001 or len(children) > 6000:
                raise ProfileError("page box budget exceeded")
            paint_box(box, page, assets, budget, children, collapsed)
    size = next(
        (
            n
            for n, (w, h) in SIZES.items()
            if abs(page.width * PT - w) < 0.05 and abs(page.height * PT - h) < 0.05
        ),
        None,
    )
    if size is None:
        raise ProfileError("unsupported physical page size")
    budget["nodes"] += len(children) + len(collapsed)
    if budget["nodes"] > 12000:
        raise ProfileError("document box budget exceeded")
    return node("page", {}, children + collapsed, size=size)


@contextmanager
def css_diagnostics(omissions, decorative_images=()):
    """Stop on invalid print rules even when the layout library normally just logs them."""

    class Diagnostic(logging.Handler):
        def emit(self, record):
            if record.msg.startswith(("Expected a media type", "Invalid media type")):
                query = record.args[0].strip().lower().removeprefix("only ").replace("/**/", " ")
                if query.startswith("screen ") and "," not in query:
                    return
            if record.msg == "Failed to load image at %r: %s" and record.args[0] in omissions:
                return
            if (record.msg == 'Image "%s" has no required alt description'
                    and record.args[0] in decorative_images):
                # The PDF finisher marks explicitly decorative images as artifacts.
                return
            if record.levelno >= logging.WARNING:
                # Log records can contain customer text, stylesheet values or resource URLs.
                raise ProfileError("print layout rejected a resource, selector or CSS value")

    logger = logging.getLogger("weasyprint")
    handler = Diagnostic()
    logger.addHandler(handler)
    try:
        yield
    finally:
        logger.removeHandler(handler)


def layout_html(
    data,
    stylesheets=(),
    images=None,
    omissions=(),
    *,
    byte_limit=MAX_BYTES,
    opener_limit=256,
    cell_limit=1024,
    page_limit=32,
    pixel_limit=4_000_000,
    node_limit=12000,
    font=None,
    row_renderer=None,
    print_parser=None,
):
    check_size(data, byte_limit, opener_limit)
    if len(stylesheets) > 8 or sum(len(s.encode()) for s in stylesheets) > MAX_BYTES:
        raise ProfileError("attached stylesheet budget exceeded")
    assets = Assets(images or {}, omissions, pixel_limit)
    warnings = set()
    doc = print_parser(data, BASE, assets) if print_parser else None
    if doc is None:
        doc = HTML(file_obj=io.BytesIO(data), encoding="utf-8", base_url=BASE, url_fetcher=assets)
    with collecting():
        inspect_tree(doc.etree_element, assets, warnings, cell_limit)
        for source in stylesheets:
            check_css(source, warnings)
    if sum(1 for _ in doc.etree_element.iter()) > node_limit:
        raise ProfileError("document node budget exceeded")
    with css_diagnostics(assets.omissions):
        styles = []
        for source in stylesheets:
            styles.append(CSS(string=source, base_url=BASE, url_fetcher=assets))
        if font is not None:
            styles.append(CSS(string=f'html {{font-family:"{font}"}}'))
        native = row_renderer(doc, styles) if row_renderer and not warnings else None
        if native is None:
            layout = doc.render(stylesheets=styles)
        else:
            layout, fragments = native
            layout.pressjet_fragments = fragments
    if len(layout.pages) > page_limit:
        raise ProfileError("page budget exceeded")
    return doc, layout, assets, warnings


def compile_html(data, stylesheets=(), images=None, omissions=(), **limits):
    doc, layout, assets, warnings = layout_html(data, stylesheets, images, omissions, **limits)
    return document_tree(doc, layout, assets), sorted(warnings)


def document_tree(doc, layout, assets):
    budget = {"nodes": 0, "images": 0}
    fragments = getattr(layout, "pressjet_fragments", {})
    pages = [page_nodes(page, assets, budget, fragments) for page in layout.pages]
    title = doc.etree_element.findtext("head/title")
    tree = {"type": "document", "properties": {"title": title} if title else {}, "children": pages}
    return tree


def read_file(path, limit):
    with Path(path).open("rb") as f:
        data = f.read(limit + 1)
    if len(data) > limit:
        raise ProfileError("attachment too large")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pdf", action="store_true", help="write the finished PDF to stdout")
    parser.add_argument(
        "--pressjet", default="pressjet", help="local Pressjet executable for --pdf"
    )
    parser.add_argument("--css", action="append", default=[])
    parser.add_argument("--image", nargs=2, action="append", default=[], metavar=("URL", "FILE"))
    parser.add_argument("--omit-image", action="append", default=[], metavar="URL")
    args = parser.parse_args()
    if len(args.image) + len(args.omit_image) > 16 or len(args.css) > 8:
        parser.error("too many attachments")
    images = {url: read_file(path, 2_000_000) for url, path in args.image}
    if len(images) != len(args.image):
        parser.error("duplicate attachment")
    tree, warnings = compile_html(
        sys.stdin.buffer.read(MAX_BYTES + 1),
        [read_file(p, MAX_BYTES).decode() for p in args.css],
        images,
        args.omit_image,
    )
    for message in warnings:
        print(message, file=sys.stderr)
    if args.pdf:
        subprocess.run(
            [args.pressjet, "render", "-"], input=json.dumps(tree).encode(), check=True, timeout=25
        )
    else:
        json.dump(tree, sys.stdout, ensure_ascii=False)


if __name__ == "__main__":
    try:
        main()
    except (ProfileError, UnicodeError, OSError, subprocess.SubprocessError) as exc:
        sys.exit(f"HTML import: {exc}")
