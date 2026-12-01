// Playground page: edit a sample as JSON data or HTML, render it with the WebAssembly engine
// on this device, and preview or download the PDF. Nothing is uploaded.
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

const exampleList = $("#examples");
for (const item of examples) {
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("role", "tab");
  button.textContent = item.kind === "invoice" ? "Invoice" : item.name;
  button.addEventListener("click", () => choose(item, input === "html" && item.kind !== "invoice" ? "json" : input));
  exampleList.append(button);
}
const inputButtons = [...document.querySelectorAll("#inputs button")];
for (const button of inputButtons) button.addEventListener("click", () => choose(example, button.dataset.input));

const key = () => slug(example.name) + ":" + input;
function sampleSource() {
  if (input === "html") return invoices.html.body.html;
  return JSON.stringify(example.input ?? example.data, null, 2);
}
let started = false;
function choose(item, mode) {
  if (started) drafts.set(key(), source.value);
  started = true;
  example = item;
  input = mode;
  [...exampleList.children].forEach((button, index) => button.setAttribute("aria-selected", String(examples[index] === item)));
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
function showSample() {
  const images = example.images ?? [mode() === "html" ? "assets/invoice-html.png" : example.image];
  $("#proof").hidden = false;
  $("#stage").querySelector("iframe")?.remove();
  $("#proof").src = "../" + images[0];
  $("#proof").alt = example.name + ", page 1 of the sample PDF";
  $("#page-info").textContent = "Sample · " + images.length + (images.length === 1 ? " page shown" : " pages shown");
  setStatus("", "Sample preview · press Render to run the engine here", "", "");
}
const mode = () => input;
function setStatus(state, text, pages, diagnostics) {
  $("#led").className = "led " + state;
  $("#status-text").textContent = text;
  $("#status-pages").textContent = pages;
  $("#status-diag").textContent = diagnostics;
}

async function render() {
  const button = $("#render");
  button.disabled = true;
  $("#busy").hidden = false;
  setStatus("run", "Rendering on this device…", "", "");
  try {
    let request;
    if (input === "html") request = { html: source.value };
    else {
      const data = JSON.parse(source.value);
      request = { template: example.template, data: example.kind === "invoice" ? prepareInvoiceData(data) : data };
    }
    const { pdf, elapsed, diagnostics = [] } = await renderOnDevice(request);
    const text = new TextDecoder("latin1").decode(pdf);
    const counts = [...text.matchAll(/\/Count\s+(\d+)/g)].map((match) => Number(match[1]));
    const pages = counts.length ? Math.max(...counts) : 0;
    if (pdfUrl) URL.revokeObjectURL(pdfUrl);
    pdfUrl = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
    $("#proof").hidden = true;
    $("#stage").querySelector("iframe")?.remove();
    const frame = document.createElement("iframe");
    frame.title = "Rendered PDF";
    frame.src = pdfUrl;
    $("#stage").prepend(frame);
    $("#download").disabled = false;
    $("#page-info").textContent = (pages === 1 ? "1 page" : pages + " pages") + " · " + (pdf.byteLength / 1024).toFixed(1) + " KiB";
    setStatus(
      "",
      `Rendered in your browser in ${elapsed.toFixed(1)} ms · up to date`,
      pages + (pages === 1 ? " page" : " pages"),
      diagnostics.length ? diagnostics.length + " notes: " + diagnostics[0].message : "0 notes",
    );
  } catch (error) {
    setStatus("err", error instanceof SyntaxError ? "The JSON is not valid: " + error.message : error.message, "", "");
  } finally {
    $("#busy").hidden = true;
    button.disabled = false;
  }
}
$("#render").addEventListener("click", render);
textarea.addEventListener("keydown", (event) => {
  if ((event.metaKey || event.ctrlKey) && event.key === "Enter") render();
});
$("#download").addEventListener("click", () => {
  const a = document.createElement("a");
  a.href = pdfUrl;
  a.download = slug(example.name) + ".pdf";
  document.body.append(a);
  a.click();
  a.remove();
});
$("#upload").addEventListener("change", async (event) => {
  const file = event.target.files[0];
  if (!file) return;
  const html = /\.html?$/i.test(file.name) || file.type === "text/html";
  choose(html ? examples.find((item) => item.kind === "invoice") : example, html ? "html" : "json");
  source.value = await file.text();
  $("#file-name").textContent = file.name;
  event.target.value = "";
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
