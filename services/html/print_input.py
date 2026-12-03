# SPDX-License-Identifier: Apache-2.0
"""Input policy for the local HTML print-layout importer."""

import io
from urllib.parse import urljoin

import tinycss2
from PIL import Image
from weasyprint.urls import FatalURLFetchingError, URLFetcher, URLFetcherResponse

from import_invoice import MAX_BYTES, MAX_MARKUP_OPENERS
from invoice_css import ProfileError

BASE = "https://invoice.invalid/"
TAGS = {
    "html",
    "head",
    "meta",
    "title",
    "style",
    "body",
    "main",
    "article",
    "section",
    "header",
    "footer",
    "address",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "p",
    "div",
    "span",
    "b",
    "strong",
    "br",
    "table",
    "colgroup",
    "col",
    "thead",
    "tfoot",
    "tbody",
    "tr",
    "th",
    "td",
    "img",
}
PROPERTIES = {
    "color",
    "background",
    "background-color",
    "width",
    "height",
    "min-width",
    "max-width",
    "font",
    "font-size",
    "font-weight",
    "font-family",
    "line-height",
    "letter-spacing",
    "text-align",
    "text-transform",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "border",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
    "border-width",
    "border-style",
    "border-color",
    "border-collapse",
    "border-spacing",
    "box-shadow",
    "display",
    "position",
    "top",
    "right",
    "bottom",
    "left",
    "float",
    "vertical-align",
    "align-items",
    "justify-content",
    "flex",
    "flex-direction",
    "break-inside",
    "break-before",
    "break-after",
    "page-break-before",
    "page-break-after",
    "size",
    "content",
    "direction",
}


# Policy refusals (an element, property or value outside the profile) are collected so a
# document is answered with all of them at once; budget refusals stop at the first.
_collected = None


class collecting:
    """Collects the policy refusals raised inside the block and raises them together."""

    def __enter__(self):
        global _collected
        self.previous, _collected = _collected, []
        return self

    def __exit__(self, kind, value, traceback):
        global _collected
        found, _collected = _collected, self.previous
        if kind is None and found:
            unique = list(dict.fromkeys(found))
            raise ProfileError("; ".join(unique[:20]) + (f"; and {len(unique) - 20} more" if len(unique) > 20 else ""))
        return False


def refuse(message):
    """Refuses a policy violation: collected inside `collecting`, raised outside it."""
    if _collected is None:
        raise ProfileError(message)
    _collected.append(message)


class Assets(URLFetcher):
    def __init__(self, images, omissions, pixel_limit=4_000_000):
        super().__init__()
        self.images = {}
        self.omissions = {urljoin(BASE, url) for url in omissions}
        if len(images) + len(self.omissions) > 16 or sum(map(len, images.values())) > 2_000_000:
            raise ProfileError("attachment budget exceeded")
        pixels = 0
        for url, data in images.items():
            key = urljoin(BASE, url)
            if key in self.omissions or key in self.images:
                raise ProfileError("conflicting image attachments")
            with Image.open(io.BytesIO(data), formats=["PNG", "JPEG"]) as image:
                pixels += image.width * image.height
                if pixels > min(pixel_limit, 4_000_000) or image.width > 4096 or image.height > 4096:
                    raise ProfileError("image pixel budget exceeded")
                if getattr(image, "n_frames", 1) != 1 or image.getexif().get(274, 1) != 1:
                    raise ProfileError("expected a static, normally oriented image")
                image.load()
                self.images[key] = data, Image.MIME[image.format]

    def fetch(self, url, headers=None):
        if url in self.omissions:
            return URLFetcherResponse(url, b"", status=404)
        if url not in self.images:
            raise FatalURLFetchingError("resource not attached")
        data, mime = self.images[url]
        return URLFetcherResponse(url, data, {"Content-Type": mime})


def check_size(data, byte_limit=MAX_BYTES, opener_limit=MAX_MARKUP_OPENERS):
    if len(data) > byte_limit or data.count(b"<") > opener_limit:
        raise ProfileError("input exceeds pilot byte or markup budget")
    data.decode("utf-8", errors="strict")


