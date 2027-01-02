/**
 * Types for the Pressjet document tree (`spec/document.schema.json`), the flow format
 * (`spec/flow.schema.json`) and the HTTP answers (`spec/openapi.yaml`).
 *
 * @module
 */

/** A unit accepted after a number in a {@link Length}. */
export type LengthUnit = "pt" | "in" | "mm" | "cm" | "px" | "rem" | "vw" | "vh" | "%";

/**
 * Points as a number, or a string: a number followed by `pt`, `in`, `mm`, `cm`, `px`, `rem`,
 * `vw`, `vh` or `%`, or `"auto"`. Numbers range from -100000 to 100000.
 */
export type Length = number | "auto" | `${number}` | `${number}${LengthUnit}`;

/** A CSS color: a name, `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()` or `hsl()`. */
export type Color = string;

/** A number, or a CSS shorthand string for properties that take several values. */
export type NumberOrShorthand = number | string;

/** A named font weight. */
export type FontWeightName =
  | "thin"
  | "hairline"
  | "ultralight"
  | "extralight"
  | "light"
  | "normal"
  | "medium"
  | "semibold"
  | "demibold"
  | "bold"
  | "ultrabold"
  | "extrabold"
  | "heavy"
  | "black";

/** A font weight: a number from 1 to 1000, or a name. */
export type FontWeight = number | FontWeightName;

/** The fonts every Pressjet server ships. */
export type FontFamilyName = "Helvetica" | "Times-Roman" | "Courier" | "Archivo";

/**
 * A family or a CSS-style list such as `"Brand, Archivo, sans-serif"`, where the first available
 * wins: a built-in font, `sans-serif`, `serif`, `monospace`, a family installed on the server, or
 * one sent in the request's `fonts`.
 */
export type FontFamily = FontFamilyName | (string & {});

/** The named page sizes. */
export type PageSizeName = "LETTER" | "A4" | "LEGAL" | "A5";

/**
 * A named size, optionally followed by `landscape` or `portrait` (`"A4 landscape"`), or a width
 * and a height with optional units `pt`, `px`, `in`, `cm` or `mm` (`"210mm 297mm"`).
 */
export type PageSize = PageSizeName | `${PageSizeName} ${"landscape" | "portrait"}` | (string & {});

/** A border style. `none` and `hidden` draw no border. */
export type BorderStyle =
  "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" | "none" | "hidden";

/** Lines drawn with text. */
export type TextDecoration = "none" | "underline" | "line-through" | "underline line-through" | (string & {});

/** A standard the PDF is written to and validated against. */
export type PdfStandard = "pdf-a-2b" | "pdf-a-3b" | "pdf-a-4" | "pdf-a-4f" | "pdf-ua-1" | "pdf-ua-2";

export interface AssociatedFile {
  name: string;
  mediaType: string;
  description: string;
  relationship: "source" | "data" | "supplement";
  base64: string;
}

/**
 * A node's place in the logical structure of a tagged (PDF/UA) document. `artifact` leaves
 * decoration out of it.
 */
export type StructureRole =
  | "heading"
  | "paragraph"
  | "list"
  | "listItem"
  | "label"
  | "listBody"
  | "table"
  | "tableHead"
  | "tableBody"
  | "row"
  | "headerCell"
  | "cell"
  | "figure"
  | "caption"
  | "section"
  | "quote"
  | "note"
  | "endnote"
  | "artifact";

/** A heading's level. */
export type HeadingLevel = 1 | 2 | 3 | 4 | 5 | 6;

/** A barcode symbology. `code128` holds printable ASCII only. */
export type BarcodeFormat = "qr" | "pdf417" | "datamatrix" | "code128";

/** A QR code's error correction level, from the lowest (`L`) to the highest (`H`). */
export type QrErrorCorrection = "L" | "M" | "Q" | "H";

/** QR takes a {@link QrErrorCorrection} level; PDF417 takes an integer from 0 to 8. */
export type BarcodeErrorCorrection = QrErrorCorrection | number;

/** The symbologies a verification code may use. */
export type VerificationFormat = "qr" | "pdf417" | "datamatrix";

/** Where the verification code sits. The edge positions run it up the page's side margin. */
export type VerificationPosition =
  "bottom-right" | "bottom-left" | "bottom-center" | "top-right" | "top-left" | "left-edge" | "right-edge";

/**
 * A verification code in the margin of every page: the document id, a digest of the source, the
 * page number and total, and, when the server holds a verification key, an Ed25519 signature.
 * The client's `verify` reads it back. The code is sized to fit the margin, so it never covers
 * content.
 */
export interface VerificationOptions {
  /** The document's reference, such as a contract number: 1 to 64 letters, digits, `_`, `.`, `:`, `/` or `-`. */
  id: string;
  /**
   * Where a phone camera opens the code: an `https://` address of at most 200 characters. The code
   * carries it with `id`, `v`, `d`, `p` and `s` query parameters; without it the code is the text
   * `PJV1:id:digest:page/total:signature`.
   */
  url?: string;
  /** The symbology. Defaults to `qr`. */
  format?: VerificationFormat;
  /** Where the code sits. Defaults to `bottom-right`. */
  position?: VerificationPosition;
  /** The code's short side in points, from 18 to 144, reduced when the margin is smaller. Defaults to 72. */
  size?: number;
  /** Print the id and page number beside the code. Defaults to `true`. */
  caption?: boolean;
  /** Distance from the page edge in points, from 0 to 144; by default the code is centred in the margin. */
  inset?: number;
}

/**
 * The style of a page, view, text, image or barcode. Every property is optional; the server refuses
 * unknown ones. Layout follows flexbox; the default direction is `column`.
 */
