/**
 * JSX components. Each is a plain function that returns a node, so they also work without JSX.
 * Set `"jsxImportSource": "pressjet"` in `tsconfig.json` to write them as JSX.
 *
 * @module
 */

import {
  type BarcodeOptions,
  barcode,
  type TextOptions,
  type ViewOptions,
  DEFAULT_PAGE_NUMBER_TEMPLATE,
  type DocumentOptions,
  document,
  flattenChildren,
  image,
  type ImageOptions,
  type PageOptions,
  page,
  pageNumber,
  type SvgOptions,
  svg,
  type ChartOptions,
  chart,
  type TableOptions,
  table,
  text,
  view,
} from "./builders.js";
import type {
  BarcodeNode,
  BlockNode,
  DocumentNode,
  ImageNode,
  InlineNode,
  ChartNode,
  PageNode,
  PressjetNode,
  Style,
  SvgNode,
  TableNode,
  TextNode,
  ViewNode,
} from "./types.js";

/** The value of a fragment (`<>…</>`): its children, flattened. */
export type PressjetFragment = readonly (PressjetNode | string)[];

/** What a JSX expression produces: a node, or a fragment's children. */
export type PressjetElement = PressjetNode | PressjetFragment;

/** One JSX child. Nothing values (`null`, `undefined`, booleans) are dropped; numbers become text. */
export type JsxChild = PressjetElement | string | number | boolean | null | undefined;

/** The children a component receives: one child or a (nested) list. */
export type JsxChildren = JsxChild | readonly JsxChildren[];

/** Props shared by components that take children. */
export interface ChildrenProps {
  /** The children. */
  children?: JsxChildren | undefined;
}

/** Props of {@link Document}. */
export interface DocumentProps extends DocumentOptions, ChildrenProps {}

/** Props of {@link Page}. */
export interface PageProps extends PageOptions, ChildrenProps {}

/** Props of {@link View}. */
export interface ViewProps extends ViewOptions, ChildrenProps {}

/** Props of {@link Text}. */
export interface TextProps extends TextOptions, ChildrenProps {}

/** Props of {@link Image}. */
export interface ImageProps extends ImageOptions {}

/** Props of {@link Barcode}. */
export interface BarcodeProps extends BarcodeOptions {}

/** Props of {@link Svg}. */
export interface SvgProps extends SvgOptions {}

/** Props of {@link Chart}. */
export interface ChartProps extends ChartOptions {}

/** Props of {@link Table}. */
export interface TableProps extends TableOptions {}

/** Props of {@link PageNumber}. */
export interface PageNumberProps {
  /** The template; `{pageNumber}` and `{totalPages}` are filled in. Defaults to `"{pageNumber} / {totalPages}"`. */
  template?: string | undefined;
  /** The text style. */
  style?: Style | undefined;
  /** Repeat on every page. Defaults to `true`. */
  fixed?: boolean | undefined;
  /** Leave the page number off the first page. */
  hideOnFirstPage?: boolean | undefined;
}

/** Flattens JSX children into nodes and strings; numbers become strings and nothing is dropped. */
export function normalizeChildren(children: JsxChildren): (PressjetNode | string)[] {
  return flattenChildren<PressjetNode | string | number>([children]).map((child) =>
    typeof child === "number" ? String(child) : child,
  );
}

function describe(child: PressjetNode | string): string {
  return typeof child === "string" ? `text "${child.slice(0, 40)}"` : `<${child.type}>`;
}

function isBlock(child: PressjetNode | string): child is BlockNode {
  return (
    typeof child !== "string" &&
    (child.type === "view" ||
      child.type === "text" ||
      child.type === "image" ||
      child.type === "barcode" ||
      child.type === "svg" ||
      child.type === "table" ||
      child.type === "chart")
  );
}

function isInline(child: PressjetNode | string): child is InlineNode {
  return typeof child === "string" || child.type === "text" || child.type === "image";
}

function pagesOf(children: JsxChildren): PageNode[] {
  return normalizeChildren(children).map((child) => {
    if (typeof child !== "string" && child.type === "page") {
      return child;
    }
    throw new TypeError(`<Document> children must be <Page> elements, found ${describe(child)}`);
  });
}

function blocksOf(parent: string, children: JsxChildren): BlockNode[] {
  return normalizeChildren(children).map((child) => {
    if (isBlock(child)) {
      return child;
    }
    throw new TypeError(
      `<${parent}> children must be <View>, <Text>, <Image>, <Barcode>, <Svg>, <Table> or <Chart>, found ${describe(child)}`,
    );
  });
}

function inlinesOf(children: JsxChildren): InlineNode[] {
  return normalizeChildren(children).map((child) => {
    if (isInline(child)) {
      return child;
    }
    throw new TypeError(`<Text> children must be text, <Text> or <Image>, found ${describe(child)}`);
  });
}

/** The document root; its children are pages. */
export function Document({ children, ...options }: DocumentProps): DocumentNode {
  return document(options, pagesOf(children));
}

/** A page template; its children are views, text, images, barcodes, SVG artwork, tables and charts. */
export function Page({ children, ...options }: PageProps): PageNode {
  return page(options, blocksOf("Page", children));
}

/** A flexbox container; its children are views, text, images, barcodes, SVG artwork, tables and charts. */
export function View({ children, ...options }: ViewProps): ViewNode {
  return view(options, blocksOf("View", children));
}

/** A paragraph, or a span when nested in another `<Text>`. */
export function Text({ children, ...options }: TextProps): TextNode {
  return text(options, inlinesOf(children));
}

/** A raster image (PNG or JPEG). */
export function Image(props: ImageProps): ImageNode {
  return image(props);
}

/** A barcode drawn as vectors: QR, PDF417, Data Matrix or Code 128. */
export function Barcode(props: BarcodeProps): BarcodeNode {
  return barcode(props);
}

/** Inline SVG artwork, kept as vectors. */
export function Svg(props: SvgProps): SvgNode {
  return svg(props);
}

/** A table from columns and rows; the header row repeats on every page. */
export function Table(props: TableProps): TableNode {
  return table(props);
}

/** A bar, line, area, pie, donut or scatter chart, drawn as one figure. */
export function Chart(props: ChartProps): ChartNode {
  return chart(props);
}

/** The page number, as text that repeats on every page. */
export function PageNumber({
  template = DEFAULT_PAGE_NUMBER_TEMPLATE,
  ...options
}: PageNumberProps): TextNode {
  return pageNumber(template, options);
}
