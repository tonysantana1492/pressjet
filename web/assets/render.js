// Render PDFs on the visitor's device with the PressJet WebAssembly engine in a worker.
let idleWorker;

export function renderOnDevice(request, transfer = []) {
  return new Promise((resolve, reject) => {
    const worker = idleWorker ?? new Worker(new URL("./render-worker.js", import.meta.url), { type: "module" });
    idleWorker = undefined;
    const finish = (reuse = false) => {
      clearTimeout(timer);
      worker.onmessage = null;
      worker.onerror = null;
      if (reuse && !idleWorker) idleWorker = worker;
      else worker.terminate();
    };
    const timer = setTimeout(() => {
      finish();
      reject(Error("The local render timed out. Try a smaller batch."));
    }, 60000);
    worker.onerror = () => {
      finish();
      reject(Error("Could not start the browser renderer. Reload and try again."));
    };
    worker.onmessage = ({ data: result }) => {
      finish(!result.error);
      if (result.error) reject(Error(result.error));
      else resolve(result);
    };
    worker.postMessage(request, transfer);
  });
}

// Repeat one HTML document as a batch: its styles once, its body once per page.
export function batchHtml(html, pages) {
  const styles = (html.match(/<style[\s\S]*?<\/style>/gi) ?? []).join("\n");
  let body = html.replace(/<style[\s\S]*?<\/style>/gi, "");
  const inner = body.match(/<body[^>]*>([\s\S]*)<\/body>/i);
  body = inner ? inner[1] : body.replace(/<!doctype[^>]*>|<\/?html[^>]*>|<head[\s\S]*?<\/head>/gi, "");
  const copies = Array.from({ length: pages }, (_, index) =>
    `<section style="break-before: ${index ? "page" : "auto"}">${body}</section>`,
  );
  const result = styles + copies.join("");
  if (new Blob([result]).size > 2 * 1024 * 1024) {
    throw Error(`This HTML repeated ${pages} times is over the 2 MB browser limit. Pick the 20-page batch.`);
  }
  return result;
}

// Needle position for a speed gauge: pages per second on a log scale from 1 to 1,000.
export function pagesPerSecondFraction(pages, milliseconds) {
  const perSecond = pages / (milliseconds / 1000);
  return Math.max(0.02, Math.min(1, Math.log10(Math.max(1, perSecond)) / 3));
}
