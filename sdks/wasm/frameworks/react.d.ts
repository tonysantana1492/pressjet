import type { ReactNode } from 'react';
import type { Renderer, HtmlOptions, RenderResult } from "../index.js";
export function renderPdf(renderer: Renderer, element: ReactNode, options?: HtmlOptions): Promise<RenderResult>;
