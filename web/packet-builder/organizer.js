import { openPagePreview } from "../assets/playground-preview.js";
import { renderOnDevice } from "../assets/render.js";

const byId = (id) => document.getElementById(id);
const make = (tag, text = "") => {
  const node = document.createElement(tag);
  node.textContent = text;
  return node;
};

export function mountPageOrganizer(getSources) {
  const dialog = byId("page-organizer");
  const list = byId("organizer-list");
  const status = byId("page-export-status");
  const downloads = byId("page-downloads");
  const insert = byId("insert-source-page");
  const range = byId("page-range");
  const sourceChoice = byId("insert-page-document");
  const sourcePage = byId("insert-page-number");
  let active;

  function discardOutputs(session) {
    for (const url of session.outputs) URL.revokeObjectURL(url);
    session.outputs = [];
    downloads.replaceChildren();
  }

  function resetPreview(session) {
    session.preview?.close();
    if (session.previewUrl) URL.revokeObjectURL(session.previewUrl);
    session.preview = undefined;
    session.previewUrl = undefined;
    byId("organizer-preview-label").textContent = "Page preview";
    byId("organizer-preview-pages").replaceChildren();
  }

  function mutate(session, pages) {
    session.history.push({ pages: session.pages, selection: new Set(session.selection) });
    if (session.history.length > 20) session.history.shift();
    session.pages = pages;
    session.selection = new Set(pages.filter(({id}) => session.selection.has(id)).map(({id}) => id));
    changed(session);
  }

  function changed(session) {
    session.version++;
    discardOutputs(session);
    resetPreview(session);
    status.textContent = "";
    range.setCustomValidity("");
    paint(session);
  }

  function action(text, label, run, disabled = false) {
    const button = make("button", text);
    button.type = "button";
    button.className = "btn xs";
    button.setAttribute("aria-label", label);
    button.disabled = disabled;
    button.addEventListener("click", run);
    return button;
  }

  function paint(session) {
    const focused = document.activeElement;
    list.replaceChildren(...session.pages.map((page, index) => {
      const name = session.sources[page.document - 1].file.name;
      const description = `Page ${index + 1} · ${name}, source page ${page.page} · ${90 * page.turns}°`;
      const row = make("li");
      row.dataset.page = page.id;
      row.className = "packet-item";
      const label = make("label", description);
      const checkbox = make("input");
      checkbox.type = "checkbox";
      checkbox.checked = session.selection.has(page.id);
      checkbox.addEventListener("change", () => {
        if (checkbox.checked) session.selection.add(page.id);
        else session.selection.delete(page.id);
        controls(session);
      });
      label.prepend(checkbox);
      const actions = make("div");
      actions.className = "packet-row-actions";
      const move = (to) => {
        const pages = [...session.pages];
        pages.splice(index, 1);
        pages.splice(to, 0, page);
        mutate(session, pages);
      };
      actions.append(
        action("Preview", `Preview page ${index + 1}`, () => showPage(session, page, description)),
        action("Up", `Move page ${index + 1} up`, () => move(index - 1), index === 0),
        action("Down", `Move page ${index + 1} down`, () => move(index + 1), index === session.pages.length - 1),
        action("Duplicate", `Duplicate page ${index + 1}`, () => {
          const copy = {...page, id: ++session.nextId};
          mutate(session, [...session.pages.slice(0, index + 1), copy, ...session.pages.slice(index + 1)]);
        }, session.pages.length >= 200),
      );
      row.append(label, actions);
      return row;
    }));
    if (focused?.closest("[data-page]")) {
      const id = focused.closest("[data-page]").dataset.page;
      const row = [...list.children].find(item => item.dataset.page === id);
      (row?.querySelector("input") ?? byId("select-all-pages")).focus();
    }
    controls(session);
  }

  function controls(session) {
    const count = session.selection.size;
    byId("organizer-status").textContent = `${session.pages.length} pages · ${count} selected`;
    byId("clear-page-selection").disabled = !count;
    byId("select-all-pages").disabled = count === session.pages.length;
    byId("rotate-pages").disabled = !count;
    byId("remove-pages").disabled = !count;
    byId("undo-pages").disabled = !session.history.length;
    insert.querySelector("button").disabled = session.pages.length >= 200;
    byId("export-pages").disabled = session.busy || !session.pages.length;
    byId("extract-pages").disabled = session.busy || !count;
    byId("split-pages").disabled = session.busy || count !== 1 || session.selection.has(session.pages[0]?.id);
  }

  async function showPage(session, page, description) {
    resetPreview(session);
    const heading = byId("organizer-preview-label");
    heading.textContent = description;
    const surface = byId("organizer-preview");
    session.previewUrl = URL.createObjectURL(session.sources[page.document - 1].file);
    const viewer = openPagePreview(surface, session.previewUrl);
    session.preview = viewer;
    try {
      if (await viewer.show(page.page, undefined, page.turns)) {
        surface.hidden = false;
        if (matchMedia("(max-width: 760px)").matches) heading.focus();
      }
    } catch {
      if (session.preview === viewer) heading.textContent = "Page preview is unavailable.";
    }
  }

  function showOutput(session, url, count, label) {
    resetPreview(session);
    const heading = byId("organizer-preview-label");
    const surface = byId("organizer-preview");
    const navigation = byId("organizer-preview-pages");
    const viewer = openPagePreview(surface, url);
    session.preview = viewer;
    let page = 1;
    const previous = action("Previous", "Previous output page", () => void show(page - 1));
    const next = action("Next", "Next output page", () => void show(page + 1));
    navigation.append(previous, next);
    async function show(number) {
      page = number;
      heading.textContent = `${label} · Page ${page} of ${count}`;
      previous.disabled = page === 1;
      next.disabled = page === count;
      try {
        if (await viewer.show(page)) surface.hidden = false;
      } catch {
        if (session.preview === viewer) heading.textContent = "Output preview is unavailable.";
      }
    }
    void show(page);
  }

  async function exportPages(groups) {
    const session = active;
    if (!session || session.busy || groups.some(group => !group.length)) return;
    const version = session.version;
    discardOutputs(session);
    session.busy = true;
    status.textContent = "Preparing page selection on this device…";
    controls(session);
    try {
      const result = [];
      for (const group of groups) {
        const documents = [...new Set(group.map(({document}) => document))];
        const inputs = await Promise.all(documents.map(async index => new Uint8Array(await session.sources[index - 1].file.arrayBuffer())));
        if (active !== session || session.version !== version) return;
        const selection = group.map(({document, page, turns}) => ({ document: documents.indexOf(document) + 1, page, turns }));
        const { pdf } = await renderOnDevice({ assemblePages: {pdfs: inputs, selection} }, inputs.map(({buffer}) => buffer));
        if (active !== session || session.version !== version) return;
        result.push(pdf);
      }
      result.forEach((pdf, index) => {
        const url = URL.createObjectURL(new Blob([pdf], {type: "application/pdf"}));
        session.outputs.push(url);
        const link = make("a", groups.length > 1 ? `Download part ${index + 1}` : "Download PDF");
        link.className = "btn accent";
        link.href = url;
        link.download = groups.length > 1 ? `packet-part-${index + 1}.pdf` : "packet-pages.pdf";
        const label = groups.length > 1 ? `Part ${index + 1}` : "Output PDF";
        const show = () => showOutput(session, url, groups[index].length, label);
        downloads.append(action(`Preview ${label}`, `Preview ${label}`, show), link);
        if (index === 0) show();
      });
      status.textContent = result.length === 1 ? "PDF ready." : `${result.length} PDFs ready.`;
    } catch (error) {
      if (active === session && session.version === version) status.textContent = error.message;
    } finally {
      session.busy = false;
      if (active === session) controls(session);
    }
  }

  byId("organize-pages").addEventListener("click", () => {
    const sources = getSources();
    let nextId = 0;
    const pages = sources.flatMap(({pages}, index) => Array.from({length: pages}, (_, page) => ({
      id: ++nextId, document: index + 1, page: page + 1, turns: 0,
    })));
    active = {sources, pages, nextId, history: [], selection: new Set(), outputs: [], version: 0, busy: false};
    status.textContent = "";
    range.value = "";
    range.setCustomValidity("");
    sourceChoice.replaceChildren(...sources.map(({file}, index) => new Option(file.name, index + 1)));
    sourcePage.value = 1;
    sourcePage.max = sources[0].pages;
    paint(active);
    dialog.showModal();
  });
  dialog.addEventListener("close", () => {
    if (!active) return;
    discardOutputs(active);
    resetPreview(active);
    active = undefined;
  });
  range.addEventListener("input", () => range.setCustomValidity(""));
  byId("select-page-range").addEventListener("submit", event => {
    event.preventDefault();
    const pages = new Set();
    for (const part of range.value.split(",")) {
      const match = /^(\d+)(?:\s*-\s*(\d+))?$/.exec(part.trim());
      const start = Number(match?.[1]);
      const end = Number(match?.[2] ?? match?.[1]);
      if (!(start >= 1 && end >= start && end <= active.pages.length)) {
        range.setCustomValidity(`Enter page numbers or ranges from 1 to ${active.pages.length}.`);
        range.reportValidity();
        return;
      }
      for (let index = start - 1; index < end; index++) pages.add(active.pages[index].id);
    }
    active.selection = pages;
    paint(active);
  });
  sourceChoice.addEventListener("change", () => {
    if (!active) return;
    sourcePage.value = 1;
    sourcePage.max = active.sources[Number(sourceChoice.value) - 1].pages;
  });
  insert.addEventListener("submit", (event) => {
    event.preventDefault();
    if (!active || active.pages.length >= 200 || !sourcePage.reportValidity()) return;
    const page = { id: ++active.nextId, document: Number(sourceChoice.value), page: sourcePage.valueAsNumber, turns: 0 };
    const selected = active.pages.findLastIndex(item => active.selection.has(item.id));
    const index = selected < 0 ? active.pages.length : selected + 1;
    mutate(active, [...active.pages.slice(0, index), page, ...active.pages.slice(index)]);
  });
  byId("select-all-pages").addEventListener("click", () => {
    active.selection = new Set(active.pages.map(({id}) => id));
    paint(active);
  });
  byId("clear-page-selection").addEventListener("click", () => {
    active.selection.clear();
    paint(active);
  });
  byId("undo-pages").addEventListener("click", () => {
    const previous = active.history.pop();
    if (!previous) return;
    active.pages = previous.pages;
    active.selection = previous.selection;
    changed(active);
  });
  byId("rotate-pages").addEventListener("click", () => mutate(active, active.pages.map(page =>
    active.selection.has(page.id) ? {...page, turns: (page.turns + 1) % 4} : page)));
  byId("remove-pages").addEventListener("click", () => mutate(active, active.pages.filter(page => !active.selection.has(page.id))));
  byId("export-pages").addEventListener("click", () => exportPages([active.pages]));
  byId("extract-pages").addEventListener("click", () => exportPages([active.pages.filter(page => active.selection.has(page.id))]));
  byId("split-pages").addEventListener("click", () => {
    const index = active.pages.findIndex(page => active.selection.has(page.id));
    if (index > 0) void exportPages([active.pages.slice(0, index), active.pages.slice(index)]);
  });
}
