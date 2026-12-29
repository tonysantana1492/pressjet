"""Builders for the Pressjet document tree.

Positional arguments are children; properties are keyword-only. Children that are ``None`` or
``False`` are dropped and nested lists or tuples are flattened, so conditional content reads
naturally::

    text("Total: ", amount, is_paid and text("PAID", style={"color": "green"}))

Properties left unset are omitted from the node, never sent as ``null``.
"""

import base64
import math
from collections.abc import Iterator, Sequence
from typing import Any, Literal, TypeAlias, cast

from ._types import (
    AssociatedFile,
    BarcodeFormat,
    BarcodeNode,
    BarcodeProperties,
    BlockNode,
    BlockProperties,
    ChartAxis,
    ChartKind,
    ChartLegend,
    ChartNode,
    ChartPoints,
    ChartProperties,
    ChartSeries,
    Conformance,
    DocumentNode,
    DocumentProperties,
    FieldNode,
    FieldProperties,
    ImageNode,
    ImageProperties,
    MarginContentPart,
    NamedStrings,
    PagedCounterStyle,
    PagedSelection,
    PageGeometry,
    PageNode,
    PageProperties,
    PageSide,
    PageSize,
    QrErrorCorrection,
    Role,
    Style,
    SvgNode,
    SvgProperties,
    TableCell,
    TableColumn,
    TableNode,
    TableProperties,
    TextContent,
    TextNode,
    TextProperties,
    VerificationSettings,
    ViewNode,
    ViewProperties,
)

BinaryData: TypeAlias = bytes | bytearray | memoryview
"""Raw bytes; the SDK encodes them as standard padded base64."""

PageChild: TypeAlias = PageNode | bool | Sequence["PageChild"] | None
"""A page, a skipped value (``None``/``False``), or a nested sequence of them."""

BlockChild: TypeAlias = BlockNode | bool | Sequence["BlockChild"] | None
"""A view, text, image, barcode, svg, table or chart, a skipped value (``None``/``False``), or a
nested sequence of them."""

PageContent: TypeAlias = BlockNode | FieldNode | bool | Sequence["PageContent"] | None

TextChild: TypeAlias = (
    str | int | float | TextNode | ImageNode | bool | Sequence["TextChild"] | None
)
"""A string, a number (made a string), a text span, an inline image, a skipped value, or a
nested sequence of them."""

DEFAULT_PAGE_NUMBER_TEMPLATE = "{pageNumber} / {totalPages}"

_BLOCK_TYPES = frozenset({"view", "text", "image", "barcode", "svg", "table", "chart"})
_TEXT_NODE_TYPES = frozenset({"text", "image"})


def document(
    *pages: PageChild,
    title: str | None = None,
    author: str | None = None,
    lang: str | None = None,
    hyphenation_exceptions: Sequence[str] | None = None,
    created: str | None = None,
    conformance: Conformance | Sequence[Conformance] | None = None,
    verification: VerificationSettings | None = None,
    associated_files: Sequence[AssociatedFile] | None = None,
    factur_x: str | None = None,
) -> DocumentNode:
    """The root node. Holds one or more pages; each page may flow onto several.

    ``lang`` is a language tag such as ``"en"`` or ``"es-MX"`` (needed for PDF/UA-1),
    ``created`` an ISO 8601 date-time (needed for PDF/A-2b), and ``conformance`` one standard or
    a sequence of them, sent as a list. ``verification`` stamps every page with a code that
    ``verify`` reads back, such as ``{"id": "OH-2026-0417"}``. ``hyphenation_exceptions`` lists
    words ``hyphens: "auto"`` breaks only where a ``-`` marks them, such as ``"Press-jet"``.
    """
    properties: DocumentProperties = {}
    if title is not None:
        properties["title"] = title
    if author is not None:
        properties["author"] = author
    if lang is not None:
        properties["lang"] = lang
    if hyphenation_exceptions is not None:
        properties["hyphenationExceptions"] = list(hyphenation_exceptions)
    if created is not None:
        properties["created"] = created
    if conformance is not None:
        properties["conformance"] = (
            conformance if isinstance(conformance, str) else list(conformance)
        )
    if verification is not None:
        properties["verification"] = verification
    if factur_x is not None:
        properties["facturX"] = factur_x
    if associated_files is not None:
        properties["associatedFiles"] = list(associated_files)
    children = [cast(PageNode, node) for node in _nodes(pages, frozenset({"page"}), "document")]
    return {"type": "document", "properties": properties, "children": children}


