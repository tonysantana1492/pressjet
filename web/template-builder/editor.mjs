import {
  MAX_BYTES, blockType, expandVisualTemplate, makePage, makeTemplate, parseFile, properties,
  readImage, readTemplate, sizes, tableFromText, templateOrigin, unwrap, wrap,
} from "./model.mjs";
import { mountDataEditor } from "./data-editor.mjs";
import { mountRecords } from "./records.mjs";
import { mountComparison } from "./comparison.mjs";
import { openPagePreview } from "../assets/playground-preview.js";
import { showDiagnostics } from "../assets/playground-inspector.js";
import { inspectionPointer } from "../assets/runtime/renderer.js";

const byId = (id) => document.getElementById(id);
const status = byId("status");
const download = byId("download");
const preview = byId("preview");
const openPreview = byId("open-preview");
const workspace = document.querySelector(".workspace");
const panelButtons = [...document.querySelectorAll(".panel-choices button")];
const compact = matchMedia("(max-width: 740px)");
const statusPanel = document.querySelector(".builder-controls");
const previewToolbar = document.querySelector(".preview-title");
function placeStatus() {
  if (compact.matches) statusPanel.append(status);
  else previewToolbar.insertBefore(status, openPreview);
}
compact.addEventListener("change", placeStatus);
placeStatus();
const data = byId("data");
const blocks = byId("blocks");
const inspector = byId("inspector");
const fieldTypes = ["text", "multiline", "checkbox", "radio", "dropdown", "listbox"];
const labels = { text: "Text", image: "Image", table: "Table", header: "Header", footer: "Footer",
  field: "Form field", signature: "Signature field", view: "Container", barcode: "Barcode", svg: "Vector image" };

let template = makeTemplate();
let pageIndex = 0;
let blockIndex = -1;
let revision = 0;
let ready;
let busy;
let timer;
let timeout;
let worker;
let pdfUrl;
let importId = 0;
let dragging;
let viewer;
let physicalPage = 1;
let pageCount;
let pendingLayout;
let inspected;
const comparison = mountComparison(show);

const dataEditor = mountDataEditor({
  panel: byId("data-panel"),
  textarea: data,
  visual: byId("data-values"),
  status: byId("data-status"),
  onChange: () => {
    const suggestions = byId("binding-keys");
    if (suggestions) fillBindingKeys(suggestions);
    updatePDF();
  },
});

mountRecords(byId("preview-records"), data, (text) => dataEditor.replace(text));

const templateUndo = byId("template-undo");
const templateRedo = byId("template-redo");
const previousTemplates = [];
const nextTemplates = [];
let templateSnapshot;
let editGroup;

function snapshotTemplate() {
  return { json: JSON.stringify(template), page: pageIndex, block: blockIndex };
}

function pushTemplate(history, snapshot) {
  history.push(snapshot);
  let chars = history.reduce((sum, entry) => sum + entry.json.length, 0);
  while (history.length > 20 || chars > MAX_BYTES * 2) chars -= history.shift().json.length;
}

function updateTemplateHistory() {
  templateUndo.disabled = !previousTemplates.length;
  templateRedo.disabled = !nextTemplates.length;
}

function templateChanged(group) {
  const next = snapshotTemplate();
  if (templateSnapshot && next.json !== templateSnapshot.json) {
    if (!group || group !== editGroup) pushTemplate(previousTemplates, templateSnapshot);
    nextTemplates.length = 0;
  }
  templateSnapshot = next;
  editGroup = group;
  updateTemplateHistory();
  updatePDF();
}

function restoreTemplate(from, to) {
  const entry = from.pop();
  if (!entry) return;
  pushTemplate(to, snapshotTemplate());
  template = JSON.parse(entry.json);
  pageIndex = entry.page;
  templateSnapshot = entry;
  editGroup = undefined;
  selectBlock(entry.block);
  updateTemplateHistory();
  updatePDF();
}

templateUndo.addEventListener("click", () => restoreTemplate(previousTemplates, nextTemplates));
templateRedo.addEventListener("click", () => restoreTemplate(nextTemplates, previousTemplates));

