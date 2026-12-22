import React from "react";
import { renderPdf } from "@pressjet/wasm-browser/react";
import { Sheet, css } from "./sheet.jsx";
export async function render(pages) {
  return (await renderPdf(<Sheet pages={pages}/>, {stylesheets:[css]})).pdf;
}