def page(
    *children: PageContent,
    size: PageSize | None = None,
    style: Style | None = None,
    page_reset: int | None = None,
    page_geometry: list[PageGeometry] | None = None,
) -> PageNode:
    """A page template. Content that does not fit continues on new pages of the same size.

    ``size`` is ``"LETTER"`` (the default), ``"A4"``, ``"LEGAL"`` or ``"A5"``, optionally followed
    by ``landscape`` or ``portrait``, or a width and a height such as ``"210mm 297mm"``.
    """
    properties: PageProperties = {}
    if page_reset is not None:
        properties["pageReset"] = page_reset
    if page_geometry is not None:
        properties["pageGeometry"] = page_geometry
    if size is not None:
        properties["size"] = size
    if style is not None:
        properties["style"] = style
    nodes = [
        cast(BlockNode | FieldNode, item)
        for item in _nodes(children, _BLOCK_TYPES | {"field"}, "page")
    ]
    return {"type": "page", "properties": properties, "children": nodes}


def field(
    kind: Literal["text", "multiline", "checkbox", "dropdown", "listbox"],
    name: str,
    label: str,
    *,
    style: Style,
    value: str | bool | list[str] | None = None,
    options: list[str | dict[str, str | int]] | None = None,
    selected_indices: list[int] | None = None,
    list_rows: list[int | str | None] | None = None,
    multiple: bool | None = None,
    appearance: dict[str, Any] | None = None,
    read_only: bool | None = None,
    required: bool | None = None,
) -> FieldNode:
    """Places an interactive field on a page. Give its style a width and height in points."""
    properties: FieldProperties = {"kind": kind, "name": name, "label": label, "style": style}
    if value is not None:
        properties["value"] = value
    if options is not None:
        properties["options"] = options
    if selected_indices is not None:
        properties["selectedIndices"] = selected_indices
    if list_rows is not None:
        properties["listRows"] = list_rows
    if multiple is not None:
        properties["multiple"] = multiple
    if appearance is not None:
        properties["appearance"] = appearance
    if read_only is not None:
        properties["readOnly"] = read_only
    if required is not None:
        properties["required"] = required
    return {"type": "field", "properties": properties, "children": []}


def view(
    *children: BlockChild,
    style: Style | None = None,
    fixed: bool | None = None,
    hide_on_first_page: bool | None = None,
    wrap: bool | None = None,
    break_: bool | Literal["page"] | None = None,
    keep_together: bool | None = None,
    keep_with_next: bool | None = None,
    role: Role | None = None,
    level: int | None = None,
    lang: str | None = None,
    alt: str | None = None,
    id: str | None = None,
    break_side: PageSide | None = None,
    named_strings: NamedStrings | None = None,
    page_mask: int | None = None,
    running_name: str | None = None,
    running_content: tuple[str, PagedSelection] | None = None,
    running_align: Literal["left", "right", "center", "justify"] | None = None,
    footnote_area: bool | None = None,
    endnote_area: bool | None = None,
) -> ViewNode:
    """A flexbox container, like a ``div``.

    ``fixed`` repeats it on every page the parent spans (``hide_on_first_page=True`` leaves it off
    the first of them, as for a running header from page 2 on), ``wrap=False`` keeps it on one
    page and ``break_=True`` starts it on a new page (``break`` is a Python keyword).
    ``keep_with_next=True`` allows no page break before the next node. ``role``, ``level`` (of a
    heading, 1 to 6) and ``alt`` tag it for PDF/UA; ``lang`` is the language of its text, which
    ``hyphens: "auto"`` divides words by; ``id`` names it in the layout report's
    anchors and as a named destination in the PDF.
    """
    properties: ViewProperties = {}
    if break_side is not None:
        properties["breakSide"] = break_side
    if named_strings is not None:
        properties["namedStrings"] = named_strings
    if page_mask is not None:
        properties["pageMask"] = page_mask
    if running_name is not None:
        properties["runningName"] = running_name
    if running_content is not None:
        properties["runningContent"] = running_content
    if running_align is not None:
        properties["runningAlign"] = running_align
    if footnote_area is not None:
        properties["footnoteArea"] = footnote_area
    if endnote_area is not None:
        properties["endnoteArea"] = endnote_area
    if keep_together is not None:
        properties["keepTogether"] = keep_together
    if level is not None:
        properties["level"] = level
    if lang is not None:
        properties["lang"] = lang
    _set_block_properties(
        properties, style, fixed, hide_on_first_page, wrap, break_, keep_with_next, role, alt, id
    )
    return {"type": "view", "properties": properties, "children": _blocks(children, "view")}


