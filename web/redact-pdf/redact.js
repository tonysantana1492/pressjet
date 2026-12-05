import { openPagePreview } from "../assets/playground-preview.js";

const byId = (id) => document.getElementById(id);
const status = byId("redact-status");
const surface = byId("redact-surface");
const sheet = byId("redact-pdf-page");
const marks = byId("redact-masks");
const pageInput = byId("redact-page-number");
const draw = byId("redact-draw");
const accept = byId("redact-accept");
const download = byId("redact-download");
const reviewStatus = byId("redact-review-status");
let source;
let referenceUrl;
let maskedUrl;
let viewer;
let work;
let fileRevision = 0;
let page = 1;
let count;
let regions = [];
let reviewed = new Set();
let reviewing = false;
let pointer;

function renderData(file, rectangles, signal) {
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL("../assets/render-worker.js", import.meta.url), { type: "module" });
    const finish = () => {
      clearTimeout(timer);
      signal.removeEventListener("abort", abort);
      worker.terminate();
    };
    const abort = () => {
      finish();
      reject(Error("Redaction cancelled."));
    };
    const timer = setTimeout(() => {
      finish();
      reject(Error("Redaction timed out. Choose a smaller PDF."));
    }, 45000);
    worker.onerror = () => {
      finish();
      reject(Error("Could not start the redaction engine."));
    };
    worker.onmessage = ({data}) => {
      finish();
      if (data.error) reject(Error(data.error));
      else resolve(data.pdf);
    };
    signal.addEventListener("abort", abort, {once: true});
    file.arrayBuffer().then(buffer => {
      if (!signal.aborted) worker.postMessage({
        visualRedaction: { source: new Uint8Array(buffer), rectangles },
      }, [buffer]);
    }).catch(error => {
      finish();
      reject(error);
    });
  });
}

function makeUrl(bytes) {
  return URL.createObjectURL(new Blob([bytes], {type: "application/pdf"}));
}

function discardMasked() {
  if (maskedUrl) URL.revokeObjectURL(maskedUrl);
  maskedUrl = undefined;
  reviewed = new Set();
  accept.checked = false;
  download.removeAttribute("href");
  download.hidden = true;
}

function setDraw(enabled) {
  draw.setAttribute("aria-pressed", String(enabled));
  surface.toggleAttribute("data-draw", enabled);
  pointer = undefined;
}

function updateControls() {
  const pending = Boolean(work);
  const hasPage = !surface.hidden;
  byId("redact-cancel").hidden = !pending;
  byId("redact-edit").hidden = reviewing;
  byId("redact-review").hidden = !reviewing;
  draw.hidden = reviewing;
  draw.disabled = !hasPage || pending;
  byId("redact-prev").disabled = !count || page <= 1;
  byId("redact-next").disabled = !count || page >= count;
  pageInput.disabled = !count;
  byId("redact-form").querySelector("button").disabled = !hasPage || pending || regions.length >= 256;
  byId("redact-prepare").disabled = pending || !regions.length;
  byId("redact-reviewed").disabled = !hasPage || reviewed.has(page);
  accept.disabled = reviewed.size !== count || !reviewing;
  download.hidden = accept.disabled || !accept.checked || !maskedUrl;
  if (!download.hidden) download.href = maskedUrl;
  reviewStatus.textContent = `${reviewed.size} of ${count} pages reviewed.`;
}

function drawMark(region) {
  const mark = document.createElement("span");
  mark.className = "redact-mask";
  mark.style.left = `${region.x * 100}%`;
  mark.style.top = `${region.y * 100}%`;
  mark.style.width = `${region.width * 100}%`;
  mark.style.height = `${region.height * 100}%`;
  marks.append(mark);
}

function repaintMarks(draft) {
  marks.replaceChildren();
  if (reviewing) return;
  for (const region of regions) if (region.page === page) drawMark(region);
  if (draft) drawMark(draft);
}

async function showPage(number) {
  if (!viewer || !Number.isInteger(number) || number < 1 || number > (count ?? Infinity)) return;
  const current = viewer;
  setDraw(false);
  page = number;
  pageInput.value = String(page);
  surface.hidden = true;
  repaintMarks();
  updateControls();
  try {
    if (await current.show(number) && current === viewer && page === number) {
      sheet.hidden = false;
      surface.hidden = false;
      updateControls();
    }
  } catch {
    if (viewer === current) status.textContent = "This page could not be previewed.";
  }
}

function openView(url, number) {
  viewer?.close();
  const current = openPagePreview(sheet, url, (pages) => {
    if (viewer !== current) return;
    count = pages;
    pageInput.max = String(count);
  });
  viewer = current;
  byId("redact-page-label").textContent = reviewing ? "Redacted copy" : "Source page";
  setDraw(false);
  updateControls();
  void showPage(number);
}

function paintRegions() {
  const list = byId("redact-regions");
  list.replaceChildren(...regions.map((region, index) => {
    const row = document.createElement("li");
    row.className = "packet-item";
    const description = document.createElement("span");
    description.textContent = `Page ${region.page} · ${Math.round(region.x * 100)}%, ${Math.round(region.y * 100)}% · ${Math.round(region.width * 100)}% × ${Math.round(region.height * 100)}%`;
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "btn xs";
    remove.textContent = "Remove";
    remove.setAttribute("aria-label", `Remove region ${index + 1} on page ${region.page}`);
    remove.addEventListener("click", () => {
      regions.splice(index, 1);
      paintRegions();
      (list.children[index]?.querySelector("button") ?? list.lastElementChild?.querySelector("button") ?? draw).focus();
    });
    row.append(description, remove);
    return row;
  }));
  repaintMarks();
  updateControls();
}