export interface Style {
  /**
   * `flex` (the default) lays children out with flexbox, column first; `block` stacks them as
   * CSS block flow, where adjoining vertical margins collapse; `grid` places them on the tracks
   * of `gridTemplateColumns` and `gridTemplateRows`, as a CSS grid that breaks across pages
   * between its rows; `flow-root` is block flow that holds its floats, grows to their bottom and
   * sits beside the floats around it.
   */
  display?: "flex" | "block" | "grid" | "flow-root";
  /** Whether width and height include padding and border (`border-box`, the default). */
  boxSizing?: "border-box" | "content-box";
  /** A number n means grow n, shrink 1, basis 0. Also `"auto"`, `"none"`, `"initial"` or `"<grow> <shrink> <basis>"`. */
  flex?: NumberOrShorthand;
  /** The main axis. Defaults to `"column"`. */
  flexDirection?: "column" | "row" | "column-reverse" | "row-reverse";
  /** Whether children wrap onto new lines. */
  flexWrap?: "nowrap" | "wrap" | "wrap-reverse";
  /** Overrides the parent's `alignItems` for this node. */
  alignSelf?: "auto" | "flex-start" | "flex-end" | "center" | "stretch" | "baseline";
  /** Alignment of children on the cross axis. */
  alignItems?: "flex-start" | "flex-end" | "center" | "stretch" | "baseline";
  /** Distribution of children on the main axis. */
  justifyContent?: "flex-start" | "flex-end" | "center" | "space-between" | "space-around" | "space-evenly";
  /** Row gap, optionally followed by the column gap (`"8 16"`). */
  gap?: NumberOrShorthand;
  /**
   * With `display: "grid"`, the column tracks, at most 256: points (`"120pt"`), a percentage, a
   * share (`"1fr"`, never narrower than its items' content), `"auto"`, `"min-content"`,
   * `"max-content"`, `"minmax(0, 1fr)"` or `"fit-content(120pt)"`.
   */
  gridTemplateColumns?: string[];
  /** The row tracks, written as `gridTemplateColumns` writes the columns. */
  gridTemplateRows?: string[];
  /** The size of the columns a grid adds past its template, as one track. */
  gridAutoColumns?: string;
  /** The size of the rows a grid adds past its template, as one track. */
  gridAutoRows?: string;
  /** How a grid places items not given a place; `dense` goes back to fill earlier holes. */
  gridAutoFlow?: "row" | "column" | "row dense" | "column dense";
  /** A grid item's columns: a line (`"2"`, `"-1"` for the last), `"span 2"`, or `"2 / 4"`. */
  gridColumn?: string;
  /** A grid item's rows, written as `gridColumn`. */
  gridRow?: string;
  /** The width over the height a box keeps when only one of them is set. */
  aspectRatio?: number;
  /** Width. */
  width?: Length;
  /** Height. */
  height?: Length;
  /** Maximum width. */
  maxWidth?: Length;
  /** Maximum height. */
  maxHeight?: Length;
  /** Minimum width. */
  minWidth?: Length;
  /** Minimum height. */
  minHeight?: Length;
  /** Offset from the top, for positioned nodes. */
  top?: Length;
  /** Offset from the bottom, for positioned nodes. */
  bottom?: Length;
  /** Offset from the left, for positioned nodes. */
  left?: Length;
  /** Offset from the right, for positioned nodes. */
  right?: Length;
  /** Space inside the border: a number, or one to four lengths in CSS order (top, right, bottom, left). */
  padding?: NumberOrShorthand;
  /** Top and bottom padding. */
  paddingVertical?: NumberOrShorthand;
  /** Left and right padding. */
  paddingHorizontal?: NumberOrShorthand;
  /** Top padding. */
  paddingTop?: Length;
  /** Bottom padding. */
  paddingBottom?: Length;
  /** Left padding. */
  paddingLeft?: Length;
  /** Right padding. */
  paddingRight?: Length;
  /** Space outside the border: a number, or one to four lengths (which may be `auto`) in CSS order. */
  margin?: NumberOrShorthand;
  /** Top margin. */
  marginTop?: Length;
  /** Bottom margin. */
  marginBottom?: Length;
  /** Left margin. */
  marginLeft?: Length;
  /** Right margin. */
  marginRight?: Length;
  /** Top and bottom margins: one length, or two (`"8 16"`). */
  marginVertical?: NumberOrShorthand;
  /** Right and left margins: one length, or two. */
  marginHorizontal?: NumberOrShorthand;
  /** The font: a family or a list of them, the first available wins. Inherited by descendants. */
  fontFamily?: FontFamily;
  /** The font size. Inherited by descendants. */
  fontSize?: Length;
  /** The font weight. Inherited by descendants. */
  fontWeight?: FontWeight;
  /** `italic` selects the family's italic face, or slants the upright one when it has none. */
  fontStyle?: "normal" | "italic" | "oblique";
  /** Tab stops in spaces or an explicit length. */
  tabSize?: Length;
  /** Extra space between letters. */
  letterSpacing?: Length;
  /** A number multiplies the font size. A length is absolute. `"normal"` restores the font's natural line height. */
  lineHeight?: NumberOrShorthand;
  /** Horizontal alignment of text lines. */
  textAlign?: "left" | "right" | "center" | "justify";
  textAlignLast?: "auto" | "left" | "right" | "center" | "justify";
  verticalAlign?: "baseline" | "top" | "bottom";
  /** Inherited paragraph direction. Omit for automatic direction. */
  textDirection?: "ltr" | "rtl";
  /**
   * How text breaks into lines. `"wrap"` (the default) fills each line in turn, `"pretty"` chooses
   * the breaks of a whole paragraph together so no line is left much looser than the others, and
   * `"balance"` evens out the lines of a short text such as a heading. Inherited.
   */
  textWrap?: "wrap" | "pretty" | "balance";
  /**
   * Where words may break across lines. `"manual"` (the default) only at the soft hyphens
   * (U+00AD) the text holds, `"auto"` also at the syllables of the text's language (its own
   * `lang`, the nearest view's, or the document's). Inherited.
   */
  hyphens?: "manual" | "auto";
  /** Extra advance of each word separator. Inherited. */
  wordSpacing?: Length;
  /** How far a span of text inside a text sits above the baseline of its line; negative lowers it, as CSS `vertical-align` with a length. The line grows to hold it. Not inherited, but a span inside a shifted span moves with it. */
  baselineShift?: Length;
  /** `"break-all"` breaks between any two letters; `"keep-all"` only between words, CJK text included. Inherited. */
  wordBreak?: "normal" | "break-all" | "keep-all";
  /** How far a text's first line moves in: a length or a percentage of its width; negative hangs it out. Inherited. */
  textIndent?: Length;
  /** `"nowrap"`: lines do not break at the spaces of this text. Inherited. */
  whiteSpace?: "normal" | "nowrap";
  /**
   * Whether a word wider than its line is broken to fit (`"break-word"`, `"anywhere"`; the
   * default) or kept whole to overflow its box (`"normal"`, as in CSS). Inherited.
   */
  overflowWrap?: "normal" | "break-word" | "anywhere";
  /** Hidden text is left out of the page, so it cannot be copied or found. Inherited; a descendant may set `"visible"`. */
  visibility?: "visible" | "hidden";
  /**
   * OpenType features to switch on or set, by four-character tag: `{ tnum: 1 }` turns tabular
   * figures on, `{ liga: 0 }` turns ligatures off. At most 16 tags, each from 0 to 99. When
   * `fontVariantNumeric` names the same tag, this wins. Inherited.
   */
  fontFeatureSettings?: Record<string, number>;
  /**
   * How digits are drawn: `"tabular-nums"` gives every digit the same width so columns of figures
   * line up, `"oldstyle-nums"` sits them on and below the baseline, `"slashed-zero"` strikes the
   * zero, `"normal"` resets what an ancestor set. Needs a face that has the feature. Inherited.
   */
  fontVariantNumeric?: "normal" | "tabular-nums" | "oldstyle-nums" | "slashed-zero";
  /**
   * The most lines a text node shows, from 1 to 1000; the lines past them are left out. Not
   * inherited.
   */
  maxLines?: number;
  /**
   * What marks text that `maxLines` cut short: `"clip"` (the default) leaves the lines out,
   * `"ellipsis"` ends the last line kept with an ellipsis. Not inherited.
   */
  textOverflow?: "clip" | "ellipsis";
  /** `none`, `underline`, `line-through`, or both lines. Nested text inherits them. */
  textDecoration?: TextDecoration;
  /** The fewest lines of a paragraph left at the bottom of a page, from 1 to 1000. Defaults to 2. Inherited. */
  orphans?: number;
  /** The fewest lines of a paragraph carried to the top of the next page, from 1 to 1000. Defaults to 2. Inherited. */
  widows?: number;
  /** The text color. Inherited by descendants. */
  color?: Color;
  /** The background color. */
  backgroundColor?: Color;
  /**
   * A CSS `linear-gradient()` or `radial-gradient()`, up to 1024 characters, painted over
   * `backgroundColor` inside the same rounded box: `"linear-gradient(90deg, #0ea5e9, #6366f1)"`.
   * It covers the border box. Not inherited.
   */
  backgroundImage?: string;
  /**
   * Up to 4 outer shadows as CSS `box-shadow`, up to 512 characters, lengths in points:
   * `"0 4pt 12pt rgba(0, 0, 0, 0.25)"`. Blurs run from 0 to 64; `inset` is refused. A blurred
   * shadow past the document's mask budget is left out and reported as `shadow_budget`. Not
   * inherited.
   */
  boxShadow?: string;
  /** `"absolute"` takes the node out of the flow and places it with `top`, `right`, `bottom` and `left`. */
  position?: "relative" | "absolute";
  /**
   * Takes the box out of block flow and places it against that side of its parent, as a CSS
   * float: beside earlier floats, or below them when it does not fit, and as wide as its content
   * without a `width`. Only a child of a `block` or `flow-root` view floats.
   */
  float?: "none" | "left" | "right";
  /** Moves the box below the earlier floats of that side, or of both. */
  clear?: "none" | "left" | "right" | "both";
  /** The paint order of a positioned box among its siblings: negative under the flow, positive over positioned boxes. */
  zIndex?: number;
  /** Corner radius. */
  borderRadius?: Length;
  borderBottomLeftRadius?: Length;
  borderBottomRightRadius?: Length;
  borderTopRightRadius?: Length;
  borderTopLeftRadius?: Length;
  /** A width, or the shorthand `"<width> <style> <color>"`. */
  borderWidth?: NumberOrShorthand;
  /** The border color. */
  borderColor?: Color;
  /** The border style. */
  borderStyle?: BorderStyle;
  /** The top border: a width, or `"<width> <style> <color>"`. */
  borderTop?: NumberOrShorthand;
  /** The right border: a width, or `"<width> <style> <color>"`. */
  borderRight?: NumberOrShorthand;
  /** The bottom border: a width, or `"<width> <style> <color>"`. */
  borderBottom?: NumberOrShorthand;
  /** The left border: a width, or `"<width> <style> <color>"`. */
  borderLeft?: NumberOrShorthand;
  /** Top border width. */
  borderTopWidth?: Length;
  /** Right border width. */
  borderRightWidth?: Length;
  /** Bottom border width. */
  borderBottomWidth?: Length;
  /** Left border width. */
  borderLeftWidth?: Length;
  /** Top border color. */
  borderTopColor?: Color;
  /** Right border color. */
  borderRightColor?: Color;
  /** Bottom border color. */
  borderBottomColor?: Color;
  /** Left border color. */
  borderLeftColor?: Color;
  /** Top border style. */
  borderTopStyle?: BorderStyle;
  /** Right border style. */
  borderRightStyle?: BorderStyle;
  /** Bottom border style. */
  borderBottomStyle?: BorderStyle;
  /** Left border style. */
  borderLeftStyle?: BorderStyle;
  /** How an image fills its box. */
  objectFit?: "fill" | "contain" | "cover" | "none" | "scale-down";
  /** Keywords (`left`, `center`, `right`, `top`, `bottom`) or lengths, horizontal then vertical. */
  objectPosition?: string;
  /** Opacity from 0 to 1. */
  opacity?: number;
  /**
   * `rotate()`, `scale()`, `translate()` and `skew()` functions (`"rotate(-30deg) scale(1.2)"`),
   * applied when painting about `transformOrigin`. Layout ignores it, as in CSS.
   */
  transform?: string;
  /** One or two positions (keywords, lengths or percentages); the centre by default. */
  transformOrigin?: string;
}