def text(
    *children: TextChild,
    style: Style | None = None,
    fixed: bool | None = None,
    hide_on_first_page: bool | None = None,
    wrap: bool | None = None,
    break_: bool | Literal["page"] | None = None,
    keep_together: bool | None = None,
    keep_with_next: bool | None = None,
    role: Role | None = None,
    level: int | None = None,
    lang: str | None = None,
    alt: str | None = None,
    id: str | None = None,
    href: str | None = None,
    break_side: PageSide | None = None,
    named_strings: NamedStrings | None = None,
    margin_content: list[MarginContentPart] | None = None,
    page_target: str | None = None,
    text_target: str | None = None,
    target_style: PagedCounterStyle | None = None,
    leader: str | None = None,
    footnote_call: str | None = None,
    footnote_block: bool | None = None,
    endnote_reference: bool | None = None,
    inline_middle: bool | None = None,
) -> TextNode:
    """A paragraph. Strings are its text; nested text nodes are spans with their own style.

    ``keep_together=True`` keeps it on one page when it fits; the other properties are as for
    ``view``.
    """
    properties: TextProperties = {}
    if break_side is not None:
        properties["breakSide"] = break_side
    if named_strings is not None:
        properties["namedStrings"] = named_strings
    if margin_content is not None:
        properties["marginContent"] = margin_content
    if page_target is not None:
        properties["pageTarget"] = page_target
    if text_target is not None:
        properties["textTarget"] = text_target
    if target_style is not None:
        properties["targetStyle"] = target_style
    if leader is not None:
        properties["leader"] = leader
    if footnote_call is not None:
        properties["footnoteCall"] = footnote_call
    if footnote_block is not None:
        properties["footnoteBlock"] = footnote_block
    if endnote_reference is not None:
        properties["endnoteReference"] = endnote_reference
    if inline_middle is not None:
        properties["inlineMiddle"] = inline_middle
    if href is not None:
        properties["href"] = href
    if keep_together is not None:
        properties["keepTogether"] = keep_together
    if level is not None:
        properties["level"] = level
    if lang is not None:
        properties["lang"] = lang
    _set_block_properties(
        properties, style, fixed, hide_on_first_page, wrap, break_, keep_with_next, role, alt, id
    )
    return {"type": "text", "properties": properties, "children": list(_text_content(children))}


