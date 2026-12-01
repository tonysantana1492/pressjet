import type { ReactElement } from "react";
import type { Renderer, RenderResult } from "../index.js";

export function toDocument(element: ReactElement): Promise<object>;
export function renderPdf(renderer: Renderer, element: ReactElement): Promise<RenderResult>;
