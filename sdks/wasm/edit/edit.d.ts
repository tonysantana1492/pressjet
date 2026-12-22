import type { Renderer } from "./editor-runtime.js";
export type { FormValues, PdfMark, PdfBookmark, InspectedBookmark, PdfInfo, PdfMetadata, PdfRect, AnnotationEdit, PdfEdits } from "./editor-runtime.js";
export const readForm: Renderer["readForm"];
export const inspectPdf: Renderer["inspectPdf"];
export const extractAttachment: Renderer["extractAttachment"];
export const editPdf: Renderer["editPdf"];

export function prepareEditor(options?: {marks?: boolean}): Promise<void>;
export function releaseEditor(): void;