def image(
    src: BinaryData | str,
    *,
    style: Style | None = None,
    fixed: bool | None = None,
    hide_on_first_page: bool | None = None,
    wrap: bool | None = None,
    break_: bool | Literal["page"] | None = None,
    keep_with_next: bool | None = None,
    role: Role | None = None,
    alt: str | None = None,
    id: str | None = None,
    inline_baseline: bool | None = None,
    href: str | None = None,
    break_side: PageSide | None = None,
    inline_middle: bool | None = None,
    pixel_size: bool | None = None,
) -> ImageNode:
    """A PNG or JPEG image, never split across pages.

    ``src`` is the image's bytes (encoded as base64 here), or a string that is already base64
    or a ``data:`` URL and is passed through unchanged. Images are never fetched from a network.
    ``alt`` is its alternative text. With ``pixel_size`` an image without a width takes the size
    of its file, a CSS pixel for each of its pixels, instead of filling the room. The other
    properties are as for ``view``.
    """
    properties: ImageProperties = {"src": encode_binary(src)}
    if break_side is not None:
        properties["breakSide"] = break_side
    if href is not None:
        properties["href"] = href
    if inline_baseline is not None:
        properties["inlineBaseline"] = inline_baseline
    if inline_middle is not None:
        properties["inlineMiddle"] = inline_middle
    if pixel_size is not None:
        properties["pixelSize"] = pixel_size
    _set_block_properties(
        properties, style, fixed, hide_on_first_page, wrap, break_, keep_with_next, role, alt, id
    )
    return {"type": "image", "properties": properties, "children": []}


def barcode(
    format: BarcodeFormat,
    value: str,
    *,
    error_correction: QrErrorCorrection | int | None = None,
    columns: int | None = None,
    style: Style | None = None,
    fixed: bool | None = None,
    hide_on_first_page: bool | None = None,
    wrap: bool | None = None,
    break_: bool | Literal["page"] | None = None,
    keep_with_next: bool | None = None,
    role: Role | None = None,
    alt: str | None = None,
    id: str | None = None,
    break_side: PageSide | None = None,
) -> BarcodeNode:
    """A QR, PDF417, Data Matrix or Code 128 symbol drawn as vectors, never split across pages.

    ``value`` is what it holds; ``{pageNumber}`` and ``{totalPages}`` are replaced on each page.
    ``error_correction`` is ``"L"``, ``"M"``, ``"Q"`` or ``"H"`` for QR and 0 to 8 for PDF417;
    ``columns`` (1 to 30) sets PDF417's data columns. Without a width or height it takes one point
    per module, and ``style["color"]`` sets the dark modules. ``alt`` is its alternative text
    (``"Barcode"`` when absent); the other properties are as for ``view``.
    """
    properties: BarcodeProperties = {"format": format, "value": value}
    if break_side is not None:
        properties["breakSide"] = break_side
    if error_correction is not None:
        properties["errorCorrection"] = error_correction
    if columns is not None:
        properties["columns"] = columns
    _set_block_properties(
        properties, style, fixed, hide_on_first_page, wrap, break_, keep_with_next, role, alt, id
    )
    return {"type": "barcode", "properties": properties, "children": []}


def svg(
    src: str,
    *,
    style: Style | None = None,
    fixed: bool | None = None,
    hide_on_first_page: bool | None = None,
    wrap: bool | None = None,
    break_: bool | Literal["page"] | None = None,
    keep_with_next: bool | None = None,
    role: Role | None = None,
    alt: str | None = None,
    id: str | None = None,
    href: str | None = None,
    break_side: PageSide | None = None,
    inline_middle: bool | None = None,
) -> SvgNode:
    """Inline SVG markup, kept as vectors in the PDF.

    The engine draws a closed profile: shapes, paths and groups, ``use`` and ``symbol``, clip
    paths, linear and radial gradients with ``spreadMethod="pad"``, style sheets of simple
    selectors, and ``text`` and ``tspan`` set as selectable text. What lies outside it (raster
    images, masks, patterns, filters, markers, scripts, reflected or repeated gradients, text on a
    path) is refused; the document format lists the profile and its budgets. Nothing outside the
    SVG is read. ``alt`` is its alternative text; the other properties are as for ``view``.
    """
    properties: SvgProperties = {"src": src}
    if break_side is not None:
        properties["breakSide"] = break_side
    if href is not None:
        properties["href"] = href
    if inline_middle is not None:
        properties["inlineMiddle"] = inline_middle
    _set_block_properties(
        properties, style, fixed, hide_on_first_page, wrap, break_, keep_with_next, role, alt, id
    )
    return {"type": "svg", "properties": properties, "children": []}


