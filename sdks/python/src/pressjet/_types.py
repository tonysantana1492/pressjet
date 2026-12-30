"""Typed shapes of the Pressjet document format (``spec/document.schema.json``).

Every node is a plain ``dict`` of the shape ``{"type", "properties", "children"}`` that
``json.dumps`` serializes to the schema without further work. Keys keep the schema's camelCase.
"""

from typing import Any, Literal, NotRequired, Required, TypeAlias, TypedDict

Length: TypeAlias = float | str
"""Points as a number, or a string such as ``"12pt"``, ``"1in"``, ``"50%"`` or ``"auto"``."""

Color = str
"""A CSS color: name, ``#rgb``, ``#rrggbb``, ``#rrggbbaa``, ``rgb()``, ``rgba()``, ``hsl()``."""

Spacing: TypeAlias = float | str
"""A number of points, or one to four lengths separated by spaces in CSS order."""

BuiltInFontFamily = Literal["Helvetica", "Times-Roman", "Courier", "Archivo"]
"""The families every server embeds."""

FontFamily: TypeAlias = BuiltInFontFamily | str
"""A family or a CSS-style list such as ``"Brand, Archivo, sans-serif"``; the first available
wins. Besides the built-in families: ``sans-serif``, ``serif``, ``monospace``, a family installed
on the server, or one sent in the request's ``fonts``."""

FontStyle = Literal["normal", "italic", "oblique"]
FontWeightName = Literal[
    "thin",
    "hairline",
    "ultralight",
    "extralight",
    "light",
    "normal",
    "medium",
    "semibold",
    "demibold",
    "bold",
    "ultrabold",
    "extrabold",
    "heavy",
    "black",
]
PageSizeName = Literal["LETTER", "A4", "LEGAL", "A5"]

PageSize: TypeAlias = PageSizeName | str
"""A named size, optionally followed by an orientation (``"A4 landscape"``,
``"LETTER portrait"``), or a width and a height with units (``"210mm 297mm"``)."""

BorderStyle = Literal[
    "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset", "none", "hidden"
]

Conformance = Literal["pdf-a-2b", "pdf-a-3b", "pdf-a-4", "pdf-a-4f", "pdf-ua-1", "pdf-ua-2"]
"""A standard the PDF is written to and validated against."""

Role = Literal[
    "heading",
    "paragraph",
    "list",
    "listItem",
    "label",
    "listBody",
    "table",
    "tableHead",
    "tableBody",
    "row",
    "headerCell",
    "cell",
    "figure",
    "caption",
    "section",
    "quote",
    "note",
    "endnote",
    "artifact",
]
"""A node's place in the logical structure of a tagged (PDF/UA) document; ``artifact`` leaves
decoration out of it."""

BarcodeFormat = Literal["qr", "pdf417", "datamatrix", "code128"]
"""A barcode's symbology. ``code128`` holds printable ASCII only."""

QrErrorCorrection = Literal["L", "M", "Q", "H"]
"""QR error correction, from the least (``L``) to the most (``H``); ``M`` by default."""

VerificationFormat = Literal["qr", "pdf417", "datamatrix"]
"""The symbology of a verification code."""

VerificationPosition = Literal[
    "bottom-right",
    "bottom-left",
    "bottom-center",
    "top-right",
    "top-left",
    "left-edge",
    "right-edge",
]
"""Where a verification code goes; the edge positions run it and its caption up the side
margin."""


