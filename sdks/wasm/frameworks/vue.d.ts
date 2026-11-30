import type { App, VNode } from 'vue';
import type { Renderer, HtmlOptions, RenderResult } from "../index.js";
export function renderPdf(renderer: Renderer, app: App | VNode, options?: HtmlOptions): Promise<RenderResult>;
