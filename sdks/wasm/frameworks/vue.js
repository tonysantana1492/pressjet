import { renderToString } from "vue/server-renderer";

export async function renderPdf(renderer, app, options) {
  return renderer.renderHtml(await renderToString(app), options);
}