class Style(TypedDict, total=False):
    """Every style property of ``spec/document.schema.json`` with its allowed values."""

    display: Literal["flex", "block", "grid", "flow-root"]
    """``flex`` (the default) lays children out with flexbox, column first; ``block`` stacks
    them as CSS block flow, where adjoining vertical margins collapse; ``grid`` places them on
    the tracks of ``gridTemplateColumns`` and ``gridTemplateRows``, as a CSS grid that breaks
    across pages between its rows; ``flow-root`` is block flow that holds its floats, grows to
    their bottom and sits beside the floats around it."""
    boxSizing: Literal["border-box", "content-box"]
    """Whether width and height include padding and border (``border-box``, the default)."""
    flex: float | str
    flexDirection: Literal["column", "row", "column-reverse", "row-reverse"]
    flexWrap: Literal["nowrap", "wrap", "wrap-reverse"]
    alignSelf: Literal["auto", "flex-start", "flex-end", "center", "stretch", "baseline"]
    alignItems: Literal["flex-start", "flex-end", "center", "stretch", "baseline"]
    justifyContent: Literal[
        "flex-start", "flex-end", "center", "space-between", "space-around", "space-evenly"
    ]
    gap: float | str
    gridTemplateColumns: list[str]
    """With ``display: "grid"``, the column tracks, at most 256: points (``"120pt"``), a
    percentage, a share (``"1fr"``, never narrower than its items' content), ``"auto"``,
    ``"min-content"``, ``"max-content"``, ``"minmax(0, 1fr)"`` or ``"fit-content(120pt)"``."""
    gridTemplateRows: list[str]
    """The row tracks, written as ``gridTemplateColumns`` writes the columns."""
    gridAutoColumns: str
    """The size of the columns a grid adds past its template, as one track."""
    gridAutoRows: str
    """The size of the rows a grid adds past its template, as one track."""
    gridAutoFlow: Literal["row", "column", "row dense", "column dense"]
    """How a grid places the items not given a place: filling rows (the default) or columns;
    ``dense`` goes back to fill earlier holes."""
    gridColumn: str
    """A grid item's columns: a line (``"2"``, or ``"-1"`` for the last), ``"span 2"``, or
    ``"start / end"`` such as ``"2 / 4"``."""
    gridRow: str
    """A grid item's rows, written as ``gridColumn``."""
    aspectRatio: float
    """The width over the height a box keeps when only one of them is set."""
    width: Length
    height: Length
    maxWidth: Length
    maxHeight: Length
    minWidth: Length
    minHeight: Length
    top: Length
    bottom: Length
    left: Length
    right: Length
    padding: Spacing
    paddingVertical: Spacing
    paddingHorizontal: Spacing
    paddingTop: Length
    paddingBottom: Length
    paddingLeft: Length
    paddingRight: Length
    margin: Spacing
    marginTop: Length
    marginBottom: Length
    marginLeft: Length
    marginRight: Length
    marginVertical: Length
    """Top and bottom margins: one length, or a string of two."""
    marginHorizontal: Length
    """Right and left margins: one length, or a string of two."""
    fontFamily: FontFamily
    fontSize: Length
    fontWeight: float | FontWeightName
    fontStyle: FontStyle
    """``italic`` selects the family's italic face, or slants the upright one when it has none."""
    tabSize: Length
    letterSpacing: Length
    lineHeight: float | str
    """A factor, an absolute length, or ``normal`` for the font's natural line height."""
    textAlignLast: Literal["auto", "left", "right", "center", "justify"]
    verticalAlign: Literal["baseline", "top", "bottom"]
    textAlign: Literal["left", "right", "center", "justify"]
    textDirection: Literal["ltr", "rtl"]
    textWrap: Literal["wrap", "pretty", "balance"]
    """How text breaks into lines: ``wrap`` (the default) fills each line in turn, ``pretty``
    chooses the breaks of a whole paragraph together so no line is left much looser than the
    others, and ``balance`` evens out the lines of a short text such as a heading. Inherited."""
    hyphens: Literal["manual", "auto"]
    """Where words may break across lines: ``manual`` (the default) only at the soft hyphens
    (U+00AD) the text holds, ``auto`` also at the syllables of the text's language (its own
    ``lang``, the nearest view's, or the document's). Inherited."""
    wordSpacing: Length
    """Extra advance of each word separator. Inherited."""
    baselineShift: Length
    """How far a span of text inside a text sits above the baseline of its line; negative lowers
    it, as CSS ``vertical-align`` with a length. The line grows to hold it. Not inherited, but a
    span inside a shifted span moves with it."""
    wordBreak: Literal["normal", "break-all", "keep-all"]
    """``break-all`` breaks between any two letters; ``keep-all`` only between words, CJK text
    included. Inherited."""
    textIndent: Length
    """How far a text's first line moves in: a length or a percentage of the text's width;
    negative hangs it out. Inherited."""
    whiteSpace: Literal["normal", "nowrap"]
    """``nowrap``: lines do not break at the spaces of this text. Inherited."""
    overflowWrap: Literal["normal", "break-word", "anywhere"]
    """Whether a word wider than its line is broken to fit (``break-word``, ``anywhere``; the
    default) or kept whole to overflow its box (``normal``, as in CSS). Inherited."""
    visibility: Literal["visible", "hidden"]
    """Hidden text is left out of the page, so it cannot be copied or found. Inherited, and a
    descendant may set ``visible``."""
    fontFeatureSettings: dict[str, int]
    """OpenType features to switch on or set, by four-character tag: ``{"tnum": 1}`` turns
    tabular figures on, ``{"liga": 0}`` turns ligatures off. At most 16 tags, each from 0 to 99.
    When ``fontVariantNumeric`` names the same tag, this wins. Inherited."""
    fontVariantNumeric: Literal["normal", "tabular-nums", "oldstyle-nums", "slashed-zero"]
    """How digits are drawn: ``tabular-nums`` gives every digit the same width so columns of
    figures line up, ``oldstyle-nums`` sits them on and below the baseline, ``slashed-zero``
    strikes the zero, ``normal`` resets what an ancestor set. Needs a face that has the feature.
    Inherited."""
    maxLines: int
    """The most lines a text node shows, 1 to 1000; the lines past them are left out. Not
    inherited."""
    textOverflow: Literal["clip", "ellipsis"]
    """What marks text that ``maxLines`` cut short: ``clip`` (the default) leaves the lines out,
    ``ellipsis`` ends the last line kept with an ellipsis. Not inherited."""
    textDecoration: str
    """``none``, ``underline``, ``line-through`` or ``underline line-through``; nested text
    inherits it."""
    orphans: int
    """The fewest lines of a paragraph left at the bottom of a page, 1 to 1000 (default 2).
    Inherited."""
    widows: int
    """The fewest lines of a paragraph carried to the top of the next page, 1 to 1000 (default
    2). Inherited."""
    color: Color
    backgroundColor: Color
    backgroundImage: str
    """A CSS ``linear-gradient`` or ``radial-gradient``, up to 1024 characters, painted over
    ``backgroundColor`` inside the same rounded box: ``"linear-gradient(90deg, #0ea5e9, #6366f1)"``.
    It covers the border box. Not inherited."""
    boxShadow: str
    """Up to 4 outer shadows as CSS ``box-shadow``, up to 512 characters, lengths in points:
    ``"0 4pt 12pt rgba(0, 0, 0, 0.25)"``. Blurs run from 0 to 64; ``inset`` is refused. A blurred
    shadow past the document's mask budget is left out and reported as ``shadow_budget``. Not
    inherited."""
    position: Literal["relative", "absolute"]
    float: Literal["none", "left", "right"]
    """Takes the box out of block flow and places it against that side of its parent, as a CSS
    float: beside earlier floats, or below them when it does not fit, and as wide as its content
    without a ``width``. Only a child of a ``block`` or ``flow-root`` view floats."""
    clear: Literal["none", "left", "right", "both"]
    """Moves the box below the earlier floats of that side, or of both."""
    zIndex: int
    """The paint order of a positioned box among its siblings: negative under the flow,
    positive over positioned boxes."""
    borderRadius: Length
    borderBottomLeftRadius: Length
    borderBottomRightRadius: Length
    borderTopRightRadius: Length
    borderTopLeftRadius: Length
    borderWidth: float | str
    borderColor: Color
    borderStyle: BorderStyle
    borderTop: float | str
    """The top border: a width, or ``"<width> <style> <color>"`` such as ``"1 solid #ddd"``."""
    borderRight: float | str
    """The right border: a width, or ``"<width> <style> <color>"``."""
    borderBottom: float | str
    """The bottom border: a width, or ``"<width> <style> <color>"``."""
    borderLeft: float | str
    """The left border: a width, or ``"<width> <style> <color>"``."""
    borderTopWidth: Length
    borderRightWidth: Length
    borderBottomWidth: Length
    borderLeftWidth: Length
    borderTopColor: Color
    borderRightColor: Color
    borderBottomColor: Color
    borderLeftColor: Color
    borderTopStyle: BorderStyle
    borderRightStyle: BorderStyle
    borderBottomStyle: BorderStyle
    borderLeftStyle: BorderStyle
    objectFit: Literal["fill", "contain", "cover", "none", "scale-down"]
    objectPosition: str
    opacity: float
    transform: str
    """``rotate()``, ``scale()``, ``translate()`` and ``skew()`` functions, such as
    ``"rotate(-30deg) scale(1.2)"``, applied when painting about ``transformOrigin``. Layout
    ignores it, as in CSS."""
    transformOrigin: str
    """One or two positions (keywords, lengths or percentages); the centre by default."""