/** Properties of the {@link DocumentNode}. */
export interface DocumentProperties {
  /** The PDF title. */
  title?: string;
  /** The PDF author. */
  author?: string;
  /** The document's language, such as `en` or `es-MX`. Needed for PDF/UA-1. */
  lang?: string;
  /** When the document was made, ISO 8601. Needed for PDF/A-2b; the engine reads no clock. */
  created?: string;
  /** The standards the PDF is written to and validated against: one, or both. */
  conformance?: PdfStandard | PdfStandard[];
  /** Factur-X CrossIndustryInvoice XML for PDF/A-3b. */
  facturX?: string;
  /** Draw content wider than its page smaller, by one scale for the whole document and no less than two thirds, as Chromium prints it. */
  shrinkToFit?: boolean;
  /** How tall lines are: each font's own ascent, descent and line gap (`font`, the default), or those rounded to whole CSS pixels, as Chromium sets lines (`pixel`); `pixel` also allows a line break after a hyphen between a letter or digit and a digit, as Chromium does. */
  lineMetrics?: "font" | "pixel";
  /** Count the `minHeight` of a view or a text once over the pages it spans, as Chromium counts `min-height`: the part after a page break keeps only what the parts before it left. */
  splitMinHeight?: boolean;
  /** Split a flex item's margin at a page break, as Chromium does: the part above the break stays on the page and the rest starts the next one. Without it, the margin is dropped. */
  splitFlexMargins?: boolean;
  /** Make balanced columns as tall as an even share of their content, with the margins at its ends, whenever it fits them, as Chromium balances columns. Without it, they are as tall as the tallest column that share leaves. */
  evenColumnShare?: boolean;
  pagination?: "smart" | "chromium";
  /**
   * Words `hyphens: "auto"` breaks only where a `-` marks them, such as `Press-jet`; a word without
   * one is never broken. Up to 256 words of letters, each once.
   */
  hyphenationExceptions?: string[];
  associatedFiles?: AssociatedFile[];
  /** A verification code in the margin of every page. */
  verification?: VerificationOptions;
}

export type PagedSelection = "first" | "start" | "last" | "first-except";

export type PagedCounterStyle =
  | "decimal"
  | "decimal-leading-zero"
  | "lower-roman"
  | "upper-roman"
  | "lower-alpha"
  | "upper-alpha"
  | "lower-latin"
  | "upper-latin";

export type NamedStrings = readonly (readonly [name: string, value: string])[];

export type MarginContentPart =
  | string
  | { string: string; select: PagedSelection }
  | { counter: "page" | "pages"; style?: PagedCounterStyle };

export interface PageGeometry {
  mask: number;
  width: number;
  height: number;
  padding: readonly [top: number, right: number, bottom: number, left: number];
}

/** Properties of a {@link PageNode}. */
export interface PageProperties {
  /** The first logical page number for this page template. */
  pageReset?: number;
  /** Physical dimensions and padding for matching page masks, using the same printable width. */
  pageGeometry?: readonly PageGeometry[];
  /** The page size. */
  size?: PageSize;
  /** The page style; inherited text properties apply to its content. */
  style?: Style;
}

/** Properties shared by views, text, images and barcodes. */
export interface BoxProperties {
  /** Repeat on every page the parent spans (headers, footers). */
  fixed?: boolean;
  /** With `fixed: true`, leave the node off the first page it would repeat on (a running header from page 2 on). */
  hideOnFirstPage?: boolean;
  /** `false` keeps the node on one page, moving it whole to the next. Defaults to `true`. */
  wrap?: boolean;
  /**
   * Start this node on a new page. In a view's `columns`, `true` starts the next column and
   * `"page"` the next page; elsewhere they are the same.
   */
  break?: boolean | "page";
  /** Start this node on a left or right page. */
  breakSide?: "left" | "right";
  /** The node's style. */
  style?: Style;
  /** No page break between this node and the start of the next one (CSS `break-after: avoid`). */
  keepWithNext?: boolean;
  /** The node's place in the logical structure of a tagged (PDF/UA) document. */
  role?: StructureRole;
  /** Alternative text of an image or figure, up to 2000 characters. */
  alt?: string;
  /**
   * A unique name of 1 to 64 letters, digits, `_`, `.`, `:` or `-`. The layout report lists where
   * the node was placed ({@link CheckResult.anchors}), and the PDF carries it as a named destination.
   */
  id?: string;
}

interface TaggedBlockProperties extends BoxProperties {
  namedStrings?: NamedStrings;
  /** Keep the block on one page when it fits. Taller blocks may split. */
  keepTogether?: boolean;
  /** A heading's level. */
  level?: HeadingLevel;
  /** Language of this block or text span. */
  lang?: string;
  /** Which neighboring cells a header describes. */
  headerScope?: "row" | "column" | "both";
  /** Number of columns this tagged cell occupies; on any other block, `"all"` spans the columns of the `columns` view it is in. */
  columnSpan?: number | "all";
  /** Number of rows this tagged cell occupies in the author-supplied layout. */
  rowSpan?: number;
  /** Identifier of this header within its table. */
  tableHeaderId?: string;
  /** Header identifiers associated with this cell in the same table. */
  headers?: readonly string[];
}

/**
 * A view's `columns`: `count` columns, or as many at least `width` points wide as fit, or the
 * smaller of the two; give at least one. Columns do not nest.
 */
export interface Columns {
  /** How many columns, 1 to 32. */
  count?: number;
  /** The narrowest a column may be, in points. */
  width?: number;
  /** The space between two columns, in points; one em of the view's `fontSize` by default. */
  gap?: number;
  /** A line in the middle of each gap, written as a border: `"1pt solid #999999"`, the style solid, dashed, dotted or none. */
  rule?: string;
  /** `"balance"` (the default) makes the columns as equal in height as the content allows; `"auto"` fills each column before the next. */
  fill?: "balance" | "auto";
}

/** Properties of a {@link ViewNode}. */
export interface ViewProperties extends TaggedBlockProperties {
  resizeGrip?: boolean;
  pageMask?: number;
  runningName?: string;
  runningContent?: readonly [name: string, select: PagedSelection];
  runningAlign?: "left" | "right" | "center" | "justify";
  footnoteArea?: boolean;
  endnoteArea?: boolean;
  /** A box in the page's margin, as a CSS `@page` margin box: it keeps the page's geometry when the document shrinks to fit. */
  pageMargin?: boolean;
  /** Children of this view's rows that name a `sharedColumn` start at the widest content of that column across every row. */
  sharedColumns?: boolean;
  /** The content-sized column this child of a row sits in, 0 to 255. */
  sharedColumn?: number;
  /** The width in points this cell over one column states for its column in an `autoTableColumns` view, as an HTML cell's width: the column's widest, never less than its content's narrowest. */
  columnWidth?: number;
  /** The part of the table, in percent, such a cell asks for its column instead, as an HTML cell's percentage width: above 0 and at most 100. */
  columnShare?: number;
  /** Sizes the columns of this view's rows by their narrowest and widest content, as Chromium's automatic table layout does. */
  autoTableColumns?: boolean;
  /** On a wrapping row of text and boxes, starts a text that does not fit beside the item before it in the room left on that line, its other lines at the row's edge, as CSS inline layout does. */
  continueText?: boolean;
  /** Repeats this view, written after its parent's content (a table's footer row), under the part of the parent on every page, leaving room for it at each page break. Implies `fixed`. */
  repeatAtFoot?: boolean;
  /** Sets the view's content in columns, as CSS multi-column layout does. */
  columns?: Columns;
  /** Column tracks for a group of table rows. Requires `wrap: false`. */
  tableColumns?: readonly (number | `${number}pt` | `${number}%`)[];
}

/** Properties of a {@link TextNode}. */
export interface TextProperties extends TaggedBlockProperties {
  resizeGrip?: boolean;
  marginContent?: readonly MarginContentPart[];
  pageTarget?: string;
  textTarget?: string;
  targetStyle?: PagedCounterStyle;
  leader?: string;
  footnoteCall?: string;
  footnoteBlock?: boolean;
  endnoteReference?: boolean;
  /** A style for the text's first line, as CSS `::first-line`. */
  firstLine?: Style;
  /** The content-sized column this child of a row sits in, 0 to 255. */
  sharedColumn?: number;
  /** The width in points this cell over one column states for its column in an `autoTableColumns` view, as an HTML cell's width: the column's widest, never less than its content's narrowest. */
  columnWidth?: number;
  /** The part of the table, in percent, such a cell asks for its column instead, as an HTML cell's percentage width: above 0 and at most 100. */
  columnShare?: number;
  /** Space reserved beside the first lines of the text, in points. */
  floatExclusion?: { side: "left" | "right"; width: number; height: number };
  /** An HTTP(S) URL or a named destination starting with #. */
  href?: string;
  /** Replaces the children with this template; `{pageNumber}` and `{totalPages}` are filled in. */
  pageNumberText?: string;
  /** On the baseline, sit with its middle half the parent font's x-height above the parent's baseline, as CSS `vertical-align: middle` places an inline box. */
  inlineMiddle?: boolean;
}

/** Properties of an {@link ImageNode}. */
export interface ImageProperties extends BoxProperties {
  /** HTTP(S) URL or a named destination starting with `#`. */
  href?: string;
  /** Reserve the parent font's descent after this inline image. */
  inlineBaseline?: boolean;
  /** On the baseline, sit with its middle half the parent font's x-height above the parent's baseline, as CSS `vertical-align: middle` places an inline box. */
  inlineMiddle?: boolean;
  /** Without a width, take the size of the file, a CSS pixel for each of its pixels, instead of filling the room. */
  pixelSize?: boolean;
  /** PNG or JPEG bytes as base64, or a `data:` URL. Never fetched from a network. */
  src: string;
}

/** Properties of an {@link SvgNode}. */
export interface SvgProperties extends BoxProperties {
  /** HTTP(S) URL or a named destination starting with `#`. */
  href?: string;
  /** SVG markup, up to 128 KB, in the SVG namespace with a viewBox or dimensions. */
  src: string;
  /** On the baseline, sit with its middle half the parent font's x-height above the parent's baseline, as CSS `vertical-align: middle` places an inline box. */
  inlineMiddle?: boolean;
}

