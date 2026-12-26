/**
 * Builders for the document tree. Each returns a plain `{ type, properties, children }` value that
 * serializes to `spec/document.schema.json` as is.
 *
 * @module
 */

import { toBase64Input } from "./base64.js";
import type {
  BarcodeErrorCorrection,
  BarcodeFormat,
  BarcodeNode,
  BarcodeProperties,
  BinaryInput,
  BlockNode,
  BoxProperties,
  ChartNode,
  ChartProperties,
  DocumentNode,
  DocumentProperties,
  FieldNode,
  ImageNode,
  ImageProperties,
  InlineNode,
  PageNode,
  PageProperties,
  Style,
  SvgNode,
  SvgProperties,
  TableNode,
  TableProperties,
  TextNode,
  TextProperties,
  ViewNode,
  ViewProperties,
} from "./types.js";

/** Values dropped from children, so conditional content reads naturally. */
export type Nothing = null | undefined | boolean;

/** A child, nothing, or a (nested) list of them; lists are flattened. */
export type Children<T> = T | Nothing | readonly Children<T>[];

/** A child of {@link text}: strings, numbers (turned into strings), spans and inline images. */
export type TextChild = string | number | TextNode | ImageNode;

/** Builder options: the node properties, where an `undefined` value means "leave unset". */
export type Options<Properties> = { [Key in keyof Properties]?: Properties[Key] | undefined };

/** Options of {@link document}. */
export interface DocumentOptions extends Options<Omit<DocumentProperties, "created">> {
  /** When the document was made. A `Date` is sent as RFC 3339 in UTC; a string is sent unchanged. */
  created?: Date | string | undefined;
}

/** Options of {@link page}. */
export type PageOptions = Options<PageProperties>;

/** Options shared by {@link view}, {@link text}, {@link image} and {@link barcode}. */
export type BoxOptions = Options<BoxProperties>;

/** Options of {@link view}. */
export type ViewOptions = Options<ViewProperties>;

/** Options of {@link text}. The page-number template is set with {@link pageNumber}. */
export type TextOptions = Options<Omit<TextProperties, "pageNumberText">>;

/** Options of {@link image}. */
export interface ImageOptions extends BoxOptions {
  /** HTTP(S) URL or a named destination starting with `#`. */
  href?: string | undefined;
  /** Reserve the parent font's descent after this inline image. */
  inlineBaseline?: boolean | undefined;
  /** On the baseline, sit with its middle half the parent font's x-height above the parent's baseline. */
  inlineMiddle?: boolean | undefined;
  /** Without a width, take the size of the file, a CSS pixel for each of its pixels, instead of filling the room. */
  pixelSize?: boolean | undefined;
  /** Bytes, base64 or a `data:` URL. Bytes are sent as standard padded base64. */
  src: BinaryInput;
}

/** Options of {@link barcode}. */
export interface BarcodeOptions extends BoxOptions {
  /** The symbology: `qr`, `pdf417`, `datamatrix` or `code128` (printable ASCII only). */
  format: BarcodeFormat;
  /** What the code holds, 1 to 4000 characters. `{pageNumber}` and `{totalPages}` are replaced on each page. */
  value: string;
  /** QR: `L`, `M` (the default), `Q` or `H`. PDF417: 0 to 8. Other formats refuse it. */
  errorCorrection?: BarcodeErrorCorrection | undefined;
  /** PDF417 data columns, from 1 to 30. */
  columns?: number | undefined;
}

/** Options of {@link svg}. */
export interface SvgOptions extends BoxOptions {
  /** HTTP(S) URL or a named destination starting with `#`. */
  href?: string | undefined;
  /** SVG markup, up to 128 KB, in the SVG namespace with a viewBox or dimensions. */
  src: string;
  /** On the baseline, sit with its middle half the parent font's x-height above the parent's baseline. */
  inlineMiddle?: boolean | undefined;
}

