import type { Renderer } from "./runtime.js";
export type { Renderer, HtmlOptions, RenderResult, Diagnostic, PdfStandard } from "./runtime.js";
export function getRenderer(): Promise<Renderer>;
export const renderHtml: Renderer["renderHtml"];
export const renderDocument: Renderer["renderDocument"];