class _VerificationId(TypedDict):
    id: str
    """The document's reference, such as a contract number: 1 to 64 of
    ``A-Z a-z 0-9 _ . : / -``."""


class VerificationSettings(_VerificationId, total=False):
    """A verification code on every page (the document property ``verification``): the
    document id, a digest of the source, the page number and total and, when the server holds a
    verification key, an Ed25519 signature. ``verify`` reads it back."""

    url: str
    """An ``https://`` address of at most 200 characters that a phone camera opens; the code is
    then that url with ``id``, ``v``, ``d``, ``p`` and ``s`` query parameters. Without it the code
    is the text ``PJV1:id:digest:page/total:signature``."""
    format: VerificationFormat
    """``qr`` by default."""
    position: VerificationPosition
    """``bottom-right`` by default."""
    size: float
    """The code's short side in points, 18 to 144 (default 72), reduced when the margin is
    smaller."""
    inset: float
    """Distance from the page edge in points, 0 to 144; by default the code is centred in the
    margin."""
    caption: bool
    """Print the id and page number beside the code (default ``True``)."""


class AssociatedFile(TypedDict):
    name: str
    mediaType: str
    description: str
    relationship: Literal["source", "data", "supplement"]
    base64: str


class DocumentProperties(TypedDict, total=False):
    title: str
    author: str
    lang: str
    """The document's language, such as ``en`` or ``es-MX``. Needed for PDF/UA-1."""
    hyphenationExceptions: list[str]
    """Words ``hyphens: "auto"`` breaks only where a ``-`` marks them, such as ``Press-jet``; a
    word without one is never broken. Up to 256 words of letters, each once."""
    created: str
    """When the document was made, ISO 8601. Needed for PDF/A-2b; the engine reads no clock."""
    conformance: Conformance | list[Conformance]
    """Standards the PDF is written to and validated against."""
    associatedFiles: list[AssociatedFile]
    facturX: str
    verification: VerificationSettings
    """A verification code in the margin of every page; it never covers content."""
    shrinkToFit: bool
    """Draw content wider than its page smaller, by one scale for the whole document and no less
    than two thirds, as Chromium prints it."""
    lineMetrics: Literal["font", "pixel"]
    """How tall lines are: each font's own ascent, descent and line gap (``font``, the default),
    or those rounded to whole CSS pixels, as Chromium sets lines (``pixel``). ``pixel`` also
    allows a line break after a hyphen between a letter or digit and a digit, as Chromium does."""
    splitMinHeight: bool
    """Count the ``minHeight`` of a view or a text once over the pages it spans, as Chromium
    counts ``min-height``: the part after a page break keeps only what the parts before it
    left."""
    splitFlexMargins: bool
    """Split a flex item's margin at a page break, as Chromium does: the part above the break stays
    on the page and the rest starts the next one. Without it, the margin is dropped."""
    pagination: Literal["smart", "chromium"]
    evenColumnShare: bool
    """Make balanced columns as tall as an even share of their content, with the margins at its
    ends, whenever it fits them, as Chromium balances columns. Without it, they are as tall as the
    tallest column that share leaves."""


