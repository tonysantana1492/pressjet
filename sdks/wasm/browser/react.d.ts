import type { ReactNode } from "react";
import type { HtmlOptions, RenderResult } from "./runtime.js";
export function renderPdf(element: ReactNode, options?: HtmlOptions): Promise<RenderResult>;