/** Options of {@link table}. */
export type TableOptions = Options<TableProperties> & Pick<TableProperties, "columns">;

/** Options of {@link chart}. */
export type ChartOptions = Options<ChartProperties> & Pick<ChartProperties, "kind">;

/** Options of {@link pageNumber}. */
export interface PageNumberOptions {
  /** The text style. */
  style?: Style | undefined;
  /** Repeat on every page. Defaults to `true`. */
  fixed?: boolean | undefined;
  /** Leave the page number off the first page. */
  hideOnFirstPage?: boolean | undefined;
}

/** The template {@link pageNumber} uses by default. */
export const DEFAULT_PAGE_NUMBER_TEMPLATE = "{pageNumber} / {totalPages}";

/** Flattens nested lists and drops nothing values. */
export function flattenChildren<T>(children: readonly Children<T>[]): T[] {
  const flat: T[] = [];
  const visit = (child: Children<T>): void => {
    if (child === null || child === undefined || typeof child === "boolean") {
      return;
    }
    if (isChildList(child)) {
      for (const nested of child) {
        visit(nested);
      }
      return;
    }
    flat.push(child);
  };
  for (const child of children) {
    visit(child);
  }
  return flat;
}

function isChildList<T>(value: Children<T>): value is readonly Children<T>[] {
  return Array.isArray(value);
}

function boxProperties(options: BoxOptions): BoxProperties {
  const properties: BoxProperties = {};
  if (options.fixed !== undefined) properties.fixed = options.fixed;
  if (options.hideOnFirstPage !== undefined) properties.hideOnFirstPage = options.hideOnFirstPage;
  if (options.wrap !== undefined) properties.wrap = options.wrap;
  if (options.break !== undefined) properties.break = options.break;
  if (options.breakSide !== undefined) properties.breakSide = options.breakSide;
  if (options.style !== undefined) properties.style = options.style;
  if (options.keepWithNext !== undefined) properties.keepWithNext = options.keepWithNext;
  if (options.role !== undefined) properties.role = options.role;
  if (options.alt !== undefined) properties.alt = options.alt;
  if (options.id !== undefined) properties.id = options.id;
  return properties;
}

/** Builds the document root. */
export function document(
  options: DocumentOptions = {},
  ...pages: readonly Children<PageNode>[]
): DocumentNode {
  const properties: DocumentProperties = {};
  if (options.title !== undefined) properties.title = options.title;
  if (options.author !== undefined) properties.author = options.author;
  if (options.lang !== undefined) properties.lang = options.lang;
  if (options.hyphenationExceptions !== undefined) {
    properties.hyphenationExceptions = options.hyphenationExceptions;
  }
  if (options.created !== undefined) {
    properties.created = options.created instanceof Date ? options.created.toISOString() : options.created;
  }
  if (options.conformance !== undefined) properties.conformance = options.conformance;
  if (options.facturX !== undefined) properties.facturX = options.facturX;
  if (options.associatedFiles !== undefined) properties.associatedFiles = options.associatedFiles;
  if (options.verification !== undefined) properties.verification = options.verification;
  return { type: "document", properties, children: flattenChildren(pages) };
}

/** Builds a page template; content that does not fit continues on new pages. */
export function page(
  options: PageOptions = {},
  ...children: readonly Children<BlockNode | FieldNode>[]
): PageNode {
  const properties: PageProperties = {};
  if (options.pageReset !== undefined) properties.pageReset = options.pageReset;
  if (options.pageGeometry !== undefined) properties.pageGeometry = options.pageGeometry;
  if (options.size !== undefined) properties.size = options.size;
  if (options.style !== undefined) properties.style = options.style;
  return { type: "page", properties, children: flattenChildren(children) };
}

/** Builds a native text, checkbox or radio widget for a page. */
export function field(properties: FieldNode["properties"]): FieldNode {
  return { type: "field", properties, children: [] };
}

