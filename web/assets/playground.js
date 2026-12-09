// Playground page: edit a sample as JSON data or HTML, render it with the WebAssembly engine
// on this device, and preview or download the PDF. Nothing is uploaded.
import "./common.js";
import { readAsset } from "./bench.js";
import { prepareInvoiceData } from "./invoice-data.js";
import { renderOnDevice } from "./render.js";
import { createEditor } from "./editor.js";
import { openPagePreview } from "./playground-preview.js";
import { mountThumbnails } from "./playground-thumbnails.js";
import { showDiagnostics } from "./playground-inspector.js";

const $ = (selector) => document.querySelector(selector);
const [examples, invoices, pagedHtml] = await Promise.all([
  readAsset("examples.json"),
  readAsset("invoices.json"),
  readAsset("samples/paged-media.html.txt", "text"),
]);
const invoice = examples.find((item) => item.kind === "invoice");
const pagedMedia = {
  name: "Paged media",
  html: pagedHtml,
  image: "assets/samples/paged-media.png",
};
examples.push(pagedMedia);
const hasHtml = (item) => item === invoice || item === pagedMedia;
const slug = (name) => name.toLowerCase().replace(/[^a-z]+/g, "-");
const textarea = $("#source");
const tools = $("#playground-tools");
const previewDelay = 650;
// Monaco replaces the textarea once it loads; until then (or if it fails) the textarea is used.
let monaco;
const source = {
  get value() {
    return monaco ? monaco.value : textarea.value;
  },
  set value(text) {
    if (monaco) monaco.value = text;
    else textarea.value = text;
  },
};
let example = examples[0];
let input = "json";
const drafts = new Map();
let pdfUrl;
let pdfPreview;
let totalPages;
let selectedPage;
let previewRevision = 0;
let draftRevision = 0;
let activeRevision;
let renderTimer;
let renderRequested = false;
let composing = false;
let uploadId = 0;
const thumbnails = mountThumbnails($("#page-thumbnails"), $("#thumbnail-list"), (number) => showPage(number));

const exampleList = $("#examples");
exampleList.replaceChildren(...examples.map(item => new Option(item.label ?? item.name)));
exampleList.parentElement.hidden = false;
exampleList.addEventListener("change", () => {
  const item = examples[exampleList.selectedIndex];
  choose(item, item === pagedMedia ? "html" : item === invoice ? input : "json");
});
const inputButtons = [...document.querySelectorAll("#inputs button")];
for (const button of inputButtons) button.addEventListener("click", () => choose(example, button.dataset.input));

const key = () => slug(example.name) + ":" + input;
function sampleSource() {
  if (input === "html") return example.html ?? invoices.html.body.html;
  return JSON.stringify(example.input ?? example.data, null, 2);
}
let started = false;
function choose(item, mode) {
  if (started && example === item && input === mode) return;
  uploadId++;
  const isSwitching = started;
  if (isSwitching) drafts.set(key(), source.value);
  started = true;
  example = item;
  input = mode;
  exampleList.selectedIndex = examples.indexOf(item);
  for (const button of inputButtons) {
    const isHtml = button.dataset.input === "html";
    button.disabled = isHtml ? !hasHtml(item) : item === pagedMedia;
    button.title = button.disabled ? "Choose a sample that supports this input." : "";
    button.setAttribute("aria-pressed", String(button.dataset.input === mode));
  }
  source.value = drafts.get(key()) ?? sampleSource();
  if (monaco) monaco.language = mode === "html" ? "html" : "json";
  $("#file-name").textContent = item === pagedMedia
    ? "paged-media.html"
    : mode === "html" ? "invoice.html" : slug(item.name) + ".data.json";
  $("#paged-media").hidden = item !== pagedMedia;
  showSample();
  if (isSwitching) scheduleRender();
}
function clearResult() {
  previewRevision++;
  pdfPreview?.close();
  pdfPreview = undefined;
  totalPages = undefined;
  selectedPage = undefined;
  $("#page-controls").hidden = true;
  $("#current-page").textContent = "";
  $("#inspector").hidden = true;
  $("#diagnostic-list").replaceChildren();
  $("#stage").querySelector("iframe")?.remove();
  $("#pdf-actions").hidden = true;
  $("#open-pdf").hidden = true;
  $("#download").removeAttribute("href");
  $("#open-pdf").removeAttribute("href");
  thumbnails.update(undefined, undefined, undefined);
  if (pdfUrl) URL.revokeObjectURL(pdfUrl);
  pdfUrl = undefined;
}