PageSide = Literal["left", "right"]
PagedSelection = Literal["first", "start", "last", "first-except"]
PagedCounterStyle = Literal[
    "decimal",
    "decimal-leading-zero",
    "lower-roman",
    "upper-roman",
    "lower-alpha",
    "upper-alpha",
    "lower-latin",
    "upper-latin",
]
NamedStrings: TypeAlias = list[tuple[str, str]]


class PageGeometry(TypedDict):
    mask: int
    width: float
    height: float
    padding: tuple[float, float, float, float]


class MarginString(TypedDict):
    string: str
    select: PagedSelection


class MarginCounter(TypedDict):
    counter: Literal["page", "pages"]
    style: NotRequired[PagedCounterStyle]


MarginContentPart: TypeAlias = str | MarginString | MarginCounter


class PageProperties(TypedDict, total=False):
    pageReset: int
    pageGeometry: list[PageGeometry]
    style: Style
    size: PageSize


# "break" is a Python keyword, so these use the functional TypedDict syntax.
BlockProperties = TypedDict(
    "BlockProperties",
    {
        "style": Style,
        "fixed": bool,
        "hideOnFirstPage": bool,
        "wrap": bool,
        "break": bool | Literal["page"],
        "breakSide": PageSide,
        "keepWithNext": bool,
        "role": Role,
        "alt": str,
        "id": str,
    },
    total=False,
)
"""What views, text, images and barcodes share. ``hideOnFirstPage`` (with ``fixed``) leaves the
node off the first page it would repeat on, ``keepWithNext`` allows no page break before the
next node, ``break`` starts the node on a new page (in a view's ``columns``, ``True`` starts the
next column and ``"page"`` the next page), ``alt`` is the alternative text of an image, figure or
barcode, and ``id`` (unique,
matching ``^[A-Za-z0-9_.:-]{1,64}$``) names the node in the layout report's anchors and as a named
destination in the PDF."""