function taggedBlockProperties(options: ViewOptions): ViewProperties {
  const properties: ViewProperties = boxProperties(options);
  if (options.namedStrings !== undefined) properties.namedStrings = options.namedStrings;
  if (options.keepTogether !== undefined) properties.keepTogether = options.keepTogether;
  if (options.level !== undefined) properties.level = options.level;
  if (options.lang !== undefined) properties.lang = options.lang;
  if (options.headerScope !== undefined) properties.headerScope = options.headerScope;
  if (options.columnSpan !== undefined) properties.columnSpan = options.columnSpan;
  if (options.rowSpan !== undefined) properties.rowSpan = options.rowSpan;
  if (options.tableHeaderId !== undefined) properties.tableHeaderId = options.tableHeaderId;
  if (options.headers !== undefined) properties.headers = options.headers;
  return properties;
}

/** Builds a flexbox container. */
export function view(options: ViewOptions = {}, ...children: readonly Children<BlockNode>[]): ViewNode {
  const properties = taggedBlockProperties(options);
  if (options.pageMask !== undefined) properties.pageMask = options.pageMask;
  if (options.runningName !== undefined) properties.runningName = options.runningName;
  if (options.runningContent !== undefined) properties.runningContent = options.runningContent;
  if (options.runningAlign !== undefined) properties.runningAlign = options.runningAlign;
  if (options.footnoteArea !== undefined) properties.footnoteArea = options.footnoteArea;
  if (options.endnoteArea !== undefined) properties.endnoteArea = options.endnoteArea;
  if (options.tableColumns !== undefined) properties.tableColumns = options.tableColumns;
  if (options.columns !== undefined) properties.columns = options.columns;
  return { type: "view", properties, children: flattenChildren(children) };
}

/** Builds a paragraph, or a span when nested in another text. Numbers become strings. */
export function text(options: TextOptions = {}, ...children: readonly Children<TextChild>[]): TextNode {
  const inline: InlineNode[] = flattenChildren(children).map((child) =>
    typeof child === "number" ? String(child) : child,
  );
  const properties: TextProperties = taggedBlockProperties(options);
  if (options.marginContent !== undefined) properties.marginContent = options.marginContent;
  if (options.pageTarget !== undefined) properties.pageTarget = options.pageTarget;
  if (options.textTarget !== undefined) properties.textTarget = options.textTarget;
  if (options.targetStyle !== undefined) properties.targetStyle = options.targetStyle;
  if (options.leader !== undefined) properties.leader = options.leader;
  if (options.footnoteCall !== undefined) properties.footnoteCall = options.footnoteCall;
  if (options.footnoteBlock !== undefined) properties.footnoteBlock = options.footnoteBlock;
  if (options.endnoteReference !== undefined) properties.endnoteReference = options.endnoteReference;
  if (options.inlineMiddle !== undefined) properties.inlineMiddle = options.inlineMiddle;
  if (options.href !== undefined) properties.href = options.href;
  if (options.floatExclusion !== undefined) properties.floatExclusion = options.floatExclusion;
  return { type: "text", properties, children: inline };
}

/** Builds a raster image (PNG or JPEG). Never split across pages. */
export function image(options: ImageOptions): ImageNode {
  const properties: ImageProperties = { src: toBase64Input(options.src), ...boxProperties(options) };
  if (options.inlineBaseline !== undefined) properties.inlineBaseline = options.inlineBaseline;
  if (options.pixelSize !== undefined) properties.pixelSize = options.pixelSize;
  if (options.inlineMiddle !== undefined) properties.inlineMiddle = options.inlineMiddle;
  if (options.href !== undefined) properties.href = options.href;
  return {
    type: "image",
    properties,
    children: [],
  };
}

/**
 * Builds a barcode drawn as vectors: QR, PDF417, Data Matrix or Code 128. Never split across
 * pages. Without a width or height it takes one point per module; the style's `color` sets the
 * dark modules.
 */
