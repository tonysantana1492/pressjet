// Playground: pick an example in HTML or JSON, edit it, and see the PDF rendered on this device.
// The URL says which example is open; edits are kept per example in this browser.
import "../common.js";
import { renderOnDevice } from "../render.js";
import { createEditor } from "../editor.js";
import { inspectionPointer } from "../runtime/renderer.js";
import { parseLocation, toSearch, createDrafts } from "./state.js";
import { loadCatalog, loadExample, findExample, resolveAssets, assetFetcher } from "./catalog.js";
import { createViewer } from "./viewer.js";
import { createPicker } from "./picker.js";

const $ = (selector) => document.querySelector(selector);
const DELAY = 500;
const FILES = { html: ["html"], json: ["data", "template"] };

function localStore() {
  try {
    return globalThis.localStorage;
  } catch {
    return undefined;
  }
}

const catalog = await loadCatalog(new URL("./", import.meta.url));
const drafts = createDrafts(localStore());
const viewer = createViewer($("#pdf-pages"));
const textarea = $("#source");
let editor; // Monaco, once loaded; the textarea works until then.
let state = parseLocation(location.search, catalog);
const first = state;
let originals = {};
let texts = {};
let file = "html";
let fileLabel;
let opening = 0;
let token = 0;
let shown = 0;
let running = false;
let timer;
let pdfUrl;

const picker = createPicker($("#example-button"), $("#example-list"), (id) => open(state.mode, id));
const modeButtons = [...document.querySelectorAll("#mode button")];
for (const button of modeButtons) {
  button.addEventListener("click", () => {
    if (button.dataset.mode !== state.mode) open(button.dataset.mode, catalog[button.dataset.mode][0].id);
  });
}

function fileName(name = file) {
  if (fileLabel && state.mode === "html") return fileLabel;
  if (state.mode === "html") return `${state.exampleId}.html`;
  return `${name}.json`;
}

function setEditorText(text, language) {
  if (editor) {
    editor.language = language;
    editor.value = text;
  } else textarea.value = text;
}
const editorText = () => (editor ? editor.value : textarea.value);

function showFiles() {
  const tabs = $("#file-tabs");
  tabs.replaceChildren(...FILES[state.mode].map((name) => {
    const tab = document.createElement("button");
    tab.type = "button";
    tab.setAttribute("role", "tab");
    tab.setAttribute("aria-selected", String(name === file));
    tab.textContent = fileName(name);
    tab.addEventListener("click", () => switchFile(name));
    return tab;
  }));
  $("#file-hint").textContent = state.mode === "json"
    ? (file === "data" ? "The data the template fills in. Images are asset: references." : "The layout, with [\"field\", …] and [\"each\", …] bindings to the data.")
    : "HTML and print CSS. Everything renders on this device; nothing is uploaded.";
}

function switchFile(name) {
  if (name === file) return;
  texts[file] = editorText();
  file = name;
  setEditorText(texts[file], "json");
  showFiles();
}

function showEdited() {
  $("#reset").disabled = !drafts.has(state.mode, state.exampleId);
}

function showChoice({ mode, exampleId }) {
  for (const button of modeButtons) button.setAttribute("aria-pressed", String(button.dataset.mode === mode));
  picker.setItems(catalog[mode].map((item) => ({ ...item, edited: drafts.has(mode, item.id) })), exampleId);
}

// A different example starts with an empty preview: the last PDF only stays while you edit.
function clearPdf() {
  viewer.clear();
  if (pdfUrl) URL.revokeObjectURL(pdfUrl);
  pdfUrl = undefined;
  $("#download").removeAttribute("href");
  $("#download").setAttribute("aria-disabled", "true");
  $("#open-pdf").hidden = true;
  $("#pdf-summary").textContent = "";
}

async function open(mode, id) {
  const current = ++opening;
  clearTimeout(timer);
  const next = { mode, exampleId: id };
  // The picker answers at once, but state, texts and drafts switch only once the example has
  // loaded, so typing meanwhile still edits (and saves) the example on screen.
  showChoice(next);
  setStatus("run", "Loading the example…");
  let loaded;
  try {
    loaded = await loadExample(catalog, mode, id);
  } catch (error) {
    if (current !== opening) return;
    if (state.mode) showChoice(state);
    setStatus("err", error.message);
    return;
  }
  if (current !== opening) return;
  const changed = next.mode !== state.mode || next.exampleId !== state.exampleId || !originals[FILES[mode][0]];
  state = next;
  originals = loaded;
  fileLabel = undefined;
  history.replaceState(null, "", toSearch(state) + location.hash);
  document.title = `${findExample(catalog, mode, id).title} · PressJet playground`;
  texts = {};
  for (const name of FILES[mode]) texts[name] = drafts.get(mode, id, name) ?? originals[name];
  file = FILES[mode][0];
  setEditorText(texts[file], mode === "html" ? "html" : "json");
  showFiles();
  showEdited();
  if (changed) clearPdf();
  render();
}

