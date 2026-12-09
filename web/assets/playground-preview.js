// Load the site-pinned PDF.js assets once. Each preview owns its PDF worker.
export async function pdfViewer() {
  const { getDocument, GlobalWorkerOptions } = await import("./runtime/pdfjs/pdf.mjs");
  const assets = new URL("./runtime/pdfjs/", import.meta.url).href;
  GlobalWorkerOptions.workerSrc = assets + "pdf.worker.mjs";
  // A string is fetched as a URL; bytes (a Uint8Array) are read directly.
  return (source) => getDocument({
    ...(typeof source === "string" ? { url: source } : { data: source }),
    cMapUrl: assets + "cmaps/",
    standardFontDataUrl: assets + "standard_fonts/",
    wasmUrl: assets + "wasm/",
    iccUrl: assets + "iccs/",
  });
}

// Render one page at a time. The browser's native viewer stays available as a fallback.
export function openPagePreview(sheet, url, onReady = () => {}, { width = 1640, height = 2400 } = {}) {
  let loading;
  let drawing;
  let revision = 0;
  let closed = false;
  const ready = pdfViewer().then((load) => {
    if (closed) return;
    loading = load(url);
    return loading.promise;
  }).then(document => {
    if (!closed && document) onReady?.(document.numPages);
    return document;
  });


  return {
    async show(number, highlight, turns = 0) {
      const current = ++revision;
      drawing?.cancel();
      try {
        const pdf = await ready;
        if (closed || current !== revision) return false;
        const page = await pdf.getPage(number);
        if (closed || current !== revision) return false;
        const rotation = (page.rotate + 90 * turns) % 360;
        const original = page.getViewport({ scale: 1, rotation });
        const scale = Math.min(width / original.width, height / original.height);
        const viewport = page.getViewport({ scale, rotation });
        const canvas = document.createElement("canvas");
        canvas.width = Math.max(1, Math.ceil(viewport.width));
        canvas.height = Math.max(1, Math.ceil(viewport.height));
        canvas.setAttribute("role", "img");
        canvas.setAttribute("aria-label", `PDF page ${number} of ${pdf.numPages}`);
        drawing = page.render({ canvas, viewport });
        await drawing.promise;
        if (closed || current !== revision) return false;
        sheet.replaceChildren(canvas);
        if (highlight && rotation === 0) {
          const marker = document.createElement("span");
          marker.className = "highlight";
          marker.setAttribute("aria-hidden", "true");
          marker.style.left = `${100 * highlight.x / original.width}%`;
          marker.style.top = `${100 * highlight.y / original.height}%`;
          marker.style.width = `${100 * highlight.width / original.width}%`;
          marker.style.height = `${100 * highlight.height / original.height}%`;
          sheet.append(marker);
        }
        return true;
      } catch (error) {
        if (closed || current !== revision || error.name === "RenderingCancelledException") return false;
        throw error;
      }
    },
    close() {
      closed = true;
      drawing?.cancel();
      loading?.destroy().catch(() => {});
      sheet.replaceChildren();
      sheet.hidden = true;
    },
  };
}