/** Properties of a {@link BarcodeNode}. */
export interface BarcodeProperties extends BoxProperties {
  /** The symbology. */
  format: BarcodeFormat;
  /** What the code holds, 1 to 4000 characters. `{pageNumber}` and `{totalPages}` are replaced on each page. */
  value: string;
  /**
   * QR: `L`, `M` (the default), `Q` or `H`. PDF417: 0 to 8, recommended by the data size when
   * absent. Other formats refuse it.
   */
  errorCorrection?: BarcodeErrorCorrection;
  /** PDF417 data columns, from 1 to 30; otherwise chosen so the symbol takes the shape of its box. */
  columns?: number;
}

/** A column of a {@link TableNode}. */
export interface TableColumn {
  /** The text of the header cell. A table whose headers are all empty has no header row. */
  header?: string;
  /** The width in points, or a length such as `"25mm"` or `"20%"`. Without one the column takes an equal share of what is left. */
  width?: number | string;
  /** The text alignment of the column's cells. */
  align?: "left" | "center" | "right";
  /** Styles for every cell of the column, header included. */
  style?: Style;
}

/** A table cell: a string, a number, `null` for an empty cell, or a node. */
export type TableCell = string | number | null | BlockNode;

/** Properties of a {@link TableNode}. */
export interface TableProperties {
  /** The columns, left to right (1 to 50): a header string, or a {@link TableColumn}. */
  columns: (string | TableColumn)[];
  /** The rows, each a list of one cell per column. */
  rows?: TableCell[][];
  /** Styles of the table's view. */
  style?: Style;
  /** Styles of the header row, over its defaults (a bold row with a bottom border). */
  headerStyle?: Style;
  /** Styles of each body row, over its defaults (a row with a thin bottom border). */
  rowStyle?: Style;
  /** `false` prints the header row only on the first page of the table. Defaults to `true`. */
  repeatHeader?: boolean;
  /** No page break between the table and the start of the next node. */
  keepWithNext?: boolean;
  /** Start the table on a new page. */
  break?: boolean | "page";
  /**
   * A unique name of 1 to 64 letters, digits, `_`, `.`, `:` or `-`. The layout report lists where
   * the node was placed ({@link CheckResult.anchors}), and the PDF carries it as a named destination.
   */
  id?: string;
}

/** The kinds of {@link ChartProperties.kind}. */
export type ChartKind = "bar" | "line" | "area" | "pie" | "donut" | "scatter";

/** Where a chart's legend goes. */
export type ChartLegend = "none" | "top" | "bottom" | "right";

/** A series of a bar, line, area, pie or donut chart. */
export interface ChartSeries {
  /** The series' name, shown in the legend and heading its row of the data table (up to 200 characters). */
  name?: string;
  /** The values, one per category; every value is finite. */
  values: number[];
  /** The series' color, `#rgb` or `#rrggbb`; by default one of the palette's twelve, in order. */
  color?: string;
}

/** A series of a scatter chart. */
export interface ChartPointSeries {
  /** The series' name, shown in the legend and heading its row of the data table (up to 200 characters). */
  name?: string;
  /** The `[x, y]` points. */
  values: [number, number][];
  /** The series' color, `#rgb` or `#rrggbb`. */
  color?: string;
}

/** The value axis of a chart (the vertical one of a scatter chart). */
export interface ChartAxis {
  /** The value at the axis' start. */
  minimum?: number;
  /** The value at the axis' end. */
  maximum?: number;
  /** The axis title, such as a unit (up to 200 characters). */
  title?: string;
}

/** Properties of a {@link ChartNode}. */
export interface ChartProperties {
  /** The kind of chart. */
  kind: ChartKind;
  /** What the chart shows, for assistive technology (up to 2,000 characters). Required under PDF/UA. */
  alt?: string;
  /** The category of each value, or each slice's name for a pie or donut (up to 366). */
  categories?: string[];
  /** For bar, line, area, pie and donut charts: 1 to 12 series. A pie or donut takes exactly one. */
  series?: ChartSeries[];
  /** For scatter charts: 1 to 12 series of `[x, y]` points. */
  points?: ChartPointSeries[];
  /** Each series sits on the ones before it (bar, line and area). */
  stacked?: boolean;
  /** Bars grow from the left and categories run down the side (bar). */
  horizontal?: boolean;
  /** Where the legend goes. */
  legend?: ChartLegend;
  /** Write each value at its bar, point or slice, where the room allows. */
  valueLabels?: boolean;
  /** Grid lines at the axis ticks. Defaults to `true`. */
  grid?: boolean;
  /** Add an invisible table beside the plot so tagged output carries every number. */
  dataTable?: boolean;
  /** The value axis. */
  axis?: ChartAxis;
  /** Styles of the figure: `width` and `height` in points (by default 360 by 200), `fontSize`. */
  style?: Style;
  /** No page break between the chart and the start of the next node. */
  keepWithNext?: boolean;
  /** Start the chart on a new page. */
  break?: boolean | "page";
  /** A unique name of 1 to 64 letters, digits, `_`, `.`, `:` or `-`. */
  id?: string;
}

/** The root of a document: one or more pages. */
export interface DocumentNode {
  /** The node kind. */
  type: "document";
  /** Document metadata. */
  properties: DocumentProperties;
  /** The pages. */
  children: PageNode[];
}

/** A page template. Content that does not fit continues on new pages of the same size and style. */
export interface PageNode {
  /** The node kind. */
  type: "page";
  /** Page size and style. */
  properties: PageProperties;
  /** The page content. */
  children: (BlockNode | FieldNode)[];
}

export interface FieldNode {
  type: "field";
  properties: {
    resizeGrip?: boolean;
    name: string;
    label: string;
    required?: boolean;
    readOnly?: boolean;
    /** Drawn in a text field while it is empty; never the field's value. */
    placeholder?: string;
    /** The placeholder's RGB colour, 0 to 1 each; grey (#757575) when omitted. */
    placeholderColor?: readonly [number, number, number];
    appearance?: {
      fontFamily?: "Helvetica" | "Courier";
      fontSize?: number;
      lineHeight?: number;
      baseline?: number;
      paddingLeft?: number;
      paddingTop?: number;
      paddingRight?: number;
      wrapText?: boolean;
    };
    style: Style & { width: number; height: number };
  } & (
    | { kind: "text" | "multiline"; value?: string }
    | {
        kind: "dropdown" | "listbox";
        options: readonly (
          string | { value: string; label: string; groupLabel?: string; skipRows?: number }
        )[];
        multiple?: boolean;
        value?: string | readonly string[];
        selectedIndices?: readonly number[];
        listRows?: readonly (number | string | null)[];
      }
    | { kind: "checkbox"; value?: boolean }
    | { kind: "radio"; option: string; optionLabel?: string; value?: boolean; defaultValue?: boolean }
  );
  children: [];
}

/** A flexbox container, like a `div`. */
export interface ViewNode {
  /** The node kind. */
  type: "view";
  /** Layout and pagination properties. */
  properties: ViewProperties;
  /** The view content. */
  children: BlockNode[];
}

/** A paragraph. Strings are its text; nested text nodes are spans with their own style. */
export interface TextNode {
  /** The node kind. */
  type: "text";
  /** Layout, pagination and page-number properties. */
  properties: TextProperties;
  /** The text, spans and inline images. */
  children: InlineNode[];
}

/** A raster image. Never split across pages. */
export interface ImageNode {
  /** The node kind. */
  type: "image";
  /** The image source and style. */
  properties: ImageProperties;
  /** Always empty. */
  children: [];
}

/**
 * A barcode drawn as vectors. Never split across pages. Without a width or height it takes one
 * point per module; a two-dimensional code keeps square modules and is centred in its box, a linear
 * code fills it. The style's `color` sets the dark modules.
 */
export interface BarcodeNode {
  /** The node kind. */
  type: "barcode";
  /** The symbology, the value and the style. */
  properties: BarcodeProperties;
  /** Always empty. */
  children: [];
}

/**
 * Inline SVG artwork, kept as vectors. The engine draws a closed profile: shapes, paths and groups,
 * `use` and `symbol`, clip paths, linear and radial gradients with `spreadMethod="pad"`, style
 * sheets of simple selectors, and `text` and `tspan` set as selectable text. What lies outside it
 * (raster images, masks, patterns, filters, markers, scripts, reflected or repeated gradients, text
 * on a path) is refused; the document format lists the profile and its budgets. Nothing outside the
 * SVG is read.
 */
export interface SvgNode {
  /** The node kind. */
  type: "svg";
  /** The markup and the style. */
  properties: SvgProperties;
  /** Always empty: the artwork is in `src`. */
  children: [];
}

/**
 * A table from columns and rows. The engine expands it into a view: a header row that repeats on
 * every page the table reaches, and one row per row that is never split.
 */
export interface TableNode {
  /** The node kind. */
  type: "table";
  /** The columns, the rows and their styles. */
  properties: TableProperties;
  /** Always empty: the content is in `rows`. */
  children: [];
}

/**
 * A bar, line, area, pie, donut or scatter chart. The engine draws it as one figure, with a data
 * table for assistive technology when `dataTable` is set; it never splits across pages.
 */
export interface ChartNode {
  /** The node kind. */
  type: "chart";
  /** The kind, the data and the look. */
  properties: ChartProperties;
  /** Always empty: the data is in `series` or `points`. */
  children: [];
}

/** A node that can sit inside a page or a view. */
export type BlockNode = ViewNode | TextNode | ImageNode | BarcodeNode | SvgNode | TableNode | ChartNode;

