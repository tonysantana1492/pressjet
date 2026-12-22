export type PdfStandard = 'pdf-a-2b' | 'pdf-a-3b' | 'pdf-a-4' | 'pdf-a-4f' | 'pdf-ua-1' | 'pdf-ua-2';

export interface HtmlOptions {
  onMissingResource?: "error" | "browser" | "omit";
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
}
export interface RenderResult {
  pdf: Uint8Array;
  diagnostics: Diagnostic[];
}
export interface Renderer {
  /** Discard the idle guest after earlier jobs. Returns detached guest capacity in bytes. */
  releaseMemory(): Promise<number>;
  preload(names: readonly string[]): Promise<void>;
  renderHtml(html: string, options?: HtmlOptions | null): Promise<RenderResult>;
  renderDocument(layout: object): Promise<RenderResult>;
}
export function createCompactRenderer(module: WebAssembly.Module, options: {
  readFont(name: string): Promise<Uint8Array | ArrayBuffer> | Uint8Array | ArrayBuffer;
  readPatterns?(name: string): Promise<Uint8Array | ArrayBuffer> | Uint8Array | ArrayBuffer;
  /** Allow detaching ArrayBuffers returned by asset readers. Defaults to false. */
  transferAssets?: boolean;
  maxInputBytes?: number;
}): Renderer;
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