class Columns(TypedDict, total=False):
    """A view's ``columns``: ``count`` columns (1 to 32), or as many at least ``width`` points wide
    as fit, or the smaller of the two; give at least one. ``gap`` is the space between two columns
    in points (one em of the view's ``fontSize`` by default), ``rule`` a line in the middle of
    each gap written as a border (``"1pt solid #999999"``), and ``fill`` ``"balance"`` (the
    default) or ``"auto"``. Columns do not nest."""

    count: int
    width: float
    gap: float
    rule: str
    fill: Literal["balance", "auto"]


class ViewProperties(BlockProperties, total=False):
    namedStrings: NamedStrings
    pageMask: int
    runningName: str
    runningContent: tuple[str, PagedSelection]
    runningAlign: Literal["left", "right", "center", "justify"]
    footnoteArea: bool
    endnoteArea: bool
    pageMargin: bool
    """A box in the page's margin, as a CSS ``@page`` margin box: it keeps the page's own
    geometry when the document shrinks to fit."""
    sharedColumns: bool
    """Children of this view's rows that name a ``sharedColumn`` start at the widest content of
    that column across every row."""
    sharedColumn: int
    """The content-sized column this child of a row sits in, 0 to 255."""
    columnWidth: float
    """The width in points this cell over one column states for its column in an
    ``autoTableColumns`` view, as an HTML cell's width: the column's widest, never less than its
    content's narrowest. Other columns take the room left and give it up first."""
    columnShare: float
    """The part of the table, in percent, such a cell asks for its column instead, as an HTML
    cell's percentage width: above 0 and at most 100."""
    columnSpan: int | Literal["all"]
    """How many columns this table cell (role ``cell`` or ``headerCell``) spans, 1 to 64; on any
    other block, ``"all"`` spans the columns of the ``columns`` view it is in."""
    autoTableColumns: bool
    """Sizes the columns of this view's rows by their narrowest and widest content, as
    Chromium's automatic table layout does."""
    continueText: bool
    """On a wrapping row of text and boxes, starts a text that does not fit beside the item
    before it in the room left on that line, its other lines at the row's edge, as CSS inline
    layout does."""
    repeatAtFoot: bool
    """Repeats this view, written after its parent's content (a table's footer row), under the
    part of the parent on every page, leaving room for it at each page break. Implies ``fixed``."""
    columns: Columns
    """Sets the view's content in columns, as CSS multi-column layout does."""
    keepTogether: bool
    level: int
    """A heading's level, 1 to 6."""
    lang: str
    """The language of the view's text, such as ``es``; ``hyphens: "auto"`` divides words by it."""


class TextProperties(BlockProperties, total=False):
    inlineMiddle: bool
    """On the baseline, sit with its middle half the parent font's x-height above the parent's
    baseline, as CSS ``vertical-align: middle`` places an inline box."""
    namedStrings: NamedStrings
    marginContent: list[MarginContentPart]
    pageTarget: str
    textTarget: str
    targetStyle: PagedCounterStyle
    leader: str
    footnoteCall: str
    footnoteBlock: bool
    endnoteReference: bool
    firstLine: Style
    """A style for the text's first line, as CSS ``::first-line``."""
    sharedColumn: int
    """The content-sized column this child of a row sits in, 0 to 255."""
    columnWidth: float
    """The width in points this cell over one column states for its column in an
    ``autoTableColumns`` view, as an HTML cell's width: the column's widest, never less than its
    content's narrowest. Other columns take the room left and give it up first."""
    columnShare: float
    """The part of the table, in percent, such a cell asks for its column instead, as an HTML
    cell's percentage width: above 0 and at most 100."""
    columnSpan: int | Literal["all"]
    """How many columns this table cell (role ``cell`` or ``headerCell``) spans, 1 to 64; on any
    other block, ``"all"`` spans the columns of the ``columns`` view it is in."""
    href: str
    pageNumberText: str
    keepTogether: bool
    """Keep the paragraph on one page when it fits; taller ones still break."""
    level: int
    """A heading's level, 1 to 6."""
    lang: str
    """The language of the text, such as ``es``; ``hyphens: "auto"`` divides words by it."""


class _ImageSource(TypedDict):
    src: str


class ImageProperties(_ImageSource, BlockProperties, total=False):
    href: str
    inlineBaseline: bool
    pixelSize: bool
    """Without a width, take the size of the file, a CSS pixel for each of its pixels, instead of
    filling the room."""
    inlineMiddle: bool
    """On the baseline, sit with its middle half the parent font's x-height above the parent's
    baseline, as CSS ``vertical-align: middle`` places an inline box."""


