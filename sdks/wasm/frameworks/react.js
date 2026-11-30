import { renderToStaticMarkup } from "react-dom/server";

export function renderPdf(renderer, element, options) {
  return renderer.renderHtml(renderToStaticMarkup(element), options);
}