function onEdit() {
  texts[file] = editorText();
  if (texts[file] === originals[file]) {
    // Back to the original text: forget this file's draft.
    const others = FILES[state.mode].filter((name) => name !== file && texts[name] !== originals[name]);
    drafts.clear(state.mode, state.exampleId);
    for (const name of others) drafts.set(state.mode, state.exampleId, name, texts[name]);
  } else drafts.set(state.mode, state.exampleId, file, texts[file]);
  showEdited();
  clearTimeout(timer);
  setStatus("run", "Edited · the preview updates when you pause typing");
  timer = setTimeout(render, DELAY);
}

$("#reset").addEventListener("click", () => {
  drafts.clear(state.mode, state.exampleId);
  for (const name of FILES[state.mode]) texts[name] = originals[name];
  fileLabel = undefined;
  setEditorText(texts[file], state.mode === "html" ? "html" : "json");
  showFiles();
  showEdited();
  render();
});

function setStatus(kind, text, meta = "") {
  $("#led").className = "led " + kind;
  $("#status-text").textContent = text;
  $("#status-meta").textContent = meta;
}

async function request() {
  if (state.mode === "html") return { html: texts.html, inspect: true };
  let template;
  let data;
  try {
    template = JSON.parse(texts.template);
  } catch (error) {
    throw Error(`template.json is not valid JSON: ${error.message}`);
  }
  try {
    data = JSON.parse(texts.data);
  } catch (error) {
    throw Error(`data.json is not valid JSON: ${error.message}`);
  }
  return { template, data: await resolveAssets(data, assetFetcher(catalog)), inspect: true };
}

// One render at a time; the newest edit wins and older results are dropped.
async function render() {
  clearTimeout(timer);
  token++;
  if (running) return;
  running = true;
  try {
    while (shown < token) {
      const target = token;
      setStatus("run", "Rendering on this device…");
      try {
        const result = await renderOnDevice(await request());
        if (target !== token) continue;
        const bytes = new Uint8Array(result.pdf);
        const shownPages = await viewer.show(bytes.slice(), target);
        if (!shownPages || target !== token) continue;
        if (pdfUrl) URL.revokeObjectURL(pdfUrl);
        pdfUrl = URL.createObjectURL(new Blob([bytes], { type: "application/pdf" }));
        $("#download").href = $("#open-pdf").href = pdfUrl;
        $("#download").download = `${state.exampleId}.pdf`;
        $("#download").removeAttribute("aria-disabled");
        $("#open-pdf").hidden = false;
        const pages = shownPages.pages;
        const size = bytes.byteLength / 1024;
        setStatus("ok", "PDF ready", `${result.elapsed.toFixed(0)} ms · ${pages} ${pages === 1 ? "page" : "pages"} · ${size < 1024 ? size.toFixed(0) + " KiB" : (size / 1024).toFixed(1) + " MiB"}`);
        $("#pdf-summary").textContent = `${pages} ${pages === 1 ? "page" : "pages"}`;
        showIssues(result.diagnostics ?? [], result.inspection);
      } catch (error) {
        if (target !== token) continue;
        const kept = pdfUrl ? " The preview shows the last PDF that rendered." : "";
        setStatus("err", error.message + kept);
        showIssues([{ severity: "error", message: error.message }]);
      } finally {
        shown = Math.max(shown, target);
      }
    }
  } finally {
    running = false;
  }
}

// Issues under the editor: each one can jump to its page and, for HTML, to its line.
function locate(diagnostic, inspection, idsByPointer) {
  const id = diagnostic.pointer ? idsByPointer.get(diagnostic.pointer) : undefined;
  if (id === undefined) return {};
  const page = inspection.pages.find(({ number }) => number === diagnostic.page);
  const pending = page ? [...page.boxes] : [];
  while (pending.length) {
    const box = pending.pop();
    if (String(box.id) === id) return { line: inspection.nodes[id].line, box };
    if (box.children) pending.push(...box.children);
  }
  return { line: inspection.nodes[id].line };
}