/** A mark for `overlay`: content in a box, painted over the chosen pages of a PDF. */
export interface OverlayMark {
  /** Page numbers from 1, or `"all"`. */
  pages: "all" | readonly number[];
  /** Points from the left edge of the page as shown to the box. Leave `x` and `y` out to center the box. */
  x?: number;
  /** Points from the top edge of the page as shown to the box. */
  y?: number;
  /** The box, in points. */
  width: number;
  height: number;
  /**
   * Centered in the box and clipped to it. Fields, links, anchors, page numbers, page breaks and
   * fixed content are refused.
   */
  content: BlockNode;
}

/** One change of `editText`: `find` becomes `replace` on a page of an existing PDF. */
export interface TextEdit {
  /** The page number, from 1. */
  page: number;
  /** The text to replace, as `readText` returns it. Case matters. */
  find: string;
  /** The new text, without line breaks. Empty removes the old text. */
  replace: string;
  /** Which of several matches to replace, from 1 at the top of the page. Not with `all`. */
  occurrence?: number | undefined;
  /** Replaces every match on the page. */
  all?: boolean | undefined;
  /** Looks only in this block, by the `index` that `readText` gives it. */
  block?: number | undefined;
  /** Which side of the text stays in place. `auto`, the default, follows the lines around it. */
  align?: "auto" | "left" | "right" | "center" | undefined;
}

/** A box in points from the top left corner of a page as shown. */
export interface PdfTextBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** One line of a text block. */
export interface PdfTextLine extends PdfTextBox {
  text: string;
}

/** A line or paragraph that `readText` finds in a PDF. */
export interface PdfTextBlock extends PdfTextBox {
  /** Its number on the page, for `TextEdit.block`. */
  index: number;
  text: string;
  align: "left" | "right" | "center" | "justify";
  editable: boolean;
  /** Why it cannot be edited. */
  reason?: "hidden" | "clipped" | "font" | "shared-actual-text" | undefined;
  font: { name: string; size: number; bold: boolean; italic: boolean };
  lines: PdfTextLine[];
}

/** The text of one page of a PDF. */
export interface PdfTextPage {
  page: number;
  width: number;
  height: number;
  /** Some text uses a font that cannot be read; it is missing from `blocks`. */
  unreadableText: boolean;
  blocks: PdfTextBlock[];
}

/** A child of a text node. */
export type InlineNode = string | TextNode | ImageNode;

/** Any node of the document tree. */
export type PressjetNode =
  | DocumentNode
  | PageNode
  | ViewNode
  | TextNode
  | ImageNode
  | BarcodeNode
  | SvgNode
  | TableNode
  | ChartNode
  | FieldNode;

/** Binary input: bytes, or a string that is already base64 or a `data:` URL (sent unchanged). */
export type BinaryInput = Uint8Array | ArrayBuffer | string;

/** Red, green and blue from 0 to 1. */
export type FlowColor = [number, number, number];

/** The fixed page every flow command is drawn on. */
export interface FlowPage {
  /** Width in points. */
  width: number;
  /** Height in points. */
  height: number;
  /** Points on every side. */
  margin: number;
}

/** Defaults for flow text commands. */
export interface FlowDefaults {
  /** Font size in points. */
  size: number;
  /** Space after each text command. */
  gap: number;
  /** Text color. */
  color?: FlowColor;
  /** Move a text command whole to the next page instead of splitting it. */
  keepTogether?: boolean;
}

/** Draws wrapped text. */
export interface FlowTextCommand {
  /** The command kind. */
  type: "text";
  /** The text. */
  text: string;
  /** The font variant. */
  font?: "regular" | "bold";
  /** Font size. */
  size?: number;
  /** Space after. */
  gap?: number;
}

/** `space` moves down; `reserve` starts a new page unless this much room is left. */
export interface FlowSpaceCommand {
  /** The command kind. */
  type: "space" | "reserve";
  /** Points. */
  amount: number;
}

/** Starts a new page. */
export interface FlowPageCommand {
  /** The command kind. */
  type: "page";
}

/** Draws an image. */
export interface FlowImageCommand {
  /** The command kind. */
  type: "image";
  /** PNG or JPEG as base64 or a `data:` URL. */
  src: string;
  /** Maximum height in points. */
  maximumHeight?: number;
  /** Space before. */
  gapBefore?: number;
  /** Space after. */
  gapAfter?: number;
}

/** One flow command. */
export type FlowCommand = FlowTextCommand | FlowSpaceCommand | FlowPageCommand | FlowImageCommand;

/** Drawn on every page; `{pageNumber}` and `{totalPages}` are filled in. */
export interface FlowFooter {
  /** The template. */
  text: string;
  /** Points from the left. */
  x: number;
  /** Points from the bottom. */
  y: number;
  /** Font size. */
  size: number;
  /** Text color. */
  color: FlowColor;
}

/**
 * Commands drawn top to bottom on fixed pages: long plain text such as terms or logs, without a
 * layout tree. Text wraps and pages break automatically.
 */
export interface Flow {
  /** The page. */
  page: FlowPage;
  /** Text defaults. */
  defaults: FlowDefaults;
  /** The commands, in order. */
  commands: FlowCommand[];
  /** The PDF title. */
  title?: string;
  /** RFC 3339 creation date. */
  creationDate?: string;
  /** A footer on every page. */
  footer?: FlowFooter;
}

/** Options for page images, used by preview and rasterize. */
export interface RasterOptions {
  /** Pixels per point, above 0 and up to 4. Server default 1.25. */
  scale?: number | undefined;
  /** Rasterize only the first pages; `totalPages` still counts all of them. */
  maximumPages?: number | undefined;
  /** Refuse inputs with more pixels than this. */
  maximumInputPixels?: number | undefined;
  /** What the rasterize input holds. Server default `application/pdf`. */
  mimeType?: "application/pdf" | "image/png" | "image/jpeg" | "image/webp" | undefined;
  /** For an image input, the longest side of the output, up to 4096. Server default 1600. */
  maximumImageDimension?: number | undefined;
}

/** One page image. */
export interface PageImage {
  /** The page, from 1. */
  pageNumber: number;
  /** Width in pixels. */
  width: number;
  /** Height in pixels. */
  height: number;
  /** The PNG bytes. */
  png: Uint8Array;
}

/** The answer of rasterize. */
export interface RasterResult {
  /** Pages in the input, even when fewer were rasterized. */
  totalPages: number;
  /** The page images. */
  pages: PageImage[];
}

/** The answer of preview: the PDF and its page images. */
export interface PreviewResult extends RasterResult {
  /** The PDF bytes. */
  pdf: Uint8Array;
}

/** The codes a layout report can carry (`spec/check.schema.json`). */
export const DiagnosticCode = {
  /** A key, type or value the format does not have; all unknown keys are listed at once. */
  InvalidDocument: "invalid_document",
  /** The document passes a budget: pages, nodes or image pixels. */
  LimitExceeded: "limit_exceeded",
  /** A keyword style or a color whose value the format does not have; rendering ignores it. */
  IgnoredValue: "ignored_value",
  /** A later opaque background covers glyphs. */
  CoveredGlyph: "covered_glyph",
  TableColumnShift: "table_column_shift",
  /** A font requires a complete embedded program. */
  FullFontEmbedding: "full_font_embedding",
  /** Characters no embedded font can draw; they would print as boxes. */
  MissingGlyph: "missing_glyph",
  /** Right-to-left text, which is not supported yet. */
  UnsupportedScript: "unsupported_script",
  /** A node reaches past the page edge and is cut off. */
  OutsidePage: "outside_page",
  /** A node is larger than the view that holds it and may cover what follows. */
  OverflowsParent: "overflows_parent",
  /** Lines are closer together than the text is tall and print over one another. */
  CrampedLines: "cramped_lines",
  /** A column is so narrow that words are split between letters. */
  WordBroken: "word_broken",
  /** A justified line whose spaces each widen by more than twice their own advance, so over three times their natural width. */
  LooseLine: "loose_line",
  /** `hyphens: "auto"` on text that has no language, so no word can be divided. */
  HyphensWithoutLanguage: "hyphens_without_language",
  /** The last page is nearly empty. */
  SparseLastPage: "sparse_last_page",
  /** A heading sits at the bottom of a page, apart from its content. */
  StrandedHeading: "stranded_heading",
  /** An image is drawn larger than its pixels allow. */
  LowResolutionImage: "low_resolution_image",
  /**
   * Blurred shadows are left out: their masks would pass the document's shadow mask budget even at
   * a lower resolution. One finding per document, at the first, with their `count`.
   */
  ShadowBudget: "shadow_budget",
  /**
   * The lines beside floats still moved when a page's layout passes reached their cap; the last
   * pass is kept. One finding per page, at the first box whose lines had not settled.
   */
  UnsettledFloats: "unsettled_floats",
  /** A barcode's modules are drawn too small to scan reliably. */
  BarcodeTooSmall: "barcode_too_small",
  /** Content is drawn over a barcode. */
  BarcodeCovered: "barcode_covered",
  /** The font family lacks the weight or style asked for, or a family is not available. */
  FontSubstituted: "font_substituted",
  /** An HTML request field is unknown or malformed. */
  InvalidRequest: "invalid_request",
  /** CSS the print profile cannot honour; it is left out. */
  IgnoredCss: "ignored_css",
  /** HTML that is not rendered, such as scripts. */
  IgnoredHtml: "ignored_html",
  /** An image, style sheet or font file that is not attached. */
  MissingResource: "missing_resource",
  /** HTML whose elements nest more than 512 levels deep. */
  HtmlTooDeep: "html_too_deep",
  /** HTML that makes the parser create far more elements than its size explains. */
  HtmlTooManyElements: "html_too_many_elements",
  /** HTML with more elements and comments, styles or layout nodes than the node limit allows. */
  HtmlTooLarge: "html_too_large",
  /** An inline SVG the renderer cannot draw. */
  UnsupportedSvg: "unsupported_svg",
  /** CSS generated content the print profile does not have; it is left out. */
  UnsupportedGeneratedContent: "unsupported_generated_content",
  /** A duplicate field received a unique PDF name. */
  DuplicateFieldName: "duplicate_field_name",
  /** An HTML field name was adjusted for PDF. */
  InvalidFieldName: "invalid_field_name",
  /** A generated reference to an HTML `id` that several elements have; the first is used. */
  DuplicateGeneratedDestination: "duplicate_generated_destination",
  /** A generated reference to an element with `visibility: hidden`. */
  HiddenGeneratedDestination: "hidden_generated_destination",
  /** A footnote or endnote inside another. */
  UnsupportedFootnote: "unsupported_footnote",
  /** A table whose row and column spans cannot be placed: they overlap, or are too many. */
  HtmlTableGrid: "html-table-grid",
  /** A CSS grid the native grid cannot hold, laid out as rows of its column tracks. */
  HtmlGridFallback: "html-grid-fallback",
  /** Columns inside other columns, laid out as one column. */
  HtmlMulticolNested: "html-multicol-nested",
  /** `column-span: all` deeper than a child of the columns; the box stays in its column. */
  HtmlMulticolSpanNested: "html-multicol-span-nested",
  /** A page break inside columns; it is ignored. */
  HtmlMulticolPageBreak: "html-multicol-page-break",
  /** A positioned box in columns without the offsets that place it. */
  HtmlMulticolPosition: "html-multicol-position",
} as const;