function addRegion({x, y, width, height}) {
  if (x + width > 1 + Number.EPSILON || y + height > 1 + Number.EPSILON) {
    status.textContent = "Keep the whole region inside the page.";
    return;
  }
  if (width < .001 || height < .001 || regions.length >= 256) {
    status.textContent = "Draw a larger region or remove another one first.";
    return;
  }
  regions.push({page, x, y, width: Math.min(width, 1 - x), height: Math.min(height, 1 - y)});
  status.textContent = `Region added on page ${page}.`;
  paintRegions();
}

byId("redact-file").addEventListener("change", async event => {
  const file = event.currentTarget.files[0];
  event.currentTarget.value = "";
  if (!file) return;
  const revision = ++fileRevision;
  work?.abort();
  const task = new AbortController();
  work = task;
  source = undefined;
  viewer?.close();
  viewer = undefined;
  if (referenceUrl) URL.revokeObjectURL(referenceUrl);
  referenceUrl = undefined;
  discardMasked();
  count = undefined;
  regions = [];
  reviewing = false;
  byId("redact-workspace").hidden = true;
  byId("redact-regions").inert = false;
  updateControls();
  status.textContent = "";
  try {
    if (!file.size || file.size > 16 * 1024 * 1024) throw Error("Choose a PDF of up to 16 MiB.");
    status.textContent = "Preparing reference pages on this device…";
    const bytes = await renderData(file, null, task.signal);
    if (revision !== fileRevision || task.signal.aborted) return;
    source = file;
    referenceUrl = makeUrl(bytes);
    byId("redact-file-name").textContent = file.name;
    byId("redact-workspace").hidden = false;
    openView(referenceUrl, 1);
    paintRegions();
    status.textContent = "Reference ready. Draw regions or enter their coordinates.";
  } catch (error) {
    if (revision === fileRevision) status.textContent = error.message;
  } finally {
    if (work === task) {
      work = undefined;
      updateControls();
    }
  }
});

byId("redact-prepare").addEventListener("click", async () => {
  if (!source || work || !regions.length) return;
  const task = new AbortController();
  work = task;
  const revision = fileRevision;
  const selection = regions.slice();
  byId("redact-regions").inert = true;
  setDraw(false);
  updateControls();
  status.textContent = "Preparing the masked copy…";
  try {
    const bytes = await renderData(source, selection, task.signal);
    if (revision !== fileRevision || task.signal.aborted) return;
    maskedUrl = makeUrl(bytes);
    reviewing = true;
    openView(maskedUrl, 1);
    status.textContent = "Review every page before downloading the copy.";
  } catch (error) {
    if (revision === fileRevision) status.textContent = error.message;
  } finally {
    if (work === task) {
      work = undefined;
      byId("redact-regions").inert = false;
      updateControls();
    }
  }
});

byId("redact-cancel").addEventListener("click", () => work?.abort());
byId("redact-back").addEventListener("click", () => {
  reviewing = false;
  const current = page;
  viewer?.close();
  discardMasked();
  openView(referenceUrl, current);
  status.textContent = "Edit your regions and prepare a new copy.";
});
byId("redact-reviewed").addEventListener("click", () => {
  reviewed.add(page);
  updateControls();
  if (page < count) byId("redact-next").focus();
  else if (!accept.disabled) accept.focus();
});
accept.addEventListener("change", updateControls);
byId("redact-prev").addEventListener("click", () => void showPage(page - 1));
byId("redact-next").addEventListener("click", () => void showPage(page + 1));
pageInput.addEventListener("change", () => {
  if (pageInput.checkValidity()) void showPage(pageInput.valueAsNumber);
});
byId("redact-form").addEventListener("submit", event => {
  event.preventDefault();
  if (work || surface.hidden || reviewing) return;
  const values = new FormData(event.currentTarget);
  addRegion({x: +values.get("left") / 100, y: +values.get("top") / 100,
    width: +values.get("width") / 100, height: +values.get("height") / 100});
});
draw.addEventListener("click", () => setDraw(draw.getAttribute("aria-pressed") !== "true"));

function point(event) {
  const box = surface.getBoundingClientRect();
  const fraction = (value, start, length) => Math.min(1, Math.max(0, (value - start) / length));
  return {x: fraction(event.clientX, box.left, box.width), y: fraction(event.clientY, box.top, box.height)};
}

function rectangle(start, end) {
  return {x: Math.min(start.x, end.x), y: Math.min(start.y, end.y),
    width: Math.abs(end.x - start.x), height: Math.abs(end.y - start.y)};
}

surface.addEventListener("pointerdown", event => {
  if (!surface.hasAttribute("data-draw") || !event.isPrimary || event.button !== 0) return;
  surface.setPointerCapture(event.pointerId);
  pointer = {id: event.pointerId, start: point(event)};
});
surface.addEventListener("pointermove", event => {
  if (pointer?.id === event.pointerId) repaintMarks(rectangle(pointer.start, point(event)));
});
surface.addEventListener("pointerup", event => {
  if (pointer?.id !== event.pointerId) return;
  const region = rectangle(pointer.start, point(event));
  setDraw(false);
  repaintMarks();
  addRegion(region);
});
surface.addEventListener("pointercancel", () => {
  pointer = undefined;
  repaintMarks();
});
addEventListener("pagehide", () => {
  work?.abort();
  viewer?.close();
  if (referenceUrl) URL.revokeObjectURL(referenceUrl);
  if (maskedUrl) URL.revokeObjectURL(maskedUrl);
});
