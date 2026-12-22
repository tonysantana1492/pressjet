import { compile, compileCompressed } from "./web.js";

// Start the printer download without waiting for the JS renderer or font
// manifest. The packer substitutes a literal path for asset-aware bundlers.
async function initialize() {
  const url = new URL(PRESSJET_ENGINE_FILE, import.meta.url);
  const packed = url.pathname.endsWith(".pjz");
  const compiler = url.protocol === "file:" ? await import("#reader") : {compile, compileCompressed};
  const [module, { load }] = await Promise.all([
    (packed ? compiler.compileCompressed : compiler.compile)(url),
    import("./load.js"),
  ]);
  return load(module);
}

let pending;
export function getRenderer() {
  return pending ??= initialize().catch(error => {
    pending = undefined;
    throw error;
  });
}

export async function renderHtml(html, options) {
  return (await getRenderer()).renderHtml(html, options);
}

export async function renderDocument(layout) {
  return (await getRenderer()).renderDocument(layout);
}