/** A known diagnostic code, or one added by a newer server. */
export type DiagnosticCode = (typeof DiagnosticCode)[keyof typeof DiagnosticCode] | (string & {});

/** How far a node reaches past each edge it passes, in points. */
export interface Overflow {
  top?: number;
  right?: number;
  bottom?: number;
  left?: number;
}

/** One problem in a layout report. */
export interface Diagnostic {
  /** What kind of problem; see {@link DiagnosticCode}. */
  code: DiagnosticCode;
  /** `error`: content is missing or unreadable, or the document cannot be rendered. `warning`: it is complete but looks wrong. */
  severity: "error" | "warning" | "info";
  source?: string;
  line?: number;
  element?: string;
  /** A JSON Pointer into the document; empty for the document itself. */
  pointer: string;
  /** The first page the problem appears on; absent for problems found before layout. */
  page?: number;
  /** What is wrong. */
  message: string;
  /** What to change. */
  fix: string;
  glyphs?: number;
  face?: string;
  bytes?: number;
  /** `missing_glyph`: the first distinct code points without a glyph, as `U+XXXX`. */
  characters?: string[];
  /**
   * `missing_glyph`, `unsupported_script`: how many characters. `shadow_budget`: how many shadows
   * are left out.
   */
  count?: number;
  /** `outside_page`, `overflows_parent`: how far past each edge. */
  overflow?: Overflow;
  /** `word_broken`: lines that end inside a word. `loose_line`: justified lines whose spaces stretch too far. */
  lines?: number;
  /** `word_broken`: the width of the text, in points. */
  width?: number;
  /** `sparse_last_page`: the share of the page used. */
  filled?: number;
  /** `low_resolution_image`: pixels per inch as drawn. */
  dpi?: number;
  /** `cramped_lines`: the distance between lines, in points. */
  lineHeight?: number;
  /** `cramped_lines`: the size of the text, in points. */
  fontSize?: number;
  /** `barcode_too_small`: the module width as drawn, in millimetres. */
  module?: number;
}

/** One page of a checked document. */
export interface CheckedPage {
  /** The page, from 1. */
  number: number;
  /** Width in points. */
  width: number;
  /** Height in points. */
  height: number;
  /** The share of the page's content height its flowing content reaches, from 0 to 1. */
  filled: number;
}

/** Where a node with an `id` was placed: the page it first appears on and its box there. */
export interface Anchor {
  /** The node's `id`. */
  id: string;
  /** The page, from 1. */
  page: number;
  /** Points from the page's left edge. */
  x: number;
  /** Points from the page's top edge. */
  y: number;
  /** Width in points. */
  width: number;
  /** Height in points. */
  height: number;
}

/** The answer of check: what is wrong with a document's layout. */
export interface CheckResult {
  compatibility?: {
    method: "static";
    reference: "Chromium";
    differences: { diagnostic: number; reason: string; fix: string }[];
  };
  /** True when no diagnostic is an error. */
  ok: boolean;
  /** The pages the document renders to; 0 when it cannot be rendered. */
  pageCount: number;
  /** One entry per page. */
  pages: CheckedPage[];
  /** Errors, warnings and grouped information. */
  diagnostics: Diagnostic[];
  /** Layout warnings omitted from the report. 0 when none were left out. */
  dropped: number;
  /** Where each node with an `id` was placed; present when nodes have one. */
  anchors?: Anchor[];
}

/** A length in an inspected box's style: points, a percentage as declared (`"50%"`), or `"auto"`. */
export type InspectionLength = number | "auto" | `${number}%`;

/** `#rrggbb`, or `#rrggbbaa` when not opaque. */
export type InspectionColor = string;

/** An alignment in an inspected box's style. */
export type InspectionAlign =
  | "flex-start"
  | "center"
  | "flex-end"
  | "stretch"
  | "baseline"
  | "space-between"
  | "space-around"
  | "space-evenly";

/**
 * The styles of an inspected box that differ from their defaults, in the request's camelCase
 * names, after inheritance. Lengths are points; percentages and line heights in points stay
 * strings as declared (`"50%"`, `"14pt"`). Sides are `[top, right, bottom, left]`. `margin`,
 * `padding` and `borderWidth` are left out when the box's own `margin`, `padding` and `border`
 * already show them, and kept when a side is declared as a percentage or `"auto"`.
 */
export interface InspectionStyle {
  display?: "block" | "flex" | "grid";
  boxSizing?: "border-box" | "content-box";
  flexDirection?: "column" | "column-reverse" | "row" | "row-reverse";
  flexWrap?: "nowrap" | "wrap" | "wrap-reverse";
  alignItems?: InspectionAlign;
  alignSelf?: InspectionAlign;
  justifyContent?: InspectionAlign;
  /** Grow, shrink and basis, as in `"1 1 0pt"`. */
  flex?: string;
  /** Row gap, then column gap. */
  gap?: [InspectionLength, InspectionLength];
  width?: InspectionLength;
  height?: InspectionLength;
  minWidth?: InspectionLength;
  minHeight?: InspectionLength;
  maxWidth?: InspectionLength;
  maxHeight?: InspectionLength;
  padding?: [InspectionLength, InspectionLength, InspectionLength, InspectionLength];
  margin?: [InspectionLength, InspectionLength, InspectionLength, InspectionLength];
  top?: InspectionLength;
  right?: InspectionLength;
  bottom?: InspectionLength;
  left?: InspectionLength;
  position?: "absolute" | "relative";
  /** Points. */
  borderWidth?: [number, number, number, number];
  borderColor?: [InspectionColor, InspectionColor, InspectionColor, InspectionColor];
  borderStyle?: [InspectionBorderStyle, InspectionBorderStyle, InspectionBorderStyle, InspectionBorderStyle];
  /** Top left, top right, bottom right, bottom left. */
  borderRadius?: [InspectionLength, InspectionLength, InspectionLength, InspectionLength];
  backgroundColor?: InspectionColor;
  objectFit?: "fill" | "contain" | "cover" | "none" | "scale-down";
  /** The transform functions in order, such as `"rotate(30deg)"`. Box coordinates are before it. */
  transform?: string;
  /** Horizontal, then vertical. */
  transformOrigin?: [InspectionLength, InspectionLength];
  /** Horizontal, then vertical; `null` where the default applies. */
  objectPosition?: [InspectionLength | null, InspectionLength | null];
  color?: InspectionColor;
  fontFamily?: string;
  /** Points. */
  fontSize?: number;
  /** A whole number such as 400 or 700, unless the request asked for a fraction. */
  fontWeight?: number;
  fontStyle?: "normal" | "italic";
  textDecoration?: "none" | "underline" | "line-through" | "underline line-through";
  /** Points. */
  letterSpacing?: number;
  /** `"normal"`, a multiple of the font size, or points as declared (`"14pt"`). */
  lineHeight?: "normal" | number | `${number}pt`;
  textAlign?: "left" | "center" | "right" | "justify";
  opacity?: number;
  orphans?: number;
  widows?: number;
}

/** The line style of one side of a border. */
export type InspectionBorderStyle =
  "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset";

/**
 * One laid-out box. Coordinates are points from the page's top left corner. What is empty is left
 * out: `margin`, `border` and `padding` default to `[0, 0, 0, 0]`, `style` to `{}` and `children`
 * to `[]`.
 */
export interface InspectionBox {
  /** The node's id, its key in `Inspection.nodes`; the parts of a node a page break divided share it. */
  id: number;
  kind: "page" | "view" | "text" | "image" | "barcode";
  /** Only on nodes a page break divided: which part this is, from 0, of how many. */
  part?: { index: number; count: number };
  /** The border box, before transforms. */
  x: number;
  y: number;
  width: number;
  height: number;
  /** Points, `[top, right, bottom, left]`. */
  margin?: [number, number, number, number];
  /** Border widths in points, `[top, right, bottom, left]`. */
  border?: [number, number, number, number];
  /** Points, `[top, right, bottom, left]`. */
  padding?: [number, number, number, number];
  /** The index of the box's style in `Inspection.styles`. */
  style?: number;
  /** Text boxes only: the lines of this part of the text. */
  lines?: number;
  children?: InspectionBox[];
}

