import type { VNode } from 'preact';
import type { Renderer, HtmlOptions, RenderResult } from "../index.js";
export function renderPdf(renderer: Renderer, element: VNode<any>, options?: HtmlOptions): Promise<RenderResult>;
