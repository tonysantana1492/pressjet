import { getRenderer } from "./index.js";

export async function renderPdf(element, options) {
  // React can serialize as soon as its adapter arrives while Wasm streams.
  const [renderer, html] = await Promise.all([
    getRenderer(),
    import("react-dom/server").then(({ renderToStaticMarkup }) => renderToStaticMarkup(element)),
  ]);
  return renderer.renderHtml(html, options);
}
