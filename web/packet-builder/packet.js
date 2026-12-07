import { renderOnDevice } from "../assets/render.js";
import { openPagePreview } from "../assets/playground-preview.js";
import { mountPageOrganizer } from "./organizer.js";

const maxBytes = 16 * 1024 * 1024;
const maxPages = 200;
const byId = (id) => document.getElementById(id);
const list = byId("file-list");
const sheet = byId("preview-page");
const native = byId("native-preview");
const items = [];
let checking = false;
let thumbnailsRunning = false;
let building = false;
let revision = 0;
let dragging;
let active;
let outputUrl;
let nextId = 0;

const status = (message) => { byId("packet-status").textContent = message; };
const pagesLabel = (count) => `${count} ${count === 1 ? "page" : "pages"}`;
const totalPages = () => items.reduce((sum, item) => sum + (item.info?.pages ?? 0), 0);
const totalBytes = () => items.reduce((sum, item) => sum + item.file.size, 0);
const compatible = () => items.length > 0 && items.every(({info}) => Boolean(info))
  && totalPages() <= maxPages && totalBytes() <= maxBytes;
const newElement = (tag, text, className) => {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
};

function action(text, label, handler) {
  const button = newElement("button", text, "btn xs");
  button.type = "button";
  button.setAttribute("aria-label", label);
  button.addEventListener("click", handler);
  return button;
}

function closePreview() {
  if (active) {
    active.viewer.close();
    if (active.item) URL.revokeObjectURL(active.url);
  }
  active = undefined;
  byId("preview-name").textContent = "Select a document to preview it here.";
  byId("preview-controls").hidden = true;
  byId("open-pdf").hidden = true;
  byId("open-pdf").removeAttribute("href");
  native.hidden = true;
  native.removeAttribute("src");
}

function invalidateOutput() {
  revision++;
  if (active && !active.item) closePreview();
  if (outputUrl) URL.revokeObjectURL(outputUrl);
  outputUrl = undefined;
  byId("download").hidden = true;
  byId("download").removeAttribute("href");
}