class ImageNode(TypedDict):
    type: Literal["image"]
    properties: ImageProperties
    children: list[object]
    """Always empty: images hold no children."""


class _BarcodeSymbol(TypedDict):
    format: BarcodeFormat
    value: str
    """What the code holds, 1 to 4000 characters. ``{pageNumber}`` and ``{totalPages}`` are
    replaced on each page."""


class BarcodeProperties(_BarcodeSymbol, BlockProperties, total=False):
    errorCorrection: QrErrorCorrection | int
    """QR: ``L``, ``M`` (default), ``Q`` or ``H``. PDF417: 0 to 8 (chosen by the data size when
    absent). Other formats refuse it."""
    columns: int
    """PDF417 data columns, 1 to 30; otherwise chosen so the symbol takes the shape of its box."""


class BarcodeNode(TypedDict):
    type: Literal["barcode"]
    properties: BarcodeProperties
    children: list[object]
    """Always empty: barcodes hold no children."""


class _SvgSource(TypedDict):
    src: str
    """SVG markup, up to 128 KB, in the SVG namespace with a viewBox or dimensions."""


class SvgProperties(_SvgSource, BlockProperties, total=False):
    href: str
    inlineMiddle: bool
    """On the baseline, sit with its middle half the parent font's x-height above the parent's
    baseline, as CSS ``vertical-align: middle`` places an inline box."""


class SvgNode(TypedDict):
    type: Literal["svg"]
    properties: SvgProperties
    children: list[object]
    """Always empty: the artwork is in ``src``."""


class TextNode(TypedDict):
    type: Literal["text"]
    properties: TextProperties
    children: list["TextContent"]


TextContent: TypeAlias = str | TextNode | ImageNode
"""What a text node holds: strings, nested text spans and inline images."""


class ViewNode(TypedDict):
    type: Literal["view"]
    properties: ViewProperties
    children: list["BlockNode"]


class TableColumn(TypedDict, total=False):
    header: str
    """The header cell's text. A table whose headers are all empty has no header row."""
    width: float | str
    """Points, or a length such as ``"25mm"`` or ``"20%"``; without one the column takes an equal
    share of what is left."""
    align: Literal["left", "center", "right"]
    style: Style
    """Styles for every cell of the column, header included."""


TableProperties = TypedDict(
    "TableProperties",
    {
        "columns": Required[list[str | TableColumn]],
        "rows": list[list["TableCell"]],
        "style": Style,
        "headerStyle": Style,
        "rowStyle": Style,
        "repeatHeader": bool,
        "keepWithNext": bool,
        "break": bool | Literal["page"],
        "id": str,
    },
    total=False,
)
"""A table's columns (1 to 50, each a header string or a ``TableColumn``) and rows (one cell per
column). ``headerStyle`` and ``rowStyle`` apply over the default row styles; ``repeatHeader=False``
prints the header row only on the table's first page."""


class TableNode(TypedDict):
    type: Literal["table"]
    properties: TableProperties
    children: list[object]
    """Always empty: the content is in the rows."""


ChartKind: TypeAlias = Literal["bar", "line", "area", "pie", "donut", "scatter"]
"""The kind of a chart."""

ChartLegend: TypeAlias = Literal["none", "top", "bottom", "right"]
"""Where a chart's legend goes."""


class ChartSeries(TypedDict, total=False):
    name: str
    """Shown in the legend and heading the series' row of the data table."""
    values: Required[list[float]]
    """One value per category; every value is finite."""
    color: str
    """``#rgb`` or ``#rrggbb``; by default one of the palette's twelve, in order."""


class ChartPoints(TypedDict, total=False):
    name: str
    """Shown in the legend and heading the series' row of the data table."""
    values: Required[list[tuple[float, float] | list[float]]]
    """The ``[x, y]`` points."""
    color: str
    """``#rgb`` or ``#rrggbb``; by default one of the palette's twelve, in order."""


class ChartAxis(TypedDict, total=False):
    minimum: float
    """The value at the axis' start."""
    maximum: float
    """The value at the axis' end."""
    title: str
    """The axis title, such as a unit."""


ChartProperties = TypedDict(
    "ChartProperties",
    {
        "kind": Required[ChartKind],
        "alt": str,
        "categories": list[str],
        "series": list[ChartSeries],
        "points": list[ChartPoints],
        "stacked": bool,
        "horizontal": bool,
        "legend": ChartLegend,
        "valueLabels": bool,
        "grid": bool,
        "dataTable": bool,
        "axis": ChartAxis,
        "style": Style,
        "keepWithNext": bool,
        "break": bool | Literal["page"],
        "id": str,
    },
    total=False,
)
"""A chart's kind and data: ``series`` for every kind but ``scatter``, ``points`` for scatter
(1 to 12 series, up to 2,000 values and 366 categories). ``alt`` is what the chart shows, for
assistive technology; ``dataTable`` adds an invisible table so tagged output carries every number;
``style`` sets ``width`` and ``height`` in points (by default 360 by 200) and ``fontSize``."""


