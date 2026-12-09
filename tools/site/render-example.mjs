// Render playground examples with the site's WASM worker and report pages and diagnostics.
// node tools/site/render-example.mjs [--out dir] <mode/id>...   (e.g. html/invoice json/shipping-label)
import { readFile, writeFile } from "node:fs/promises";
import { loadCatalog, loadExample, resolveAssets, assetFetcher } from "../../web/assets/playground/catalog.js";

globalThis.self = globalThis;
const realFetch = globalThis.fetch;
globalThis.fetch = async (url) => {
  const href = String(url);
  if (!href.startsWith("file:")) return realFetch(url);
  return new Response(await readFile(new URL(href)), { headers: { "Content-Type": href.endsWith(".wasm") ? "application/wasm" : "application/octet-stream" } });
};
await import("../../web/assets/render-worker.js");

export async function renderRequest(request) {
  let response;
  globalThis.postMessage = (message) => { response = message; };
  await self.onmessage({ data: { ...request, inspect: true } });
  if (response.error) throw Error(response.error);
  return response;
}

export async function renderExample(catalog, mode, id) {
  const source = await loadExample(catalog, mode, id);
  const request = mode === "html"
    ? { html: source.html }
    : { template: JSON.parse(source.template), data: await resolveAssets(JSON.parse(source.data), assetFetcher(catalog)) };
  return renderRequest(request);
}

export const playgroundCatalog = () =>
  loadCatalog(new URL("../../web/assets/playground/", import.meta.url), (url) => globalThis.fetch(url));

if (import.meta.url === `file://${process.argv[1]}`) {
  const args = process.argv.slice(2);
  let out;
  if (args[0] === "--out") { out = args[1]; args.splice(0, 2); }
  const catalog = await playgroundCatalog();
  const targets = args.length ? args : [...catalog.html.map((i) => "html/" + i.id), ...catalog.json.map((i) => "json/" + i.id)];
  for (const target of targets) {
    const [mode, id] = target.split("/");
    try {
      const { pdf, elapsed, diagnostics = [], inspection } = await renderExample(catalog, mode, id);
      console.log(`${target}: ${inspection?.pages.length} pages, ${(pdf.byteLength / 1024).toFixed(0)} KiB, ${elapsed.toFixed(0)} ms`);
      const findings = inspection?.diagnostics ?? diagnostics;
      const seen = new Map();
      for (const d of findings) seen.set(d.message, (seen.get(d.message) ?? 0) + 1);
      for (const [message, count] of seen) console.log(`  ${count}× ${message}`);
      if (out) await writeFile(`${out}/${mode}-${id}.pdf`, pdf);
    } catch (error) {
      console.log(`${target}: ERROR ${error.message}`);
    }
  }
}
