export interface HtmlOptions {
  stylesheets?: string[];
  images?: Record<string, string>;
  fonts?: Array<{ src: string; family?: string; weight?: number; style?: "normal" | "italic" | "oblique" }>;
  fontFamily?: string;
  lang?: string;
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