class ChartNode(TypedDict):
    type: Literal["chart"]
    properties: ChartProperties
    children: list[object]
    """Always empty: the data is in ``series`` or ``points``."""


BlockNode: TypeAlias = (
    ViewNode | TextNode | ImageNode | BarcodeNode | SvgNode | TableNode | ChartNode
)
"""What a page or a view holds."""


class _OverlayBox(TypedDict):
    pages: Literal["all"] | list[int]
    width: float
    height: float
    content: BlockNode


class OverlayMark(_OverlayBox, total=False):
    """Content in a box, painted over pages of a PDF: ``pages`` are numbers from 1 or ``"all"``.

    ``x`` and ``y`` are points from the left and top edges of the page as shown, and come
    together; without them the box is centered on each page. The content is centered in the
    box and clipped to it. Fields, links, anchors, page numbers, page breaks and fixed content
    are refused.
    """

    x: float
    y: float


class _TextEdit(TypedDict):
    page: int
    find: str
    replace: str


class TextEdit(_TextEdit, total=False):
    """One change of ``edit_text``: ``find`` becomes ``replace`` on a page, numbered from 1.

    ``find`` is text as ``read_text`` returns it, and case matters. When it is on the page more
    than once, choose with ``occurrence`` (from 1 at the top), ``all`` or ``block``, the ``index``
    of a block. ``align`` is the side of the text that stays in place; ``"auto"`` follows the
    lines around it.
    """

    occurrence: int
    all: bool
    block: int
    align: Literal["auto", "left", "right", "center"]


SignatureLevel = Literal["B-B", "B-T", "B-LT", "B-LTA"]
"""A PAdES baseline level (ETSI EN 319 142-1). Above ``B-B`` the server needs a time-stamp
authority (``PRESSJET_TSA_URL``)."""
SignatureDigest = Literal["SHA-256", "SHA-384", "SHA-512"]
RsaPadding = Literal["pkcs1", "pss"]
RevocationMode = Literal["require", "bestEffort", "off"]
"""How ``validate_signatures`` treats missing revocation data."""
EncryptionPermission = Literal[
    "print",
    "printHighQuality",
    "modify",
    "copy",
    "annotate",
    "fillForms",
    "accessibility",
    "assemble",
]


class _VisibleSignatureBox(TypedDict):
    page: int
    """The page, counted from 1."""
    rect: tuple[float, float, float, float] | list[float]
    """``[left, bottom, right, top]`` in points, in the page's default user space."""


class VisibleSignature(_VisibleSignatureBox, total=False):
    """Where a signature is shown. ``lines`` default to the signer's name and the time."""

    lines: list[str]


class _FieldLockAction(TypedDict):
    action: Literal["all", "include", "exclude"]


class FieldLock(_FieldLockAction, total=False):
    """Form fields a signature locks once applied (FieldMDP)."""

    fields: list[str]


class SignatureValidationReport(TypedDict):
    """The answer of ``validate_signatures``, as the server writes it (camelCase keys). Each
    entry of ``signatures`` has ``field``, ``kind``, ``indication`` (``PASSED``, ``FAILED`` or
    ``INDETERMINATE``), ``level``, ``signer``, ``modifications``, ``errors`` and ``warnings``;
    ``spec/openapi.yaml`` lists every key."""

    valid: bool
    validationTime: str
    signatures: list[dict[str, Any]]


TableCell: TypeAlias = str | int | float | BlockNode | None
"""A table cell: a string, a number, ``None`` for an empty cell, or a node."""


class FieldProperties(TypedDict, total=False):
    kind: Required[Literal["text", "multiline", "checkbox", "dropdown", "listbox"]]
    options: list[str | dict[str, str | int]]
    selectedIndices: list[int]
    listRows: list[int | str | None]
    multiple: bool
    appearance: dict[str, Any]
    name: Required[str]
    label: Required[str]
    style: Required[Style]
    value: str | bool | list[str]
    readOnly: bool
    required: bool
    placeholder: str
    """Drawn in a text field while it is empty; never the field's value."""
    placeholderColor: tuple[float, float, float]
    """The placeholder's RGB colour, 0 to 1 each; grey (#757575) when omitted."""


