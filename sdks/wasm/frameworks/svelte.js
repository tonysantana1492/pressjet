import { render } from "svelte/server";

export async function renderPdf(renderer, component, props, options) {
  const { head, body } = await render(component, { props });
  return renderer.renderHtml(`<!doctype html><html><head>${head}</head><body>${body}</body></html>`, options);
}