def table(
    columns: Sequence[str | TableColumn],
    rows: Sequence[Sequence[TableCell]] | None = None,
    *,
    style: Style | None = None,
    header_style: Style | None = None,
    row_style: Style | None = None,
    repeat_header: bool | None = None,
    keep_with_next: bool | None = None,
    break_: bool | Literal["page"] | None = None,
    id: str | None = None,
) -> TableNode:
    """A table: a header row that repeats on every page it reaches and rows that never split.

    ``columns`` are 1 to 50 header strings or ``TableColumn`` dicts (``header``, ``width``,
    ``align``, ``style``). Each row lists one cell per column: a string, a number, ``None`` for an
    empty cell, or a block node. ``header_style`` and ``row_style`` apply over the default row
    styles, ``repeat_header=False`` prints the header only on the first page, and the other
    properties are as for ``view``.
    """
    properties: TableProperties = {"columns": list(columns)}
    if rows is not None:
        properties["rows"] = [[_cell(cell) for cell in row] for row in rows]
    if style is not None:
        properties["style"] = style
    if header_style is not None:
        properties["headerStyle"] = header_style
    if row_style is not None:
        properties["rowStyle"] = row_style
    if repeat_header is not None:
        properties["repeatHeader"] = repeat_header
    if keep_with_next is not None:
        properties["keepWithNext"] = keep_with_next
    if break_ is not None:
        properties["break"] = break_
    if id is not None:
        properties["id"] = id
    return {"type": "table", "properties": properties, "children": []}


def chart(
    kind: ChartKind,
    *,
    alt: str | None = None,
    categories: Sequence[str] | None = None,
    series: Sequence[ChartSeries] | None = None,
    points: Sequence[ChartPoints] | None = None,
    stacked: bool | None = None,
    horizontal: bool | None = None,
    legend: ChartLegend | None = None,
    value_labels: bool | None = None,
    grid: bool | None = None,
    data_table: bool | None = None,
    axis: ChartAxis | None = None,
    style: Style | None = None,
    keep_with_next: bool | None = None,
    break_: bool | Literal["page"] | None = None,
    id: str | None = None,
) -> ChartNode:
    """A bar, line, area, pie, donut or scatter chart, drawn as one figure that never splits.

    Give ``series`` (dicts with ``values``, and optionally ``name`` and ``color``) for every kind
    but ``scatter``, and ``points`` (series of ``[x, y]`` pairs) for scatter. ``categories`` name
    each value, or each slice of a pie or donut. Add ``alt`` (and ``data_table=True``) so the chart
    is accessible; ``style`` sets its ``width`` and ``height`` in points.
    """
    properties: ChartProperties = {"kind": kind}
    if alt is not None:
        properties["alt"] = alt
    if categories is not None:
        properties["categories"] = list(categories)
    if series is not None:
        properties["series"] = [{**item, "values": list(item["values"])} for item in series]
    if points is not None:
        properties["points"] = [
            {**item, "values": [list(point) for point in item["values"]]} for item in points
        ]
    if stacked is not None:
        properties["stacked"] = stacked
    if horizontal is not None:
        properties["horizontal"] = horizontal
    if legend is not None:
        properties["legend"] = legend
    if value_labels is not None:
        properties["valueLabels"] = value_labels
    if grid is not None:
        properties["grid"] = grid
    if data_table is not None:
        properties["dataTable"] = data_table
    if axis is not None:
        properties["axis"] = axis
    if style is not None:
        properties["style"] = style
    if keep_with_next is not None:
        properties["keepWithNext"] = keep_with_next
    if break_ is not None:
        properties["break"] = break_
    if id is not None:
        properties["id"] = id
    return {"type": "chart", "properties": properties, "children": []}