function showPanel(panel, focus = false) {
  workspace.dataset.panel = panel;
  for (const button of panelButtons) button.setAttribute("aria-pressed", String(button.dataset.panel === panel));
  if (focus && compact.matches) byId("inspector-title").focus();
}
for (const button of panelButtons) {
  button.addEventListener("click", () => showPanel(button.dataset.panel));
}
showPanel("outline");

function show(message, error = false) {
  status.textContent = message;
  status.toggleAttribute("data-error", error);
}

function showError(error) {
  show(error instanceof Error ? error.message : String(error), true);
}

function updatePDF() {
  const current = ++revision;
  ready = undefined;
  download.hidden = true;
  openPreview.hidden = true;
  comparison.setCurrent();
  inspected = undefined;
  byId("render-inspector").hidden = true;
  const link = byId("show-block-in-pdf");
  if (link) link.disabled = true;
  clearTimeout(timer);
  show(pdfUrl ? "Updating · showing previous PDF…" : "Updating preview…");
  timer = setTimeout(() => {
    ready = current;
    pump();
  }, 130);
}

function complete(message) {
  const current = busy;
  busy = undefined;
  clearTimeout(timeout);
  if (current === revision) {
    if (message.error) {
      showError(pdfUrl ? `${message.error} · showing previous PDF.` : message.error);
    } else {
      const previous = pdfUrl;
      const pdf = new Blob([message.pdf], { type: "application/pdf" });
      pdfUrl = URL.createObjectURL(pdf);
      comparison.setCurrent({ pdf, data: data.value });
      preview.src = download.href = openPreview.href = pdfUrl;
      showPreview(message);
      const title = typeof template.root[1].title === "string" ? template.root[1].title : "document";
      download.download = `${title.replace(/[^\p{L}\p{N} _-]/gu, "").slice(0, 80) || "document"}.pdf`;
      download.hidden = false;
      openPreview.hidden = false;
      if (previous) URL.revokeObjectURL(previous);
      show(`Rendered in ${Math.round(message.elapsed)} ms`);
    }
  }
  pump();
}

function resetWorker(error) {
  worker?.terminate();
  worker = undefined;
  complete({ error });
}

function pump() {
  if (busy !== undefined || ready === undefined) return;
  busy = ready;
  ready = undefined;
  try {
    const origins = new WeakMap();
    const layout = expandVisualTemplate(template, parseFile(data.value), { origins });
    pendingLayout = { layout, origins };
    if (!worker) {
      worker = new Worker(new URL("../assets/render-worker.js", import.meta.url), { type: "module" });
      worker.onmessage = ({ data }) => complete(data);
      worker.onerror = () => resetWorker("The PDF renderer could not start.");
    }
    worker.postMessage({ layout, inspect: true });
    timeout = setTimeout(() => resetWorker("The PDF renderer exceeded 30 seconds."), 30_000);
  } catch (error) {
    complete({ error });
  }
}

function goToBlock(origin) {
  pageIndex = origin.pageIndex;
  selectBlock(origin.blockIndex);
  showPanel("properties", true);
  byId("inspector-title").focus();
}

function showPreview({ diagnostics = [], inspection }) {
  viewer?.close();
  preview.hidden = false;
  function setCount(count) {
    pageCount = count;
    byId("preview-nav").hidden = !count;
    byId("pdf-page").max = count ?? "";
    byId("page-next").disabled = physicalPage === count;
  }
  setCount(inspection?.pages.length);
  viewer = openPagePreview(byId("rendered-page"), pdfUrl, setCount);
  showPhysicalPage(pageCount ? Math.min(physicalPage, pageCount) : 1);
  inspected = inspection && { ...pendingLayout, inspection };
  showDiagnostics(byId("render-inspector"), byId("diagnostic-summary"), byId("diagnostic-list"), {
    diagnostics, inspection,
    goToPage: (number, box) => showPhysicalPage(number, box, true),
    originActions: (pointer) => {
      if (!inspected) return [];
      const origin = templateOrigin(inspected.layout, inspected.origins, pointer);
      if (!origin) return [];
      const actions = [{
        label: origin.blockIndex < 0 ? "Edit template page" : "Edit template block",
        run: () => goToBlock(origin),
      }];
      if (origin.dataPath.length) actions.push({ label: "Show preview record", run: () => {
        showPanel("properties");
        dataEditor.reveal(origin.dataPath);
      } });
      return actions;
    },
  });
  const link = byId("show-block-in-pdf");
  if (link) link.disabled = !inspected;
}

