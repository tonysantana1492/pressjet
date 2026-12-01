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
}
export interface RenderResult {
  pdf: Uint8Array;
  diagnostics: { code: string; message: string; severity: "warning" | "error"; fix: string }[];
}
export interface Renderer {
  renderDocument(layout: object): Promise<RenderResult>;
  renderHtml(html: string, options?: HtmlOptions): Promise<RenderResult>;
}
export function createRenderer(module: WebAssembly.Module, options?: { maxInputBytes?: number }): Renderer;