class FieldNode(TypedDict):
    type: Literal["field"]
    properties: FieldProperties
    children: list[object]


class PageNode(TypedDict):
    type: Literal["page"]
    properties: PageProperties
    children: list[BlockNode | FieldNode]


class DocumentNode(TypedDict):
    type: Literal["document"]
    properties: DocumentProperties
    children: list[PageNode]


class RasterOptions(TypedDict, total=False):
    """Options for ``preview`` and ``rasterize`` (``RasterOptions`` in ``spec/openapi.yaml``)."""

    scale: float
    """Pixels per point, greater than 0 and at most 4. The server default is 1.25."""
    maximumPages: int
    """Rasterize only the first pages; ``total_pages`` still counts all of them."""
    maximumInputPixels: int
    mimeType: Literal["application/pdf", "image/png", "image/jpeg", "image/webp"]
    """What the rasterized bytes hold. The server default is ``application/pdf``."""
    maximumImageDimension: float
    """For an image input, the longest side of the output. The server default is 1600."""


# --- Signing (``/v1/signing/*``) -----------------------------------------------------------
#
# ``Envelope``, ``Revision`` and ``SigningEvent`` are views over the plain ``dict`` the server
# answered. They are opaque: a method that takes one sends back the same value it was given, so
# members this SDK does not know (and ``{}`` where the server wrote an empty object) survive.
# Store them as JSON and load them with ``json.loads``; never rebuild them from their members.


class SigningFieldInput(TypedDict):
    """A box a signer fills, as ``prepare_pdf`` sends it: in points from the top-left of the
    1-based ``page``. ``mark`` is required; the server assigns each field's ``anchorId``."""

    role: str
    mark: Literal["signature", "initials"]
    page: int
    x: float
    y: float
    width: float
    height: float


class SigningField(TypedDict):
    """A box a signer fills, in points from the top-left of the 1-based ``page``, as revisions
    and views return it."""

    role: str
    page: int
    x: float
    y: float
    width: float
    height: float
    mark: NotRequired[Literal["signature", "initials"]]
    anchorId: NotRequired[str]


class Revision(TypedDict, total=False):
    """What ``prepare_template`` and ``prepare_pdf`` fix: the PDF's digest and the fields.
    Opaque; pass it back unchanged."""

    id: str
    pdfSha256: str
    fields: list[dict[str, Any]]
    pages: list[dict[str, Any]]
    seal: dict[str, Any]


class Envelope(TypedDict, total=False):
    """An envelope, the document you keep in your own storage. Opaque; pass it back unchanged."""

    envelopeId: str
    status: str
    version: int
    schemaVersion: int
    createdAt: str
    expiresAt: str
    headHash: str
    tokenKid: str
    revision: Revision
    participants: list[dict[str, Any]]
    final: dict[str, Any]
    seal: dict[str, Any]


class SigningEvent(TypedDict, total=False):
    """One event of an envelope's hash chain. Opaque; pass it back unchanged."""

    seq: int
    type: str
    at: str
    data: dict[str, Any]
    envelopeId: str
    hash: str
    prevHash: str


class Effect(TypedDict, total=False):
    """Something your application still has to do, such as sending an invitation."""

    effectId: Required[str]
    kind: Required[str]
    """``invite``, ``seal`` and so on."""
    participantId: str
    role: str
    email: str
    token: str
    """The invitation token, a secret for its recipient."""


class Decision(TypedDict):
    """What a signer decided. Take ``revisionId``, ``pdfSha256`` and ``consentVersion`` from
    the ``view``."""

    action: Literal["accept", "decline"]
    revisionId: str
    pdfSha256: str
    priorAcceptanceId: str | None
    consent: bool
    name: NotRequired[str]
    initials: NotRequired[str]
    consentVersion: NotRequired[str]


class ClientFacts(TypedDict, total=False):
    """What you know of the signer's connection, recorded in the receipt."""

    ipAddress: str
    userAgent: str


class SignerView(TypedDict, total=False):
    """What the holder of an invitation token sees (``view``)."""

    status: str
    revisionId: str
    pdfSha256: str
    fields: list[dict[str, Any]]
    pages: list[dict[str, Any]]
    role: str
    decision: dict[str, Any] | None
    priorAcceptance: dict[str, Any] | None
    consentVersion: str
    consent: str


class Receipt(TypedDict, total=False):
    """The signer's acceptance or decline, as the server recorded it."""

    receiptId: str
    action: str
    role: str
    name: str
    email: str
    acceptedAt: str