async function showPhysicalPage(number, box, focus = false) {
  if (!viewer || !Number.isInteger(number) || number < 1 || number > (pageCount ?? Infinity)) return;
  const previewSession = viewer;
  physicalPage = number;
  byId("pdf-page").value = number;
  byId("page-prev").disabled = number === 1;
  byId("page-next").disabled = number === pageCount;
  const pageStatus = byId("preview-page-status");
  pageStatus.textContent = `Loading PDF page ${number}…`;
  if (focus) {
    showPanel("preview");
    byId("pdf-page").focus();
  }
  try {
    if (await previewSession.show(number, box) && viewer === previewSession) {
      preview.hidden = true;
      byId("rendered-page").hidden = false;
      pageStatus.textContent = `PDF page ${number} of ${pageCount}`;
    }
  } catch {
    if (viewer !== previewSession) return;
    byId("rendered-page").hidden = true;
    preview.hidden = false;
    preview.src = `${pdfUrl}#page=${number}`;
    pageStatus.textContent = "Using the browser PDF preview.";
  }
}

function showSelectedBlock() {
  if (!inspected) return;
  const { layout, origins, inspection } = inspected;
  const pages = inspection.pages;
  for (const page of pages) {
    const queue = [...page.boxes].reverse();
    while (queue.length) {
      const box = queue.pop();
      const pointer = inspectionPointer(inspection, box.id);
      const origin = templateOrigin(layout, origins, pointer);
      if (origin?.pageIndex === pageIndex && origin.blockIndex === blockIndex) {
        showPhysicalPage(page.number, box, true);
        return;
      }
      if (box.children) {
        for (let index = box.children.length - 1; index >= 0; index--) queue.push(box.children[index]);
      }
    }
  }
  show("The current PDF has no inspected box for this block.");
}

byId("page-prev").addEventListener("click", () => showPhysicalPage(physicalPage - 1));
byId("page-next").addEventListener("click", () => showPhysicalPage(physicalPage + 1));
byId("page-form").addEventListener("submit", (event) => {
  event.preventDefault();
  showPhysicalPage(byId("pdf-page").valueAsNumber);
});

function button(text, action) {
  const result = document.createElement("button");
  result.type = "button";
  result.textContent = text;
  result.addEventListener("click", action);
  return result;
}

function field(text, options, action) {
  const label = document.createElement("label");
  label.className = "field";
  label.append(text);
  const control = document.createElement(options.choices ? "select" : options.rows ? "textarea" : "input");
  if (options.choices) {
    for (const [value, description] of options.choices) control.add(new Option(description, value));
  } else if (options.rows) {
    control.rows = options.rows;
    control.spellcheck = !options.json;
    control.toggleAttribute("data-json", options.json);
  } else {
    control.type = options.type || "text";
    if (options.min !== undefined) control.min = options.min;
    if (options.max !== undefined) control.max = options.max;
    if (options.accept) control.accept = options.accept;
  }
  if (options.type === "checkbox") control.checked = options.value;
  else if (!options.accept) control.value = options.value ?? "";
  control.addEventListener(options.event || "change", async () => {
    try {
      const value = options.accept ? control.files[0] : options.type === "checkbox" ? control.checked : control.value;
      if (options.accept) await action(value);
      else action(value);
      templateChanged(options.event === "input" ? control : undefined);
    } catch (error) {
      showError(error);
    }
  });
  control.addEventListener("blur", () => {
    if (editGroup === control) editGroup = undefined;
  });
  label.append(control);
  inspector.append(label);
  return control;
}

const pageList = () => template.root.slice(2);
const currentPage = () => unwrap(pageList()[pageIndex]).block;
const selected = () => unwrap(currentPage()[blockIndex + 2]);

