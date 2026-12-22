export type PdfStandard = 'pdf-a-2b' | 'pdf-a-3b' | 'pdf-a-4' | 'pdf-a-4f' | 'pdf-ua-1' | 'pdf-ua-2';

export interface HtmlOptions {
  stylesheets?: string[];
  images?: Record<string, string>;
  fonts?: Array<{ src: string; family?: string; weight?: number; style?: "normal" | "italic" | "oblique" }>;
  fontFamily?: string;
  lang?: string;
  /** PDF profile for HTML rendered inside the worker. */
  profile?: 'standard' | PdfStandard;
  conformance?: PdfStandard | PdfStandard[];
  created?: string;
  facturX?: string;
  /** Also return how the render was made, as `inspection`. Not sent to the HTML compiler. */
  inspect?: boolean;
  /** With `inspect`: list the boxes and breaks of these pages only, from 1, both ends included. */
  pages?: InspectOptions["pages"];
}
export interface InspectOptions {
  /** Also return how the render was made, as `inspection`. */
  inspect?: boolean;
  /** With `inspect`: list the boxes and breaks of these pages only, from 1, both ends included. */
  pages?: { from: number; to: number };
}
export interface RenderResult {
  pdf: Uint8Array;
  /** The HTML compiler's diagnostics; empty for a native layout. `inspection.diagnostics` lists them too. */
  diagnostics: Diagnostic[];
  /** Present only when the render was asked to `inspect`. */
  inspection?: Inspection;
}
export interface MergeInputInfo {
  pages: number;
  /** The source catalog carries an AcroForm. */
  hasForm: boolean;
}
export type FormValues = Record<string, string | boolean | string[] | null>;
export type PdfMark = {
  /** One-based pages. Omit both coordinates to center on each displayed page. */
  pages: "all" | readonly number[];
  width: number;
  height: number;
  content: object;
} & ({ x: number; y: number } | { x?: never; y?: never });
export type PdfMetadata = Partial<Record<"title" | "author" | "subject" | "keywords" | "creator", string>>;
export type PdfRect = [number, number, number, number];
export interface PdfBookmark { title: string; page: number; children?: PdfBookmark[] }
export interface InspectedBookmark { title: string; page: number | null; children: InspectedBookmark[] }
export type AnnotationEdit = { page: number } & (
  | { type: "link"; index?: number; rect: PdfRect; url: string }
  | { type: "note"; index?: number; rect: PdfRect; text: string }
  | { type: "highlight" | "underline" | "strikeout" | "square"; index?: number; rect: PdfRect; text?: string }
  | { type: "remove"; index: number }
);
export interface PdfInfo {
  metadata: PdfMetadata;
  bookmarks: InspectedBookmark[];
  xmp: string | null;
  attachments: string[];
  pages: Array<{
    images: Array<{ forms?: string[]; name: string; width: number; height: number }>;
    annotations: Array<{ index: number; type: string; rect: PdfRect | null; url: string | null; text: string | null }>;
  }>;
}
export interface PdfEdits {
  /** Standard Helvetica, raw PDF coordinates at the text baseline, one-based pages. */
  drawText?: readonly { page: number; x: number; y: number; size: number; text: string }[];
  optimize?: boolean;
  bookmarks?: PdfBookmark[];
  xmp?: string;
  replaceText?: readonly { page: number; find: string; replace: string; unique?: boolean;
    box?: {x: number; y: number; width: number; height: number}; style?: object }[];
  replaceImages?: readonly { page: number; forms?: string[]; name: string; data: Uint8Array }[];
  metadata?: Partial<Record<keyof PdfMetadata, string | null>>;
  annotations?: readonly AnnotationEdit[];
  attachments?: readonly { name: string; data: Uint8Array | null }[];
  /** Append a revision. All previous bytes remain recoverable. */
  incremental?: boolean;
  values?: FormValues;
  flatten?: boolean;
  marks?: readonly PdfMark[];
  fonts?: HtmlOptions["fonts"];
}
export interface Renderer {
  inspectPdf(pdf: Uint8Array): Promise<PdfInfo>;
  extractAttachment(pdf: Uint8Array, name: string): Promise<Uint8Array>;
  /** Read transferable field values, omitting signatures and push buttons. */
  readForm(pdf: Uint8Array): Promise<FormValues>;
  /** Fill, optionally flatten, then paint marks. Returns a new PDF. */
  editPdf(pdf: Uint8Array, options: PdfEdits): Promise<Uint8Array>;
  inspectMergeInput(pdf: Uint8Array): Promise<MergeInputInfo>;
  mergePdfs(pdfs: readonly Uint8Array[]): Promise<Uint8Array>;
  assemblePages(pdfs: readonly Uint8Array[], selection: readonly { document: number; page: number; turns?: number }[]): Promise<Uint8Array>;
  /** With null, create the unmasked reference. Regions use fractions of the displayed page. */
  visualRedaction(pdf: Uint8Array, rectangles?: { page: number; x: number; y: number; width: number; height: number }[] | null): Promise<Uint8Array>;
  renderDocument(layout: object, options?: InspectOptions | null): Promise<RenderResult>;
  renderHtml(html: string, options?: HtmlOptions | null): Promise<RenderResult>;
}

/** How far a node reaches past each edge it passes, in points. */
export interface Overflow {
  top?: number;
  right?: number;
  bottom?: number;
  left?: number;
}

/** One finding of the layout checker (`spec/check.schema.json`). */
export interface Diagnostic {
  code: string;
  severity: "error" | "warning" | "info";
  source?: string;
  line?: number;
  element?: string;
  /** A JSON Pointer into the document; empty for the document itself. */
  pointer: string;
  /** The first page the problem appears on; absent for problems found before layout. */
  page?: number;
  message: string;
  fix: string;
  characters?: string[];
  count?: number;
  overflow?: Overflow;
  lines?: number;
  width?: number;
  filled?: number;
  dpi?: number;
  lineHeight?: number;
  fontSize?: number;
  module?: number;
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
  display?: "block" | "flex";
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
export type InspectionBorderStyle = "solid" | "dashed" | "dotted";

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
   * HTML and layout findings, errors first. Layout warnings fill remaining slots up to 50.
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
  /** Omitted layout warnings, called `dropped` in /v1/check. */
  omittedDiagnostics: number;
}
/**
 * The JSON Pointer in the layout of node `id` of an inspection report: `""` for the document, then
 * `/children/{index}` for each level down the node's parents, as `inspection.nodes` links them.
 * Throws a `RangeError` when the report does not list the node, one of its parents, or the index of
 * a node below the document.
 */
export function inspectionPointer(inspection: Inspection, id: number): string;
export function createRenderer(module: WebAssembly.Module, options?: { maxInputBytes?: number }): Renderer;