/** One page of an inspected render. */
export interface InspectionPage {
  /** The page, from 1. */
  number: number;
  /** Points. */
  width: number;
  /** Points. */
  height: number;
  /** Points left in the content area below the last content that flows on the page. */
  remaining: number;
  /** The ids of the fixed nodes repeated on this page, such as headers and footers. */
  repeated: number[];
  /** The top-level boxes of the page. */
  boxes: InspectionBox[];
}

/** What pagination did with a node at a page break. */
export type InspectionDecision = "moved" | "split" | "overflowed" | "relaxed";

/** Why pagination decided what it did at a page break. */
export type InspectionReason =
  | "forced_break"
  | "unsplittable"
  | "keep_together"
  | "keep_with_next"
  | "row_kept_whole"
  | "nothing_left_here"
  | "text_lines"
  | "view_children"
  | "break_inside"
  | "taller_than_page"
  | "no_room_to_move"
  | "keep_with_next_chain_too_tall"
  | "orphans_widows";

/** One decision pagination made at a page break. */
export interface InspectionBreak {
  /** The page the break ends. */
  page: number;
  /** The node's id, its key in `Inspection.nodes`. */
  id: number;
  decision: InspectionDecision;
  reason: InspectionReason;
  /** The room left at the node's own nesting level, measured from its top, in points. */
  remaining: number;
  /** The height of the node, or of its `keepWithNext` chain, in points. */
  needed: number;
  /** `text_lines`: the lines that stay on the page. */
  keptLines?: number;
  /** `text_lines`: the lines that move on. */
  movedLines?: number;
  /** The orphans rule in effect. */
  orphans?: number;
  /** The widows rule in effect. */
  widows?: number;
}

/** A font face the render set text in. */
export interface InspectionFont {
  family: string;
  /** A whole number such as 400, unless the face's weight is a fraction. */
  weight: number;
  style: "normal" | "italic";
  /** Compiled into the engine, installed by the deployment, or sent with the request. */
  source: "builtIn" | "installed" | "request";
}

/** A stage of a render: the HTML compiler's three, then the engine's, `check` being the layout checker. */
export type InspectionPhase =
  | "htmlParse"
  | "css"
  | "htmlBuild"
  | "fonts"
  | "images"
  | "build"
  | "layout"
  | "pagination"
  | "check"
  | "paint";

/** Wall-clock time per phase, exclusive and in render order. It varies between runs. */
export interface InspectionTiming {
  /** The whole render, HTML compilation included. */
  totalMs: number;
  phases: Array<{
    name: InspectionPhase;
    ms: number;
  }>;
}

/**
 * A node the report names, or an ancestor of one, and for HTML input the element it was built for.
 * Its JSON Pointer in the layout is the chain of `/children/{index}` from the document down its
 * parents; `inspectionPointer(inspection, id)` spells it.
 */
export interface InspectionNode {
  /** The id of the parent node; absent for the document and for a node with its own `pointer`. */
  parent?: number;
  /** The node's index in its parent's `children`; present with `parent`. */
  index?: number;
  /** JSON Pointer to the node in the layout, only for a node whose parent is not a node. */
  pointer?: string;
  /** HTML input only: the line of the element's start tag in the submitted HTML, from 1. */
  line?: number;
  /** HTML input only: the element name. */
  tag?: string;
}

/** How one render was made (`spec/inspection.schema.json`). */
export interface Inspection {
  version: 1;
  /** Every page, or those of the requested page range. */
  pages: InspectionPage[];
  /** At most 5,000; the rest are counted in `omittedBreaks`. */
  breaks: InspectionBreak[];
  /** Each face used, once, for the whole render. */
  fonts: InspectionFont[];
  /**
   * Errors precede warnings and grouped print information.
   * They cover the whole render and never withhold the PDF.
   */
  diagnostics: Diagnostic[];
  timings: InspectionTiming;
  /** Each distinct style a box has, once; a box's `style` is an index into it. */
  styles: InspectionStyle[];
  /** The nodes the report names and their ancestors, keyed by id: `nodes[box.id]`. */
  nodes: Record<string, InspectionNode>;
  /** Boxes beyond the 20,000 listed. */
  omittedBoxes: number;
  /** Page break decisions beyond the 5,000 listed. */
  omittedBreaks: number;
  /** Checker findings beyond the 50 listed; `/v1/check` calls this `dropped`. The compiler's are not counted. */
  omittedDiagnostics: number;
}

/** The server's limits, as reported by {@link ServerInfo}. */
export interface ServerLimits {
  /** Maximum pages per document. */
  maxPages?: number;
  /** Maximum nodes per document. */
  maxNodes?: number;
  /** Maximum pixels per image. */
  maxPixels?: number;
  /** Maximum request body size. */
  maxRequestBytes?: number;
  /** Maximum response body size. */
  maxResponseBytes?: number;
  /** Render timeout in milliseconds. */
  timeoutMs?: number;
}

/** What a server offers and its limits. */
export interface ServerInfo {
  /** Always `"pressjet"`. */
  name?: string;
  /** The server version. */
  version?: string;
  /** The protocol version requests use. */
  protocolVersion?: number;
  /** The operations enabled on this server. */
  operations?: string[];
  /** The fonts available. */
  fonts?: string[];
  /**
   * The public half of the key that signs verification codes (base64url Ed25519), or `null` when
   * the server signs none.
   */
  verificationKey?: string | null;
  /** The page sizes available. */
  pageSizes?: string[];
  /** The server limits. */
  limits?: ServerLimits;
}

/** What the signature of a verification code says. `unchecked`: signed, but no public key is known. */
export type VerificationSignature = "valid" | "invalid" | "unchecked" | "absent";

/** The answer of verify: what a scanned verification code says, and whether it holds. */
export interface VerificationResult {
  /**
   * False when the text is not a Pressjet code, names an impossible page, or the signature or the
   * document contradicts it. A code whose signature is `absent` or `unchecked` proves only what
   * `documentMatches` says.
   */
  valid: boolean;
  /** Why the text is not a verification code. */
  reason?: string;
  /** The document's reference. */
  id?: string;
  /** The first 16 bytes of the SHA-256 of the canonical source, base64url. */
  digest?: string;
  /** The page the code is on, from 1. */
  page?: number;
  /** The pages of the document. */
  totalPages?: number;
  /** What the signature says. */
  signature?: VerificationSignature;
  /** Whether the source sent as `layout` is the one the code names; present when it was sent. */
  documentMatches?: boolean;
}

/** The answer of health. */
export interface HealthResult {
  /** `"ok"` when the server is up. */
  status: string;
  /** The server version. */
  version: string;
}

/** The signature applied by sign. */
export interface SignatureOptions {
  /** The signer's name, 1 to 300 characters. */
  name: string;
  /** Why the document is signed, 1 to 300 characters. */
  reason: string;
  /**
   * When it was signed. A `Date` is sent as RFC 3339 in UTC; a string is sent unchanged. Leave it
   * out to let the server record its own clock; a time more than 300 seconds from it is refused.
   */
  signingTime?: Date | string | undefined;
  /**
   * Make this a certification signature, only on the first signature: `true` or `1` allows no
   * changes afterwards, `2` form filling and signing, `3` also annotations.
   */
  certify?: boolean | 1 | 2 | 3 | undefined;
  /** The PAdES level. Above `B-B` the server needs a time-stamp authority (`PRESSJET_TSA_URL`). */
  level?: SignatureLevel | undefined;
  /** Sign this empty signature field, or name the new one. */
  field?: string | undefined;
  /** Show the signature on a page; it is invisible when absent. */
  visible?: VisibleSignature | undefined;
  /** Lock form fields once signed (FieldMDP). */
  lock?: FieldLock | undefined;
  /** The digest; the key's natural one (SHA-256 for RSA and P-256) when absent. */
  digest?: "SHA-256" | "SHA-384" | "SHA-512" | undefined;
  /** RSA keys only: `pkcs1` (default) or `pss`. */
  rsaPadding?: "pkcs1" | "pss" | undefined;
  /** Overrides the server's configured location. */
  location?: string | undefined;
}

/** A PAdES baseline level (ETSI EN 319 142-1). */
export type SignatureLevel = "B-B" | "B-T" | "B-LT" | "B-LTA";

/** Where a signature is shown. `lines` default to the signer's name and the time. */
export interface VisibleSignature {
  /** The page, counted from 1. */
  page: number;
  /** `[left, bottom, right, top]` in points, in the page's default user space. */
  rect: readonly [number, number, number, number];
  lines?: readonly string[] | undefined;
}

/** Form fields a signature locks once applied. */
export interface FieldLock {
  action: "all" | "include" | "exclude";
  fields?: readonly string[] | undefined;
}

/** Options of `validateSignatures`. */
export interface SignatureValidationOptions {
  /** PEM certificates trusted as roots; the server's configured anchors when absent. */
  trustAnchors?: string | readonly string[] | undefined;
  /** Validate as of this time instead of now. */
  validationTime?: Date | string | undefined;
  /** How missing revocation data is treated; `require` by default. */
  revocation?: "require" | "bestEffort" | "off" | undefined;
}