function selectBlock(index) {
  blockIndex = index;
  renderOutline();
  renderInspector();
}

function moveBlock(from, to) {
  const page = currentPage();
  const count = page.length - 2;
  if (from < 0 || to < 0 || from >= count || to >= count || from === to) return;
  const [block] = page.splice(from + 2, 1);
  page.splice(to + 2, 0, block);
  selectBlock(to);
  templateChanged();
}

function blockLabel(tuple) {
  const [kind, props, child] = tuple;
  const type = blockType(tuple);
  const text = kind === "field" ? props?.label : typeof child === "string" ? child.trim() : "";
  return (text || labels[type] || type).slice(0, 60);
}

function renderOutline() {
  const pages = byId("pages");
  pages.replaceChildren();
  for (let index = 0; index < pageList().length; index++) {
    const page = button(`Template page ${index + 1}`, () => {
      pageIndex = index;
      selectBlock(-1);
    });
    page.setAttribute("aria-current", String(index === pageIndex));
    pages.append(page);
  }
  const items = currentPage();
  properties(items);
  blocks.replaceChildren();
  items.slice(2).forEach((wrapped, index) => {
    const { block } = unwrap(wrapped);
    const row = document.createElement("div");
    row.className = "block";
    const handle = document.createElement("span");
    handle.textContent = "⋮⋮";
    handle.draggable = true;
    handle.setAttribute("aria-hidden", "true");
    handle.addEventListener("dragstart", (event) => {
      dragging = index;
      event.dataTransfer.setData("application/x-pressjet-block", String(index));
      event.dataTransfer.effectAllowed = "move";
    });
    handle.addEventListener("dragend", () => { dragging = undefined; });
    row.addEventListener("dragover", (event) => {
      if (dragging === undefined) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = "move";
      row.classList.add("drag-target");
    });
    row.addEventListener("dragleave", () => row.classList.remove("drag-target"));
    row.addEventListener("drop", (event) => {
      event.preventDefault();
      row.classList.remove("drag-target");
      if (dragging !== undefined) moveBlock(dragging, index);
      dragging = undefined;
    });
    const control = button(blockLabel(block), () => {
      selectBlock(index);
      if (compact.matches) showPanel("properties", true);
    });
    control.setAttribute("aria-current", String(index === blockIndex));
    row.append(handle, control);
    blocks.append(row);
  });
}