function showSample() {
  clearResult();
  const images = example.images ?? [input === "html" && example === invoice
    ? "assets/invoice-html.png" : example.image];
  $("#proof").hidden = false;
  $("#proof").src = "../" + images[0];
  $("#proof").alt = example.name + ", page 1 of the sample PDF";
  $("#page-info").textContent = "Sample · first page";
  setStatus("", "Preview updates automatically as you edit.");
}
function setStatus(state, text) {
  $("#led").className = "led " + state;
  const status = $("#status-text");
  if (status.textContent !== text) status.textContent = text;
}
function setDraftStatus(state, text) {
  setStatus(state, pdfUrl ? text + " The preview shows the last rendered PDF." : text);
}
function scheduleRender() {
  draftRevision++;
  renderRequested = false;
  clearTimeout(renderTimer);
  $("#inspector").hidden = true;
  $("#download").hidden = true;
  $("#open-pdf").hidden = true;
  setDraftStatus("run", "Preview update pending…");
  if (!composing) renderTimer = setTimeout(render, previewDelay);
}

function startComposition() {
  composing = true;
}
function endComposition() {
  composing = false;
  scheduleRender();
}

async function showPage(number, box, focus = false) {
  const current = previewRevision;
  if (!pdfUrl || !Number.isInteger(number) || number < 1 || number > (totalPages ?? Infinity)) return;
  selectedPage = number;
  thumbnails.update(pdfUrl, totalPages, selectedPage);
  $("#page-number").value = number;
  $("#previous-page").disabled = number === 1;
  $("#next-page").disabled = number === totalPages;
  const status = $("#current-page");
  status.textContent = `Loading page ${number}…`;
  if (focus) $("#playground-preview").focus();
  try {
    if (await pdfPreview.show(number, box) && current === previewRevision) {
      $("#rendered-page").hidden = false;
      $("#stage iframe").hidden = true;
      status.textContent = `Page ${number} of ${totalPages}`;
    }
  } catch {
    if (current !== previewRevision) return;
    $("#rendered-page").hidden = true;
    $("#stage iframe").hidden = false;
    $("#stage iframe").src = `${pdfUrl}#page=${number}`;
    status.textContent = "Using the browser PDF preview.";
  }
}

function showSourceLine(line) {
  if (monaco) {
    monaco.revealLine(line);
    return;
  }
  const lines = textarea.value.split("\n");
  const offset = lines.slice(0, line - 1).reduce((length, text) => length + text.length + 1, 0);
  textarea.focus();
  textarea.setSelectionRange(offset, offset + (lines[line - 1]?.length ?? 0));
  textarea.scrollTop = (line - 1) * parseFloat(getComputedStyle(textarea).lineHeight);
}

$("#previous-page").addEventListener("click", () => showPage(selectedPage - 1));
$("#next-page").addEventListener("click", () => showPage(selectedPage + 1));
$("#go-to-page").addEventListener("submit", (event) => {
  event.preventDefault();
  showPage($("#page-number").valueAsNumber);
});

