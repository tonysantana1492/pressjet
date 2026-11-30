import { renderToString } from "preact-render-to-string";

export function renderPdf(renderer, element, options) {
  return renderer.renderHtml(renderToString(element), options);
}