/** One signature or document time-stamp in a validation report. */
export interface SignatureValidationEntry {
  field: string;
  kind: "signature" | "documentTimestamp";
  indication: "PASSED" | "FAILED" | "INDETERMINATE";
  level: SignatureLevel | null;
  errors: string[];
  warnings: string[];
  /** Every other key `spec/openapi.yaml` lists: signer, algorithm, timestamp, modifications... */
  [key: string]: unknown;
}

/** The answer of `validateSignatures`. `valid` is true when every entry `PASSED`. */
export interface SignatureValidationReport {
  valid: boolean;
  validationTime: string;
  signatures: SignatureValidationEntry[];
}

/** What a user password allows on an encrypted PDF. */
export type EncryptionPermission =
  "print" | "printHighQuality" | "modify" | "copy" | "annotate" | "fillForms" | "accessibility" | "assemble";

/** Options of `encrypt`. */
export interface EncryptionOptions {
  /** Opens the PDF with full rights; must differ from `userPassword`. */
  ownerPassword: string;
  /** Opens the PDF with `permissions`; none or empty opens it without a password. */
  userPassword?: string | undefined;
  permissions?: readonly EncryptionPermission[] | undefined;
  encryptMetadata?: boolean | undefined;
}

/** A TrueType or OpenType font a request may name in `fontFamily`, besides the built-in and installed ones. */
export interface FontFile {
  /** The family name, up to 64 characters. Defaults to the family the font file names. */
  family?: string | undefined;
  /** The weight this face is, from 1 to 1000. */
  weight?: number | undefined;
  /** The style this face is. */
  style?: "normal" | "italic" | "oblique" | undefined;
  /** The font file: bytes, base64 or a `data:` URL. Faces whose license forbids embedding are refused. */
  src: BinaryInput;
}

/** Attachments and print settings for an HTML request. */
export interface HtmlOptions {
  /** Print style sheets, as CSS text; up to 8. */
  stylesheets?: readonly string[] | undefined;
  /** Resource names mapped to PNG or JPEG bytes; up to 16. No URL is fetched. */
  images?: Readonly<Record<string, BinaryInput>> | undefined;
  /** Print controls as page content (default) or interactive PDF fields. */
  pagination?: "smart" | "chromium" | undefined;
  forms?: "static" | "fillable" | undefined;
  onMissingResource?: "error" | "browser" | "omit" | undefined;
  fetch?: boolean | undefined;
  assets?: Readonly<Record<string, string>> | undefined;
  options?:
    | {
        format?: string;
        width?: number | string;
        height?: number | string;
        margin?: Partial<Record<"top" | "bottom" | "left" | "right", number | string>>;
        landscape?: boolean;
        printBackground?: boolean;
        preferCSSPageSize?: boolean;
        scale?: number;
        pageRanges?: string;
        displayHeaderFooter?: boolean;
        headerTemplate?: string;
        footerTemplate?: string;
      }
    | undefined;
  /** Image names the HTML refers to that are left out on purpose; up to 16. */
  omitImages?: readonly string[] | undefined;
  /** The print profile. Server default `standard`. */
  profile?: "standard" | PdfStandard | undefined;
  /** Factur-X CrossIndustryInvoice XML for PDF/A-3b. */
  facturX?: string;
  associatedFiles?: readonly AssociatedFile[] | undefined;
  /** The standards the PDF is written to and validated against: one, or both. */
  conformance?: PdfStandard | readonly PdfStandard[] | undefined;
  /** When the document was made; needed for PDF/A-2b. A `Date` is sent as RFC 3339 in UTC; a string is sent unchanged. */
  created?: Date | string | undefined;
  /** The document's language when the HTML has no `lang` attribute. */
  lang?: string | undefined;
  /** The default family when the CSS names none. */
  fontFamily?: string | undefined;
  /** Font files the CSS may name, up to 32. */
  fonts?: readonly FontFile[] | undefined;
  /** `native` (the default) prints with the Pressjet engine; `reference` uses the server's optional WeasyPrint service. */
  engine?: "native" | "reference" | undefined;
  /** A verification code in the margin of every page, as the document property; the native engine only. */
  verification?: VerificationOptions | undefined;
}

/** Attachments and print settings for checking HTML: those of {@link HtmlOptions} except `engine`. */
export type HtmlCheckOptions = Omit<HtmlOptions, "engine"> & { compat?: boolean };

/**
 * The document and the positions to sign, fixed and sealed by PressJet. An opaque value: store it
 * as the JSON you received and pass the same value back. The members listed are a read-only view;
 * never rebuild a revision from them.
 */
export interface Revision {
  readonly id: string;
  readonly source: "template" | "pdf";
  readonly pdfSha256: string;
  readonly fields: readonly SigningField[];
  readonly [member: string]: unknown;
}

/**
 * The state of one agreement. An opaque value: store the `envelope` of each transition as the
 * source of truth and pass the same value back; an edited envelope is refused with
 * `envelope_seal_invalid`. The members listed are a read-only view; members this SDK does not know
 * survive a round trip because the value is never rebuilt.
 */
export interface Envelope {
  readonly envelopeId: string;
  /** Counts the events; the optimistic-concurrency check of the integrator's own store. */
  readonly version: number;
  readonly status: "open" | "declined" | "revoked" | "finalizing" | "available" | "voided";
  readonly revision: Revision;
  readonly [member: string]: unknown;
}

/**
 * One link of an envelope's hash chain. An opaque value: store it as received and pass the same
 * values back to `verify`.
 */
export interface SigningEvent {
  readonly envelopeId: string;
  readonly seq: number;
  readonly type: "opened" | "accepted" | "declined" | "revoked" | "sealed" | "voided";
  readonly [member: string]: unknown;
}

/** Something the integrator performs once, identified by `effectId`. An invitation `token` is a secret. */
export interface Effect {
  effectId: string;
  /** `invite`: send the signer the link; `seal`: call `seal`; `notifyCompletion`: tell the signer it is complete. */
  kind: "invite" | "seal" | "notifyCompletion" | (string & {});
  participantId?: string | undefined;
  role?: string | undefined;
  email?: string | undefined;
  token?: string | undefined;
}

/** What one operation changed: store `envelope` and `events` in one transaction, then perform `effects`. */
export interface Transition {
  envelope: Envelope;
  events: SigningEvent[];
  effects: Effect[];
}

/** What a signer decided. */
export interface Receipt {
  receiptId: string;
  role: string;
  action: "accept" | "decline";
  envelopeId: string;
  revisionId: string;
  pdfSha256: string;
  name?: string | undefined;
  email: string;
  participantId: string;
  accessMethod: "invitation-link";
  consentVersion?: string | undefined;
  consent?: string | undefined;
  priorAcceptanceId?: string | undefined;
  acceptedAt: string;
  initials?: string | undefined;
  ipAddress?: string | undefined;
  ipAddressSource?: "integrator" | undefined;
  userAgent?: string | undefined;
  signatureImageSha256?: string | undefined;
  initialsImageSha256?: string | undefined;
}

/** Where a signer's mark goes, in points from the top-left of the page, as revisions and views return it. */
export interface SigningField {
  anchorId?: string | undefined;
  /** `cliente`, `empresa` or `signer-N` (1 to 32). */
  role: string;
  mark?: "signature" | "initials" | undefined;
  page: number;
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * A signing field as `preparePdf` sends it: where a signer's mark goes, in points from the
 * top-left of the page. `mark` is required; the server assigns each field's `anchorId`.
 */
export interface SigningFieldInput {
  /** `cliente`, `empresa` or `signer-N` (1 to 32). */
  role: string;
  mark: "signature" | "initials";
  page: number;
  x: number;
  y: number;
  width: number;
  height: number;
}

/** What a signer sees of an envelope. */
export interface SignerView {
  status: "open" | "declined" | "revoked" | "finalizing" | "available" | "voided" | "expired";
  revisionId: string;
  pdfSha256: string;
  fields: SigningField[];
  pages: { width: number; height: number }[];
  /** The role this invitation signs for. */
  role: string;
  /** The signer's receipt when they already decided. */
  decision: Receipt | null;
  /** The earlier signer's acceptance, to send back as `priorAcceptanceId`. */
  priorAcceptance: { receiptId: string; name: string | null; role: string } | null;
  consentVersion: string;
  /** The consent text to show next to the checkbox. */
  consent: string;
}

/** A signer's decision, as `decide` sends it. */
export interface Decision {
  action: "accept" | "decline";
  /** The typed name; required to accept. */
  name?: string | undefined;
  initials?: string | undefined;
  /** From the view. */
  revisionId: string;
  /** From the view. */
  pdfSha256: string;
  /** `priorAcceptance.receiptId` from the view, for the second signer on. */
  priorAcceptanceId?: string | null | undefined;
  /** From the view. */
  consentVersion?: string | undefined;
  /** True to accept. */
  consent: boolean;
}

/** What the integrator knows about the signer's browser, recorded in the receipt. */
export interface ClientFacts {
  ipAddress?: string | undefined;
  userAgent?: string | undefined;
}

/** The answer of `prepareTemplate`. Keep `pdf`: every later step and the seal need the same bytes. */
export interface PreparedTemplate {
  revision: Revision;
  pdf: Uint8Array;
}

/** The answer of `decide`: the receipt, and the transition unless the same decision was already recorded. */
export interface Decided {
  receipt: Receipt;
  transition: Transition | null;
}

/** The answer of `seal`: the transition, the sealed PDF and the evidence file. */
export interface Sealed {
  transition: Transition;
  pdf: Uint8Array;
  evidence: Uint8Array;
}
