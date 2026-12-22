
export interface OpenPdf {
  inspect(): Promise<import("./edit.js").PdfInfo>;
  readForm(): Promise<import("./edit.js").FormValues>;
  fillForm(values: import("./edit.js").FormValues, options?: { flatten?: boolean }): this;
  optimize(): this;
  save(options?: import("./edit.js").PdfEdits): Promise<Uint8Array>;
}
export declare const PressJet: {
  html(html: string, options?: import("./runtime.js").HtmlOptions): Promise<Uint8Array>;
  document(layout: object): Promise<Uint8Array>;
  react(element: unknown, options?: import("./runtime.js").HtmlOptions): Promise<Uint8Array>;
  edit(pdf: Uint8Array, options: import("./edit.js").PdfEdits): Promise<Uint8Array>;
  open(pdf: Uint8Array): Promise<OpenPdf>;
};