def check_css(source, warnings, declarations=False):
    """Bound CSS before layout and report unsupported declarations even on unused rules."""
    if len(source.encode()) > MAX_BYTES:
        raise ProfileError("stylesheet too large")
    # Bound nesting before passing components to the CSS parser.
    if sum(source.count(c) for c in "({[") > 192:
        raise ProfileError("CSS nesting or rule budget exceeded")
    parse = tinycss2.parse_blocks_contents if declarations else tinycss2.parse_stylesheet

    def inspect(rules, depth=0):
        if depth > 4 or len(rules) > 96:
            raise ProfileError("CSS rule budget exceeded")
        for rule in rules:
            location = f"CSS line {rule.source_line}, column {rule.source_column}"
            if rule.type == "at-rule" and rule.lower_at_keyword not in {
                "media",
                "page",
                "bottom-left",
                "bottom-right",
                "top-left",
                "top-right",
            }:
                refuse(f"{location}: unsupported at-rule")
                continue
            if rule.type in {"at-rule", "qualified-rule"} and rule.content is not None:
                inspect(
                    tinycss2.parse_blocks_contents(
                        rule.content, skip_comments=True, skip_whitespace=True
                    ),
                    depth + 1,
                )
                continue
            if rule.type != "declaration" or rule.lower_name not in PROPERTIES:
                name = getattr(rule, "lower_name", "")
                shown = name if name.isascii() and len(name) <= 32 and name.replace("-", "").isalnum() else ""
                refuse(f"{location}: unsupported CSS property {shown}".rstrip() if shown else f"{location}: unsupported CSS syntax")
                continue
            if rule.lower_name == "box-shadow":
                warnings.add("Decorative box shadows are omitted.")
            value = tinycss2.serialize(rule.value).strip().lower()
            if (
                rule.lower_name == "position"
                and value not in {"static", "relative"}
                and not value.startswith("running(")
            ):
                refuse(f"{location}: unsupported position")
            if rule.lower_name == "text-align" and value == "justify":
                refuse(f"{location}: justified text is unsupported")
            for v in rule.value:
                if v.type not in {
                    "string",
                    "literal",
                    "ident",
                    "hash",
                    "whitespace",
                    "number",
                    "dimension",
                    "percentage",
                    "function",
                }:
                    refuse(f"{location}: unsupported CSS value")
                if v.type == "function" and (
                    v.lower_name not in {"rgb", "rgba", "counter", "element", "running"}
                    or any(
                        a.type not in {"whitespace", "literal", "ident", "number", "percentage"}
                        for a in v.arguments
                    )
                ):
                    refuse(f"{location}: unsupported CSS function")
                if v.type in {"dimension", "number", "percentage"} and not -4096 <= v.value <= 4096:
                    raise ProfileError(f"{location}: numeric CSS limit exceeded")

    inspect(parse(source, skip_comments=True, skip_whitespace=True))


def inspect_tree(root, assets, warnings, cell_limit=1024):
    grid_budget = 0
    stack = [(root, 0)]
    while stack:
        e, depth = stack.pop()
        if depth > 32:
            raise ProfileError("HTML nesting exceeds 32 levels")
        if e.tag not in TAGS:
            refuse(
                "unsupported HTML element"
                + (f" <{e.tag}>" if e.tag.isascii() and e.tag.isalnum() and len(e.tag) < 24 else "")
            )
        attrs = {"style", "class", "id", "lang"}
        attrs |= {
            "img": {"src", "alt", "width", "height"},
            "meta": {"charset"},
            "td": {"rowspan", "colspan"},
            "th": {"rowspan", "colspan", "scope"},
            "table": {"cellpadding", "cellspacing"},
        }.get(e.tag, set())
        if set(e.attrib) - attrs:
            refuse(f"unsupported attribute on <{e.tag}>")
        if e.tag in {"td", "th"}:
            spans = [e.get(k, "1") for k in ("rowspan", "colspan")]
            if any(
                not s.isascii() or not s.isdigit() or len(s) > 2 or not 1 <= int(s) <= 16
                for s in spans
            ):
                raise ProfileError("invalid table span")
            grid_budget += int(spans[0]) * int(spans[1])
            if grid_budget > cell_limit:
                raise ProfileError("logical cell budget exceeded")
        if e.tag == "img":
            key = urljoin(BASE, e.get("src", ""))
            if key not in assets.images and key not in assets.omissions:
                raise ProfileError("image needs a local attachment or an explicit omission")
            if key in assets.omissions:
                warnings.add("An explicitly omitted image is absent.")
        if e.tag == "style":
            check_css(e.text or "", warnings)
        if "style" in e.attrib:
            check_css(e.get("style"), warnings, True)
        stack.extend((child, depth + 1) for child in e)