function refresh() {
  if (dragging) return;
  const focusedId = document.activeElement?.closest("[data-file]")?.dataset.file;
  const focusedAction = document.activeElement?.dataset.action;
  let firstPage = 1;
  let counted = true;
  list.replaceChildren(...items.map((item, index) => {
    const {file, info, error} = item;
    const row = newElement("li", "", "packet-item");
    row.dataset.file = item.id;
    if (active?.item === item) row.setAttribute("aria-current", "true");
    row.draggable = true;
    row.addEventListener("dragstart", (event) => {
      dragging = item;
      event.dataTransfer.setData("application/x-pressjet-packet-id", String(item.id));
      event.dataTransfer.effectAllowed = "move";
    });
    row.addEventListener("dragend", () => { dragging = undefined; refresh(); });
    row.addEventListener("dragover", (event) => {
      if (!dragging) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = "move";
    });
    row.addEventListener("drop", (event) => {
      if (!dragging) return;
      event.preventDefault();
      event.stopPropagation();
      const moved = dragging;
      dragging = undefined;
      move(moved, index);
    });
    const thumb = newElement("span", "", "packet-thumb");
    thumb.setAttribute("aria-hidden", "true");
    if (item.thumbnail) {
      const image = newElement("img");
      image.alt = "";
      image.src = item.thumbnail;
      thumb.append(image);
    } else thumb.textContent = "PDF";
    const details = newElement("div", "", "packet-file-info");
    details.append(newElement("strong", file.name));
    let meta = error ?? "Checking PDF…";
    if (info) {
      const lastPage = firstPage + info.pages - 1;
      meta = pagesLabel(info.pages);
      if (counted) meta += firstPage === lastPage
        ? ` · Packet page ${firstPage}` : ` · Packet pages ${firstPage}–${lastPage}`;
      firstPage = lastPage + 1;
    } else counted = false;
    details.append(newElement("span", meta, error ? "packet-error" : ""));
    const controls = newElement("div", "", "packet-row-actions");
    const preview = action("Preview", `Preview ${file.name}`, () => {
      selectPreview(URL.createObjectURL(file), file.name, info.pages, item);
      if (matchMedia("(max-width: 760px)").matches) {
        const heading = byId("packet-preview-label");
        heading.focus({preventScroll: true});
        heading.scrollIntoView({block: "start"});
      }
    });
    const up = action("Up", `Move ${file.name} up`, () => move(item, index - 1));
    const down = action("Down", `Move ${file.name} down`, () => move(item, index + 1));
    const remove = action("Remove", `Remove ${file.name}`, () => {
      items.splice(items.indexOf(item), 1);
      if (active?.item === item) closePreview();
      if (item.thumbnail) URL.revokeObjectURL(item.thumbnail);
      invalidateOutput();
      refresh();
      (list.children[Math.min(index, items.length - 1)]?.querySelector("[data-action=remove]") ?? byId("select-pdfs")).focus();
      status(`Removed ${file.name}.`);
    });
    preview.disabled = !info;
    up.disabled = index === 0;
    down.disabled = index === items.length - 1;
    [preview, up, down, remove].forEach((button, index) => { button.dataset.action = ["preview", "up", "down", "remove"][index]; });
    controls.append(preview, up, down, remove);
    row.append(thumb, details, controls);
    return row;
  }));
  if (focusedId) {
    const row = [...list.children].find(item => item.dataset.file === focusedId);
    const actions = [...(row?.querySelectorAll("button") ?? [])];
    (actions.find(button => button.dataset.action === focusedAction && !button.disabled) ?? actions.find(button => !button.disabled))?.focus();
  }
  const states = items.length ? [`${items.length} ${items.length === 1 ? "PDF" : "PDFs"}`, pagesLabel(totalPages())] : [];
  if (items.some(({info, error}) => !info && !error)) states.push("Checking");
  if (items.some(({error}) => error)) states.push("Remove incompatible files");
  if (totalBytes() > maxBytes) states.push("Over 16 MiB");
  if (totalPages() > maxPages) states.push("Over 200 pages");
  byId("packet-total").textContent = states.join(" · ");
  byId("select-pdfs-label").textContent = items.length ? "Add more PDFs" : "Choose PDFs";
  byId("form-notice").hidden = !items.some(({info}) => info?.hasForm);
  byId("packet-file-actions").hidden = items.length === 0;
  byId("combine").disabled = building || Boolean(outputUrl) || !compatible();
  byId("organize-pages").disabled = building || !compatible();
}

function move(item, index) {
  const before = items.indexOf(item);
  if (before < 0 || before === index || index < 0 || index >= items.length) return;
  items.splice(before, 1);
  items.splice(index, 0, item);
  invalidateOutput();
  refresh();
  status(`Moved ${item.file.name} to position ${index + 1}.`);
}

async function makeThumbnails() {
  if (thumbnailsRunning) return;
  thumbnailsRunning = true;
  try {
    let item;
    while ((item = items.find(({info, thumbTried}) => info && !thumbTried))) {
      item.thumbTried = true;
      const url = URL.createObjectURL(item.file);
      const view = newElement("div");
      const viewer = openPagePreview(view, url, undefined, {width: 100, height: 136});
      try {
        if (await viewer.show(1)) {
          const blob = await new Promise((resolve) => view.firstElementChild.toBlob(resolve));
          if (blob && items.includes(item)) {
            item.thumbnail = URL.createObjectURL(blob);
            refresh();
          }
        }
      } catch {
        // The engine's page count and compatibility check still work without a thumbnail.
      } finally {
        viewer.close();
        URL.revokeObjectURL(url);
      }
    }
  } finally {
    thumbnailsRunning = false;
  }
}

async function checkInputs() {
  if (checking || building) return;
  checking = true;
  try {
    let item;
    while ((item = items.find(({info, error}) => !info && !error))) {
      try {
        const bytes = new Uint8Array(await item.file.arrayBuffer());
        const response = await renderOnDevice({mergeInput: bytes}, [bytes.buffer]);
        item.info = response.input;
      } catch (error) {
        item.error = error.message;
      }
      if (items.includes(item)) refresh();
      void makeThumbnails();
    }
  } finally {
    checking = false;
  }
}