export function barcode(options: BarcodeOptions): BarcodeNode {
  const properties: BarcodeProperties = { format: options.format, value: options.value };
  if (options.errorCorrection !== undefined) properties.errorCorrection = options.errorCorrection;
  if (options.columns !== undefined) properties.columns = options.columns;
  return { type: "barcode", properties: { ...properties, ...boxProperties(options) }, children: [] };
}

/**
 * Builds inline SVG artwork, kept as vectors in the PDF. The engine draws the profile
 * {@link SvgNode} describes and refuses what lies outside it.
 */
export function svg(options: SvgOptions): SvgNode {
  const properties: SvgProperties = { src: options.src, ...boxProperties(options) };
  if (options.href !== undefined) properties.href = options.href;
  if (options.inlineMiddle !== undefined) properties.inlineMiddle = options.inlineMiddle;
  return { type: "svg", properties, children: [] };
}

/**
 * Builds a table from columns and rows. Each column is a header string or an object with a header,
 * width, align and style; each row lists one cell per column: a string, a number, `null` or a node.
 * The engine lays it out with a header row that repeats on every page and rows that never split.
 */
export function table(options: TableOptions): TableNode {
  const properties: TableProperties = { columns: options.columns };
  if (options.rows !== undefined) properties.rows = options.rows;
  if (options.style !== undefined) properties.style = options.style;
  if (options.headerStyle !== undefined) properties.headerStyle = options.headerStyle;
  if (options.rowStyle !== undefined) properties.rowStyle = options.rowStyle;
  if (options.repeatHeader !== undefined) properties.repeatHeader = options.repeatHeader;
  if (options.keepWithNext !== undefined) properties.keepWithNext = options.keepWithNext;
  if (options.break !== undefined) properties.break = options.break;
  if (options.id !== undefined) properties.id = options.id;
  return { type: "table", properties, children: [] };
}

/**
 * Builds a bar, line, area, pie, donut or scatter chart from its kind and data: `series` for all but
 * scatter, `points` for scatter. Add `alt` (and `dataTable`) so the chart is accessible.
 */
export function chart(options: ChartOptions): ChartNode {
  const properties: ChartProperties = { kind: options.kind };
  if (options.alt !== undefined) properties.alt = options.alt;
  if (options.categories !== undefined) properties.categories = options.categories;
  if (options.series !== undefined) properties.series = options.series;
  if (options.points !== undefined) properties.points = options.points;
  if (options.stacked !== undefined) properties.stacked = options.stacked;
  if (options.horizontal !== undefined) properties.horizontal = options.horizontal;
  if (options.legend !== undefined) properties.legend = options.legend;
  if (options.valueLabels !== undefined) properties.valueLabels = options.valueLabels;
  if (options.grid !== undefined) properties.grid = options.grid;
  if (options.dataTable !== undefined) properties.dataTable = options.dataTable;
  if (options.axis !== undefined) properties.axis = options.axis;
  if (options.style !== undefined) properties.style = options.style;
  if (options.keepWithNext !== undefined) properties.keepWithNext = options.keepWithNext;
  if (options.break !== undefined) properties.break = options.break;
  if (options.id !== undefined) properties.id = options.id;
  return { type: "chart", properties, children: [] };
}

/**
 * Builds a text node that shows the page number; `{pageNumber}` and `{totalPages}` are filled in.
 * It repeats on every page unless `fixed` is `false`.
 */
export function pageNumber(
  template: string = DEFAULT_PAGE_NUMBER_TEMPLATE,
  options: PageNumberOptions = {},
): TextNode {
  const properties: TextProperties = { fixed: options.fixed ?? true, pageNumberText: template };
  if (options.hideOnFirstPage !== undefined) properties.hideOnFirstPage = options.hideOnFirstPage;
  if (options.style !== undefined) properties.style = options.style;
  return { type: "text", properties, children: [] };
}
