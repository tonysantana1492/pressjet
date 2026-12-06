// Playground page: edit a sample as JSON data or HTML, render it with the WebAssembly engine
// on this device, and preview or download the PDF. Nothing is uploaded.
import { singleSelection } from "./common.js";
import { readAsset } from "./bench.js";
import { prepareInvoiceData } from "./invoice-data.js";
import { renderOnDevice } from "./render.js";
import { createEditor } from "./editor.js";
import { openPagePreview } from "./playground-preview.js";
import { mountThumbnails } from "./playground-thumbnails.js";
import { showDiagnostics } from "./playground-inspector.js";

const $ = (selector) => document.querySelector(selector);
const [examples, invoices] = await Promise.all([readAsset("examples.json"), readAsset("invoices.json")]);
const slug = (name) => name.toLowerCase().replace(/[^a-z]+/g, "-");
const textarea = $("#source");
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
let revision = 0;
let uploadId = 0;
const thumbnails = mountThumbnails($("#page-thumbnails"), $("#thumbnail-list"), (number) => showPage(number));

const exampleList = $("#examples");
for (const [index, item] of examples.entries()) {
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("role", "radio");
  button.setAttribute("aria-checked", String(index === 0));
  button.textContent = item.kind === "invoice" ? "Invoice" : item.label ?? item.name;
  if (item.label) button.setAttribute("aria-label", item.name);
  button.dataset.example = index;
  exampleList.append(button);
}
exampleList.hidden = false;
const exampleChoice = singleSelection(exampleList, (button) => {
  const item = examples[Number(button.dataset.example)];
  choose(item, item.kind === "invoice" ? input : "json");
}, { initialize: false });
const inputButtons = [...document.querySelectorAll("#inputs button")];
for (const button of inputButtons) button.addEventListener("click", () => choose(example, button.dataset.input));

const key = () => slug(example.name) + ":" + input;
function sampleSource() {
  if (input === "html") return invoices.html.body.html;
  return JSON.stringify(example.input ?? example.data, null, 2);
}
let started = false;
function choose(item, mode) {
  if (started && example === item && input === mode) return;
  uploadId++;
  if (started) drafts.set(key(), source.value);
  started = true;
  example = item;
  input = mode;
  exampleChoice.select(exampleList.children[examples.indexOf(item)], { notify: false });
  for (const button of inputButtons) {
    const disabled = button.dataset.input === "html" && item.kind !== "invoice";
    button.disabled = disabled;
    button.title = disabled ? "The HTML sample is the invoice. Pick Invoice to edit HTML." : "";
    button.setAttribute("aria-pressed", String(button.dataset.input === mode));
  }
  source.value = drafts.get(key()) ?? sampleSource();
  if (monaco) monaco.language = mode === "html" ? "html" : "json";
  $("#file-name").textContent = mode === "html" ? "invoice.html" : slug(item.name) + ".data.json";
  showSample();
}
function clearResult() {
  revision++;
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
  const images = example.images ?? [input === "html" ? "assets/invoice-html.png" : example.image];
  $("#proof").hidden = false;
  $("#proof").src = "../" + images[0];
  $("#proof").alt = example.name + ", page 1 of the sample PDF";
  $("#page-info").textContent = "Sample · first page";
  setStatus("", "Sample preview · Press Render to generate the PDF on this device.");
}
function setStatus(state, text) {
  $("#led").className = "led " + state;
  $("#status-text").textContent = text;
}

async function showPage(number, box, focus = false) {
  const current = revision;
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
    if (await pdfPreview.show(number, box) && current === revision) {
      $("#rendered-page").hidden = false;
      $("#stage iframe").hidden = true;
      status.textContent = `Page ${number} of ${totalPages}`;
    }
  } catch {
    if (current !== revision) return;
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
  const button = $("#render");
  if (button.disabled) return;
  showSample();
  const current = revision;
  button.disabled = true;
  $("#busy").hidden = false;
  setStatus("run", "Rendering on this device…");
  try {
    let request;
    if (input === "html") request = { html: source.value };
    else {
      const data = JSON.parse(source.value);
      request = { template: example.template, data: example.kind === "invoice" ? prepareInvoiceData(data) : data };
    }
    const { pdf, elapsed, diagnostics = [], inspection } = await renderOnDevice({ ...request, inspect: true });
    if (current !== revision) return;
    pdfUrl = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
    $("#proof").hidden = true;
    const frame = document.createElement("iframe");
    frame.title = "Rendered PDF";
    frame.src = pdfUrl;
    $("#stage").prepend(frame);
    $("#download").href = $("#open-pdf").href = pdfUrl;
    $("#download").download = slug(example.name) + ".pdf";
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
    showPage(1);
    showDiagnostics($("#inspector"), $("#diagnostic-summary"), $("#diagnostic-list"), {
      diagnostics, inspection, input,
      goToPage: (page, box) => showPage(page, box, true),
      goToLine: showSourceLine,
    });
    setStatus("", "PDF ready · " + elapsed.toFixed(1) + " ms");
  } catch (error) {
    if (current === revision) {
      setStatus("err", error instanceof SyntaxError ? "Fix the JSON and render again. " + error.message : error.message);
    }
  } finally {
    $("#busy").hidden = true;
    button.disabled = false;
  }
}
$("#render").addEventListener("click", render);
textarea.addEventListener("keydown", (event) => {
  if ((event.metaKey || event.ctrlKey) && event.key === "Enter") render();
});
textarea.addEventListener("input", () => {
  if (pdfUrl || $("#render").disabled || $("#led").classList.contains("err")) showSample();
  setStatus("", "Source changed · Press Render to update the PDF.");
});
$("#upload").addEventListener("change", async (event) => {
  const file = event.target.files[0];
  event.target.value = "";
  if (!file) return;
  const current = ++uploadId;
  if (file.size > 2 * 1024 * 1024) {
    setStatus("err", "Choose an HTML or JSON file smaller than 2 MB.");
    return;
  }
  try {
    const text = await file.text();
    if (current !== uploadId) return;
    const html = /\.html?$/i.test(file.name) || file.type === "text/html";
    choose(html ? examples.find((item) => item.kind === "invoice") : example, html ? "html" : "json");
    source.value = text;
    $("#file-name").textContent = file.name;
    showSample();
    setStatus("", "File loaded · Press Render to generate the PDF.");
  } catch {
    if (current === uploadId) setStatus("err", "Could not read the selected file.");
  }
});

// Links can open a sample directly: ?example=invoice|dispatch-slip|project-brief|meeting-agenda&input=html|json
const params = new URLSearchParams(location.search);
const wanted = examples.find((item) => slug(item.kind === "invoice" ? "invoice" : item.name) === params.get("example")) ?? example;
const startMode = params.get("input") === "html" && wanted.kind === "invoice" ? "html" : "json";
choose(wanted, startMode);
if (params.has("example")) render();

createEditor(textarea, { language: input === "html" ? "html" : "json", minimap: innerWidth > 1100 })
  .then((editor) => {
    editor.value = textarea.value;
    monaco = editor;
    editor.onRun(render);
  })
  .catch((error) => console.warn(error));