function add(files) {
  const accepted = [...files].slice(0, maxPages - items.length);
  if (!accepted.length) {
    if (files.length) status("A packet can contain at most 200 PDFs.");
    return;
  }
  for (const file of accepted) {
    const item = {file, id: ++nextId};
    if (!file.size) item.error = "This file is empty.";
    else if (file.size > maxBytes) item.error = "This file exceeds 16 MiB.";
    items.push(item);
  }
  invalidateOutput();
  refresh();
  status(accepted.length < files.length
    ? "Added files up to the 200-document limit."
    : `Added ${accepted.length} ${accepted.length === 1 ? "PDF" : "PDFs"}.`);
  void checkInputs();
}

function selectPreview(url, name, pages, item) {
  closePreview();
  active = {url, item, pages, number: 1, viewer: openPagePreview(sheet, url)};
  byId("preview-name").textContent = name;
  byId("open-pdf").href = url;
  byId("open-pdf").hidden = false;
  byId("preview-controls").hidden = false;
  refresh();
  void showPage(1);
}

async function showPage(number) {
  const selected = active;
  if (!selected || number < 1 || number > selected.pages) return;
  selected.number = number;
  byId("page-back").disabled = number === 1;
  byId("page-next").disabled = number === selected.pages;
  const state = byId("page-status");
  state.textContent = `Loading page ${number}…`;
  try {
    if (await selected.viewer.show(number)) {
      native.hidden = true;
      sheet.hidden = false;
      state.textContent = `Page ${number} of ${selected.pages}`;
    }
  } catch {
    if (active !== selected || selected.number !== number) return;
    sheet.hidden = true;
    native.hidden = false;
    native.src = `${selected.url}#page=${number}`;
    state.textContent = `Page ${number} of ${selected.pages} · Browser PDF viewer`;
  }
}

async function combine() {
  if (building || outputUrl || !compatible()) return;
  invalidateOutput();
  const current = revision;
  const sources = items.map(({file}) => file);
  const pages = totalPages();
  building = true;
  refresh();
  status("Combining PDFs on this device…");
  try {
    const inputs = await Promise.all(sources.map(async (file) => new Uint8Array(await file.arrayBuffer())));
    if (current !== revision) return;
    const {pdf} = await renderOnDevice({mergePdfs: inputs}, inputs.map(({buffer}) => buffer));
    if (current !== revision) return;
    outputUrl = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
    byId("download").href = outputUrl;
    byId("download").hidden = false;
    status(`Packet ready · ${pagesLabel(pages)}.`);
    selectPreview(outputUrl, "Combined packet", pages);
  } catch (error) {
    if (current === revision) status(error.message);
  } finally {
    building = false;
    refresh();
    void checkInputs();
  }
}

byId("select-pdfs").addEventListener("change", (event) => {
  add(event.target.files);
  event.target.value = "";
});
const drop = byId("packet-files");
drop.addEventListener("dragover", (event) => {
  if (dragging || !event.dataTransfer.types.includes("Files")) return;
  event.preventDefault();
  drop.setAttribute("data-drag-over", "");
});
drop.addEventListener("dragleave", (event) => {
  if (!drop.contains(event.relatedTarget)) drop.removeAttribute("data-drag-over");
});
drop.addEventListener("drop", (event) => {
  if (dragging) return;
  event.preventDefault();
  drop.removeAttribute("data-drag-over");
  add(event.dataTransfer.files);
});
byId("combine").addEventListener("click", combine);
byId("page-back").addEventListener("click", () => showPage(active.number - 1));
byId("page-next").addEventListener("click", () => showPage(active.number + 1));
addEventListener("pagehide", (event) => {
  if (event.persisted) return;
  closePreview();
  invalidateOutput();
  for (const {thumbnail} of items) {
    if (thumbnail) URL.revokeObjectURL(thumbnail);
  }
});
mountPageOrganizer(() => items.map(({file, info}) => ({file, pages: info.pages})));
refresh();
