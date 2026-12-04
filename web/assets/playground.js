// Playground page: edit a sample as JSON data or HTML, render it with the WebAssembly engine
// on this device, and preview or download the PDF. Nothing is uploaded.
import { singleSelection } from "./common.js";
import { readAsset } from "./bench.js";
import { prepareInvoiceData } from "./invoice-data.js";
import { renderOnDevice } from "./render.js";
import { createEditor } from "./editor.js";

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
let revision = 0;
let uploadId = 0;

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
  $("#stage").querySelector("iframe")?.remove();
  $("#pdf-actions").hidden = true;
  $("#open-pdf").hidden = true;
  $("#download").removeAttribute("href");
  $("#open-pdf").removeAttribute("href");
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
function setStatus(state, text, diagnostics = "") {
  $("#led").className = "led " + state;
  $("#status-text").textContent = text;
  $("#status-diag").textContent = diagnostics;
}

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
    const { pdf, elapsed, diagnostics = [] } = await renderOnDevice(request);
    if (current !== revision) return;
    const text = new TextDecoder("latin1").decode(pdf);
    const counts = [...text.matchAll(/\/Count\s+(\d+)/g)].map((match) => Number(match[1]));
    const pages = counts.length ? Math.max(...counts) : undefined;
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
    $("#page-info").textContent = pages ? (pages === 1 ? "1 page" : pages + " pages") + " · " + size : size;
    setStatus("", "PDF ready · " + elapsed.toFixed(1) + " ms", diagnostics[0]?.message);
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
  if (file.size > 2_000_000) {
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