def page_number(
    template: str = DEFAULT_PAGE_NUMBER_TEMPLATE,
    *,
    style: Style | None = None,
    fixed: bool = True,
    hide_on_first_page: bool | None = None,
) -> TextNode:
    """A text node showing the page number; ``{pageNumber}`` and ``{totalPages}`` are filled in.

    It is ``fixed`` by default so it repeats on every page; ``hide_on_first_page=True`` leaves it
    off the first page.
    """
    properties: TextProperties = {"fixed": fixed, "pageNumberText": template}
    if hide_on_first_page is not None:
        properties["hideOnFirstPage"] = hide_on_first_page
    if style is not None:
        properties["style"] = style
    return {"type": "text", "properties": properties, "children": []}


def encode_binary(data: BinaryData | str) -> str:
    """Standard padded base64 for bytes; a string is returned unchanged."""
    if isinstance(data, str):
        return data
    if isinstance(data, (bytes, bytearray, memoryview)):
        return base64.b64encode(data).decode("ascii")
    raise TypeError(f"expected bytes or a base64 string, got {type(data).__name__}")


def _set_block_properties(
    properties: BlockProperties,
    style: Style | None,
    fixed: bool | None,
    hide_on_first_page: bool | None,
    wrap: bool | None,
    break_: bool | Literal["page"] | None,
    keep_with_next: bool | None,
    role: Role | None,
    alt: str | None,
    id: str | None,
) -> None:
    if fixed is not None:
        properties["fixed"] = fixed
    if hide_on_first_page is not None:
        properties["hideOnFirstPage"] = hide_on_first_page
    if wrap is not None:
        properties["wrap"] = wrap
    if break_ is not None:
        properties["break"] = break_
    if keep_with_next is not None:
        properties["keepWithNext"] = keep_with_next
    if role is not None:
        properties["role"] = role
    if alt is not None:
        properties["alt"] = alt
    if id is not None:
        properties["id"] = id
    if style is not None:
        properties["style"] = style


def _blocks(children: Sequence[BlockChild], parent: str) -> list[BlockNode]:
    return [cast(BlockNode, node) for node in _nodes(children, _BLOCK_TYPES, parent)]


def _cell(cell: TableCell) -> TableCell:
    if cell is None or (isinstance(cell, (str, int, float)) and not isinstance(cell, bool)):
        return cell
    return cast(BlockNode, _node(cell, _BLOCK_TYPES, "table cell"))


def _text_content(children: Sequence[TextChild]) -> Iterator[TextContent]:
    for child in _flatten(children):
        if isinstance(child, str):
            yield child
        elif isinstance(child, (int, float)):
            yield _number_text(child)
        else:
            yield cast(TextContent, _node(child, _TEXT_NODE_TYPES, "text"))


def _nodes(children: Sequence[object], allowed: frozenset[str], parent: str) -> Iterator[object]:
    for child in _flatten(children):
        yield _node(child, allowed, parent)


def _node(child: object, allowed: frozenset[str], parent: str) -> object:
    if isinstance(child, dict) and child.get("type") in allowed:
        return child
    kinds = ", ".join(sorted(allowed))
    raise TypeError(f"a {parent} holds {kinds} nodes, got {_describe(child)}")


def _flatten(children: Sequence[object]) -> Iterator[object]:
    for child in children:
        if child is None or child is False:
            continue
        if child is True:
            raise TypeError("True is not a valid child; use None or False to skip a child")
        if isinstance(child, Sequence) and not isinstance(child, (str, bytes, bytearray)):
            yield from _flatten(child)
        else:
            yield child


def _number_text(value: int | float) -> str:
    integral = isinstance(value, float) and math.isfinite(value) and value.is_integer()
    if integral and abs(value) < 1e21:
        return str(int(value))
    return str(value)


def _describe(value: object) -> str:
    if isinstance(value, dict):
        return f"a {value.get('type')!r} node" if "type" in value else "a dict without a type"
    if isinstance(value, str):
        return f"the string {value[:40]!r}"
    return type(value).__name__