function editPage() {
  const documentProps = properties(template.root);
  const pageProps = properties(currentPage());
  const style = pageProps.style ||= {};
  field("Document title", { value: documentProps.title }, (value) => { documentProps.title = value; });
  field("Document language", { value: documentProps.lang }, (value) => { documentProps.lang = value; });
  field("Accessibility", { choices: [["", "Standard"], ["pdf-ua-1", "PDF/UA-1"], ["pdf-ua-2", "PDF/UA-2"]],
    value: typeof documentProps.conformance === "string" ? documentProps.conformance : "" }, (value) => {
    if (value) documentProps.conformance = value;
    else delete documentProps.conformance;
  });
  const size = pageProps.size || "LETTER";
  const choices = sizes.flatMap((name) => [[name, name], [`${name} landscape`, `${name} landscape`]]);
  if (!choices.some(([name]) => name === size)) choices.push([size, size]);
  field("Page size", { choices, value: size }, (value) => { pageProps.size = value; });
  field("Page margin (pt)", { type: "number", min: 0, max: 180, value: style.padding ?? "" }, (value) => {
    style.padding = numeric(value, 0, 180);
    for (const key of ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft", "paddingHorizontal", "paddingVertical"]) delete style[key];
  });
  if (pageList().length > 1) {
    inspector.append(button("Remove page", () => {
      template.root.splice(pageIndex + 2, 1);
      pageIndex = Math.min(pageIndex, pageList().length - 1);
      selectBlock(-1);
      templateChanged();
    }));
  }
}

function numeric(input, minimum, maximum) {
  const value = Number(input);
  if (input === "" || !Number.isFinite(value) || value < minimum || value > maximum) {
    throw new Error(`Enter a number from ${minimum} to ${maximum}.`);
  }
  return value;
}

function refreshBlocks() {
  renderOutline();
}

function fillBindingKeys(list) {
  list.replaceChildren();
  try {
    let records = [parseFile(data.value)];
    const directives = [...unwrap(pageList()[pageIndex]).directives, ...selected().directives];
    for (const [kind, key] of directives) {
      if (kind === "each") {
        records = records.flatMap((record) => Array.isArray(record?.[key]) ? record[key].slice(0, 20) : []).slice(0, 20);
      }
    }
    const keys = new Set();
    for (const record of records) {
      for (const [key, value] of Object.entries(record ?? {})) {
        if (typeof value === "string" || (!list.hasAttribute("data-strings-only") && Number.isFinite(value))) keys.add(key);
      }
    }
    for (const key of keys) list.append(new Option(key, key));
  } catch {
    // Manual binding is available while the preview data is being edited.
  }
}

function suggestBindings(control, stringsOnly = false) {
  const suggestions = document.createElement("datalist");
  suggestions.id = "binding-keys";
  suggestions.toggleAttribute("data-strings-only", stringsOnly);
  fillBindingKeys(suggestions);
  control.setAttribute("list", suggestions.id);
  inspector.append(suggestions);
}

function editText(block, props) {
  const text = block.slice(2).filter((child) => typeof child === "string").join("");
  const binding = block.length === 3 && Array.isArray(block[2]) && block[2][0] === "field" ? block[2][1] : "";
  if (block.slice(2).every((child) => typeof child === "string") || binding) {
    field("Text", { rows: 5, value: text, event: "input" }, (value) => {
      block.splice(2, Infinity, value);
      refreshBlocks();
    });
    const bindingInput = field("Text from JSON key", { value: binding }, (value) => {
      if (value.trim()) block.splice(2, Infinity, ["field", value.trim()]);
      else if (binding) block.splice(2, Infinity, "");
      renderInspector();
      refreshBlocks();
    });
    suggestBindings(bindingInput);
  }
  const style = props.style ||= {};
  field("Font size (pt)", { type: "number", min: 4, max: 144, value: style.fontSize ?? 12 }, (value) => {
    style.fontSize = numeric(value, 4, 144);
  });
}

function editForm(props, signature) {
  field("Field name", { value: props.name }, (value) => { props.name = value.trim(); });
  field("Accessible label", { value: props.label }, (value) => { props.label = value; refreshBlocks(); });
  field("Show label on page", { type: "checkbox", value: props.visibleLabel === true },
    (value) => { props.visibleLabel = value; });
  for (const [name, text] of [["width", "Width (pt)"], ["height", "Height (pt)"]]) {
    field(text, { type: "number", min: 12, max: 750, value: props.style?.[name] }, (value) => {
      (props.style ||= {})[name] = numeric(value, 12, 750);
    });
  }
  field("Required", { type: "checkbox", value: props.required || false }, (value) => { props.required = value; });
  field("Read only", { type: "checkbox", value: props.readOnly || false }, (value) => { props.readOnly = value; });
  if (signature) return;
  field("Kind", { choices: fieldTypes.map((kind) => [kind, kind]), value: props.kind }, (value) => {
    for (const name of ["options", "option", "multiple", "value", "defaultValue"]) delete props[name];
    if (value === "radio") props.option = "choice";
    if (["dropdown", "listbox"].includes(value)) props.options = ["Option A", "Option B"];
    props.kind = value;
    renderInspector();
  });
  if (props.kind === "radio") {
    field("Radio option ID", { value: props.option }, (value) => { props.option = value; });
  }
  if (["dropdown", "listbox"].includes(props.kind)) {
    field("Options (JSON)", { value: JSON.stringify(props.options || []), rows: 3, json: true }, (value) => { props.options = parseFile(value); });
  }
  const value = props.value;
  field("Initial value (JSON)", { value: value === undefined ? "" : JSON.stringify(value), rows: 2, json: true }, (input) => {
    if (input.trim()) props.value = parseFile(input);
    else delete props.value;
  });
}

function editImage(block, props) {
  field("Image file", { accept: "image/png,image/jpeg" }, async (file) => {
    if (file) props.src = await readImage(file);
  });
  field("Alternative text", { value: props.alt, rows: 3 }, (value) => { props.alt = value; });
  const style = props.style ||= {};
  for (const dimension of ["width", "height"]) {
    field(`${dimension} (pt)`, { value: style[dimension], type: "number", min: 1, max: 740 }, (value) => {
      style[dimension] = numeric(value, 1, 740);
    });
  }
}

function editBarcode(props) {
  const formats = [["qr", "QR"], ["pdf417", "PDF417"], ["datamatrix", "Data Matrix"], ["code128", "Code 128"]];
  field("Barcode format", { choices: formats, value: props.format }, (value) => { props.format = value; });
  const binding = Array.isArray(props.value) ? props.value[1] : "";
  field("Barcode value", { value: binding ? "" : props.value }, (value) => {
    if (!value.length) throw new Error("Enter a barcode value.");
    props.value = value;
    renderInspector();
  });
  suggestBindings(field("Barcode value from JSON key", { value: binding }, (value) => {
    const key = value.trim();
    if (key) props.value = ["field", key];
    else if (binding) props.value = "PressJet";
    renderInspector();
  }), true);
}

function editTable(block) {
  const rows = block.slice(2);
  if (!rows.every((row) => Array.isArray(row) && row[1]?.role === "row" &&
      row.slice(2).every((cell) => typeof cell?.[2]?.[2] === "string"))) return;
  const text = rows.map((row) => row.slice(2).map((cell) => cell[2][2]).join("\t")).join("\n");
  field("Table cells (tab-separated)", { rows: 8, value: text }, (value) => {
    const update = tableFromText(value);
    block.splice(2, Infinity, ...update.slice(2));
  });
}

function renderInspector() {
  inspector.replaceChildren();
  if (blockIndex < 0) {
    byId("inspector-title").textContent = "Document";
    editPage();
    return;
  }
  const { block, directives } = selected();
  const props = properties(block);
  const type = blockType(block);
  byId("inspector-title").textContent = labels[type] || "Block";
  if (["text", "header", "footer"].includes(type)) editText(block, props);
  else if (type === "image") editImage(block, props);
  else if (type === "table") editTable(block);
  else if (type === "barcode") editBarcode(props);
  else if (type === "field" || type === "signature") editForm(props, type === "signature");

  const condition = directives.find(([kind]) => kind === "when")?.[1];
  const repetition = directives.find(([kind]) => kind === "each")?.[1];
  const setDirectives = (when, each) => {
    const next = [];
    if (each?.trim()) next.push(["each", each.trim()]);
    if (when?.trim()) next.push(["when", when.trim()]);
    currentPage()[blockIndex + 2] = wrap(block, next);
  };
  const conditionInput = field("Show when JSON key is true", { value: condition }, (value) => setDirectives(value, repeatInput.value));
  const repeatInput = field("Repeat for each item at key", { value: repetition }, (value) => setDirectives(conditionInput.value, value));
  const details = document.createElement("details");
  const summary = document.createElement("summary");
  summary.textContent = "Block source";
  details.append(summary);
  const source = field("Block tuple (JSON)", { rows: 8, json: true, value: JSON.stringify(block, null, 2) }, (value) => {
    const replacement = parseFile(value);
    if (!Array.isArray(replacement)) throw new Error("Expected a block tuple.");
    const page = currentPage();
    const index = blockIndex + 2;
    const before = page[index];
    page[index] = wrap(replacement, directives);
    try {
      readTemplate(template);
    } catch (error) {
      page[index] = before;
      throw error;
    }
    selectBlock(blockIndex);
  });
  details.append(source.parentElement);
  inspector.append(details);

  const actions = document.createElement("div");
  actions.className = "row-actions";
  const up = button("Move up", () => moveBlock(blockIndex, blockIndex - 1));
  up.disabled = blockIndex === 0;
  const down = button("Move down", () => moveBlock(blockIndex, blockIndex + 1));
  down.disabled = blockIndex === currentPage().length - 3;
  const showBlock = button("Show block in PDF", showSelectedBlock);
  showBlock.id = "show-block-in-pdf";
  showBlock.disabled = !inspected;
  actions.append(showBlock, up, down, button("Remove", () => {
    currentPage().splice(blockIndex + 2, 1);
    selectBlock(-1);
    templateChanged();
  }));
  inspector.append(actions);
}

function newBlock(type) {
  if (type === "view") return ["view", {}, ["text", {}, "New section"]];
  if (type === "barcode") return ["barcode", { format: "qr", value: "PressJet", style: { width: 90, height: 90 } }];
  if (type === "table") return tableFromText("Item\tAmount\nSample\t0.00");
  if (type === "header" || type === "footer") {
    const key = type === "header" ? "top" : "bottom";
    return ["text", { fixed: true, style: { position: "absolute", [key]: 14, left: 44, right: 44, fontSize: 9 } }, labels[type]];
  }
  if (type === "field" || type === "signature") {
    const names = new Set();
    function visit(tuple) {
      const block = unwrap(tuple).block;
      if (block[0] === "field") names.add(block[1]?.name);
      for (const child of block.slice(2)) if (Array.isArray(child)) visit(child);
    }
    visit(template.root);
    let number = 1;
    while (names.has(`${type}-${number}`)) number++;
    return ["field", { kind: type === "signature" ? "signature" : "text", name: `${type}-${number}`,
      label: labels[type], visibleLabel: true, style: { width: 180, height: type === "signature" ? 40 : 22 } }];
  }
  if (type === "image") return null;
  return ["text", { style: { fontSize: 12, marginBottom: 8 } }, "New text"];
}

byId("insert").addEventListener("click", (event) => {
  const type = event.target.dataset.insert;
  if (!type) return;
  const page = currentPage();
  const number = pageIndex;
  const anchor = blockIndex < 0 ? undefined : page[blockIndex + 2];
  function insert(block) {
    const index = anchor ? page.indexOf(anchor, 2) : -1;
    const position = index < 0 ? page.length : index + 1;
    page.splice(position, 0, block);
    if (pageIndex === number) {
      selectBlock(position - 2);
      if (compact.matches) showPanel("properties", true);
    }
    templateChanged();
  }
  if (type === "image") {
    const choose = document.createElement("input");
    choose.type = "file";
    choose.accept = "image/png,image/jpeg";
    choose.addEventListener("change", async () => {
      try {
        if (!choose.files[0]) return;
        const src = await readImage(choose.files[0]);
        if (pageList()[number] && unwrap(pageList()[number]).block === page) {
          insert(["image", { src, alt: "", style: { width: 140, height: 100, objectFit: "contain" } }]);
        }
      } catch (error) { showError(error); }
    });
    choose.click();
    return;
  }
  insert(newBlock(type));
});

byId("add-page").addEventListener("click", () => {
  template.root.push(makePage());
  pageIndex = pageList().length - 1;
  selectBlock(-1);
  templateChanged();
});
byId("import").addEventListener("change", async (event) => {
  const current = ++importId;
  const file = event.target.files[0];
  event.target.value = "";
  if (!file) return;
  try {
    if (file.size > MAX_BYTES) throw new Error("Template files must be 4 MiB or smaller.");
    const input = readTemplate(parseFile(await file.text()));
    if (current !== importId) return;
    properties(input.root);
    if (input.root.length <= 2) throw new Error("The template has no pages.");
    template = input;
    pageIndex = 0;
    if (compact.matches) showPanel("outline");
    selectBlock(-1);
    templateChanged();
  } catch (error) { if (current === importId) showError(error); }
});
byId("save").addEventListener("click", () => {
  try {
    const validated = readTemplate(template);
    const url = URL.createObjectURL(new Blob([JSON.stringify(validated, null, 2)], { type: "application/json" }));
    const link = document.createElement("a");
    link.href = url;
    link.download = "pressjet-template.json";
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  } catch (error) { showError(error); }
});
addEventListener("pagehide", () => {
  worker?.terminate();
  worker = undefined;
  viewer?.close();
  if (pdfUrl) URL.revokeObjectURL(pdfUrl);
});
selectBlock(-1);
templateChanged();