function showIssues(diagnostics, inspection) {
  const findings = inspection?.diagnostics ?? diagnostics;
  const list = $("#issue-list");
  const panel = $("#issues");
  $("#issue-count").textContent = findings.length ? `Issues (${findings.length})` : "No issues";
  panel.classList.toggle("has-issues", findings.length > 0);
  panel.classList.toggle("has-error", findings.some(({ severity }) => severity === "error"));
  const idsByPointer = new Map();
  if (inspection && findings.some(({ pointer }) => pointer)) {
    for (const id of Object.keys(inspection.nodes)) idsByPointer.set(inspectionPointer(inspection, id), id);
  }
  list.replaceChildren(...findings.map((diagnostic) => {
    const item = document.createElement("li");
    const text = document.createElement("p");
    text.textContent = diagnostic.message;
    const kind = document.createElement("span");
    kind.className = "tag " + (diagnostic.severity === "error" ? "err" : "warn");
    kind.textContent = diagnostic.severity === "error" ? "Error" : "Warning";
    text.prepend(kind);
    item.append(text);
    if (diagnostic.fix) {
      const fix = document.createElement("p");
      fix.className = "fix";
      fix.textContent = diagnostic.fix;
      item.append(fix);
    }
    const { line, box } = inspection ? locate(diagnostic, inspection, idsByPointer) : {};
    const actions = document.createElement("div");
    actions.className = "actions";
    if (diagnostic.page) actions.append(action(`Page ${diagnostic.page}`, () => { showPane("pdf"); viewer.scrollToPage(diagnostic.page, box); }));
    if (state.mode === "html" && Number.isInteger(line)) actions.append(action(`Line ${line}`, () => goToLine(line)));
    if (actions.childElementCount) item.append(actions);
    return item;
  }));
  panel.open = findings.length > 0 && findings.length <= 3;
}

function action(label, run) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "btn xs";
  button.textContent = label;
  button.addEventListener("click", run);
  return button;
}

function goToLine(line) {
  showPane("code");
  if (editor) return editor.revealLine(line);
  const lines = textarea.value.split("\n");
  const offset = lines.slice(0, line - 1).reduce((total, text) => total + text.length + 1, 0);
  textarea.focus();
  textarea.setSelectionRange(offset, offset + (lines[line - 1]?.length ?? 0));
}

// Phones show one pane at a time.
function showPane(name) {
  $(".play-main").dataset.pane = name;
  for (const tab of document.querySelectorAll("#pane-tabs button")) {
    tab.setAttribute("aria-selected", String(tab.dataset.pane === name));
  }
}
for (const tab of document.querySelectorAll("#pane-tabs button")) {
  tab.addEventListener("click", () => showPane(tab.dataset.pane));
}

// Open a local HTML or JSON file into the matching mode.
$("#upload").addEventListener("change", async (event) => {
  const chosen = event.target.files[0];
  event.target.value = "";
  if (!chosen) return;
  if (chosen.size > 2 * 1024 * 1024) return setStatus("err", "Choose an HTML or JSON file smaller than 2 MB.");
  const text = await chosen.text();
  const isHtml = /\.html?$/i.test(chosen.name) || chosen.type === "text/html";
  if (isHtml) {
    if (state.mode !== "html") await open("html", state.mode === "html" ? state.exampleId : catalog.html[0].id);
    file = "html";
    fileLabel = chosen.name;
    setEditorText(text, "html");
    onEdit();
    showFiles();
    return;
  }
  let parsed;
  try {
    parsed = JSON.parse(text);
  } catch (error) {
    return setStatus("err", `${chosen.name} is not valid JSON: ${error.message}`);
  }
  if (state.mode !== "json") await open("json", catalog.json[0].id);
  const target = parsed && typeof parsed === "object" && ("root" in parsed || parsed.v === 1) ? "template" : "data";
  if (parsed?.template && parsed?.data) {
    texts.template = JSON.stringify(parsed.template, null, 2);
    texts.data = JSON.stringify(parsed.data, null, 2);
    drafts.set("json", state.exampleId, "template", texts.template);
    file = "data";
    setEditorText(texts.data, "json");
    showFiles();
    onEdit();
    return;
  }
  if (file !== target) switchFile(target);
  setEditorText(JSON.stringify(parsed, null, 2), "json");
  onEdit();
});

textarea.addEventListener("input", onEdit);
textarea.addEventListener("keydown", (event) => {
  if ((event.metaKey || event.ctrlKey) && event.key === "Enter") render();
});

state = { mode: "", exampleId: "" };
await open(first.mode, first.exampleId);

createEditor(textarea, { language: state.mode === "html" ? "html" : "json", minimap: false })
  .then((loaded) => {
    loaded.value = texts[file] ?? textarea.value;
    loaded.language = state.mode === "html" ? "html" : "json";
    loaded.onRun(render);
    editor = loaded;
  })
  .catch((error) => console.warn(error));