async function render() {
  clearTimeout(renderTimer);
  renderRequested = false;
  if (composing) return;
  const current = draftRevision;
  if (activeRevision !== undefined) {
    renderRequested = activeRevision !== current;
    return;
  }
  activeRevision = current;
  $("#busy").hidden = Boolean(pdfUrl);
  setDraftStatus("run", "Rendering on this device…");
  try {
    let request;
    if (input === "html") request = { html: source.value };
    else {
      const data = JSON.parse(source.value);
      request = { template: example.template, data: example.kind === "invoice" ? prepareInvoiceData(data) : data };
    }
    const { pdf, elapsed, diagnostics = [], inspection } = await renderOnDevice({ ...request, inspect: true });
    if (current !== draftRevision) return;
    const nextPage = Math.min(selectedPage ?? 1, inspection?.pages.length || 1);
    clearResult();
    pdfUrl = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
    $("#proof").hidden = true;
    const frame = document.createElement("iframe");
    frame.title = "Rendered PDF";
    frame.src = pdfUrl;
    $("#stage").prepend(frame);
    $("#download").href = $("#open-pdf").href = pdfUrl;
    $("#download").download = slug(example.name) + ".pdf";
    $("#download").hidden = false;
    $("#pdf-actions").hidden = false;
    $("#open-pdf").hidden = false;
    const size = (pdf.byteLength / 1024).toFixed(1) + " KiB";
    function showPageCount(pages) {
      totalPages = pages;
      thumbnails.update(pdfUrl, pages, selectedPage);
      $("#page-number").max = pages ?? "";
      $("#page-info").textContent = pages ? `${pages} ${pages === 1 ? "page" : "pages"} · ${size}` : size;
      $("#page-controls").hidden = !pages;
      $("#next-page").disabled = selectedPage === pages;
    }
    showPageCount(inspection?.pages.length);
    pdfPreview = openPagePreview($("#rendered-page"), pdfUrl, showPageCount);
    showPage(nextPage);
    showDiagnostics($("#inspector"), $("#diagnostic-summary"), $("#diagnostic-list"), {
      diagnostics, inspection, input,
      goToPage: (page, box) => showPage(page, box, true),
      goToLine: showSourceLine,
    });
    setStatus("", "PDF ready · " + elapsed.toFixed(1) + " ms");
  } catch (error) {
    if (current === draftRevision) {
      setDraftStatus("err", error instanceof SyntaxError ? "Fix the JSON to update the preview. " + error.message : error.message);
    }
  } finally {
    $("#busy").hidden = true;
    activeRevision = undefined;
    if (renderRequested) void render();
  }
}
function closeTools() {
  if (!tools.open) return;
  tools.open = false;
  tools.querySelector("summary").focus({ preventScroll: true });
}
tools.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && tools.open) {
    event.preventDefault();
    closeTools();
  }
});
document.addEventListener("click", (event) => {
  if (!tools.contains(event.target)) tools.open = false;
});
$("#render").addEventListener("click", () => {
  closeTools();
  void render();
});
textarea.addEventListener("keydown", (event) => {
  if (!event.isComposing && (event.metaKey || event.ctrlKey) && event.key === "Enter") render();
});
textarea.addEventListener("compositionstart", startComposition);
textarea.addEventListener("compositionend", endComposition);
textarea.addEventListener("input", () => {
  uploadId++;
  scheduleRender();
});
async function openFile(event) {
  const file = event.target.files[0];
  event.target.value = "";
  if (!file) return;
  closeTools();
  const current = ++uploadId;
  if (file.size > 2 * 1024 * 1024) {
    setStatus("err", "Choose an HTML or JSON file smaller than 2 MB.");
    return;
  }
  try {
    const text = await file.text();
    if (current !== uploadId) return;
    const html = /\.html?$/i.test(file.name) || file.type === "text/html";
    if (event.target.id === "paged-upload" && !html) {
      setStatus("err", "Choose an HTML file to try paged media.");
      return;
    }
    const item = html
      ? (hasHtml(example) ? example : invoice)
      : (example === pagedMedia ? invoice : example);
    choose(item, html ? "html" : "json");
    source.value = text;
    $("#file-name").textContent = file.name;
    showSample();
    scheduleRender();
  } catch {
    if (current === uploadId) setStatus("err", "Could not read the selected file.");
  }
}
$("#upload").addEventListener("change", openFile);
$("#paged-upload").addEventListener("change", openFile);

// Links can select a sample and, for Invoice, choose between HTML and JSON.
const params = new URLSearchParams(location.search);
const wanted = examples.find((item) => slug(item === invoice ? "invoice" : item.name) === params.get("example")) ?? example;
const startMode = wanted === pagedMedia || (wanted === invoice && params.get("input") === "html") ? "html" : "json";
choose(wanted, startMode);
if (params.has("example")) render();

createEditor(textarea, { language: input === "html" ? "html" : "json", minimap: innerWidth > 1100 })
  .then((editor) => {
    editor.language = input;
    editor.value = textarea.value;
    monaco = editor;
    editor.onRun(render);
    editor.editor.onDidCompositionStart(startComposition);
    editor.editor.onDidCompositionEnd(endComposition);
  })
  .catch((error) => console.warn(error));
