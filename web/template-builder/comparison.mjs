import { openPagePreview, pdfViewer } from "../assets/playground-preview.js";
import { comparePageText } from "./compare-model.mjs";

const byId = (id) => document.getElementById(id);
const MAX_BYTES = 16 * 1024 * 1024;
const MAX_TEXT = 2 * 1024 * 1024;
const node = (tag, text) => {
  const element = document.createElement(tag);
  element.textContent = text;
  return element;
};

async function digest(bytes) {
  return [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))]
    .map(byte => byte.toString(16).padStart(2, "0")).join("");
}

async function extract(load, url, active) {
  const task = load(url);
  active.tasks.add(task);
  try {
    const pdf = await task.promise;
    if (pdf.numPages > 200) throw new Error("Compare up to 200 pages per revision.");
    const pages = [];
    let total = 0;
    for (let page = 1; page <= pdf.numPages; page++) {
      if (active.closed) throw new Error("Comparison closed.");
      const source = await pdf.getPage(page);
      const { items } = await source.getTextContent();
      const text = items.map(item => item.str ?? "").join(" ");
      total += text.length;
      if (total > MAX_TEXT) throw new Error("Comparison text exceeds the local limit.");
      pages.push(text);
      source.cleanup();
    }
    return pages;
  } finally {
    if (active.tasks.delete(task)) await task.destroy();
  }
}

function imageDifference(left, right) {
  if (!left || !right) return { status: "page-added-or-removed" };
  if (left.width !== right.width || left.height !== right.height) return { status: "page-size-changed" };
  const sample = document.createElement("canvas");
  sample.width = 200;
  sample.height = Math.max(1, Math.min(300, Math.round(200 * left.height / left.width)));
  const surface = sample.getContext("2d", { willReadFrequently: true });
  const read = (image) => {
    surface.fillStyle = "#fff";
    surface.fillRect(0, 0, sample.width, sample.height);
    surface.drawImage(image, 0, 0, sample.width, sample.height);
    return surface.getImageData(0, 0, sample.width, sample.height).data;
  };
  const a = read(left), b = read(right);
  let changed = 0;
  for (let i = 0; i < a.length; i += 4) {
    if (Math.max(Math.abs(a[i] - b[i]), Math.abs(a[i + 1] - b[i + 1]), Math.abs(a[i + 2] - b[i + 2])) > 12) changed++;
  }
  return { status: changed ? "visual-change" : "no-sampled-change", changedPixels: changed, sampledPixels: a.length / 4 };
}

export function mountComparison(show) {
  const dialog = byId("comparison");
  const status = byId("compare-status");
  const pairChoice = byId("compare-pair");
  const noteSide = byId("compare-note-side");
  const beforeSheet = byId("compare-before"), afterSheet = byId("compare-after");
  const keep = byId("keep-revision"), compare = byId("compare-revision");
  const comments = [];
  let current;
  let baseline;
  let session;

  function buttons() {
    keep.disabled = !current || current === baseline;
    compare.disabled = !current || !baseline || current === baseline;
  }

  function removeViewers(active) {
    for (const viewer of active.viewers) viewer.close();
    active.viewers = [];
  }

  function close() {
    if (!session) return;
    session.closed = true;
    removeViewers(session);
    for (const task of session.tasks) void task.destroy().catch(() => {});
    session.tasks.clear();
    for (const url of Object.values(session.urls)) URL.revokeObjectURL(url);
    session = undefined;
  }

  function noteTarget(active) {
    const pair = active.report.pairs[Number(pairChoice.value)];
    const side = noteSide.value;
    return { revision: active.hashes[side], page: pair[side] };
  }

  function noteList(active) {
    const target = noteTarget(active);
    byId("compare-note-form").querySelector("button").disabled = !target.page;
    const list = byId("compare-note-list");
    list.replaceChildren(...comments.filter(item => item.revision === target.revision && item.page === target.page).map(item => {
      const row = node("li", "");
      row.append(node("p", `${item.author}: ${item.text}`));
      if (item.point) row.append(node("p", `At ${Math.round(item.point.x * 100)}%, ${Math.round(item.point.y * 100)}% of the page`));
      for (const reply of item.replies) row.append(node("p", `${reply.author}: ${reply.text}`));
      const button = node("button", item.resolved ? "Reopen" : "Resolve");
      button.type = "button";
      button.addEventListener("click", () => { item.resolved = !item.resolved; noteList(active); });
      const thread = node("details", "");
      const summary = node("summary", "Reply");
      const form = node("form", "");
      const reply = node("textarea", "");
      reply.setAttribute("aria-label", "Reply");
      reply.maxLength = 2000;
      reply.required = true;
      const submit = node("button", "Post reply");
      form.append(reply, submit);
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        const author = byId("compare-author").value.trim();
        const text = reply.value.trim();
        if (!author) {
          byId("compare-author").reportValidity();
          return;
        }
        if (!text) return;
        item.replies.push({author, text});
        noteList(active);
      });
      thread.append(summary, form);
      row.append(button, thread);
      return row;
    }));
  }

  async function showPair() {
    const active = session;
    if (!active?.report) return;
    const index = Number(pairChoice.value);
    const pair = active.report.pairs[index];
    const token = ++active.navigation;
    removeViewers(active);
    active.point = undefined;
    byId("compare-visual").textContent = "Loading page comparison…";
    noteList(active);
    try {
      const canvases = await Promise.all(Object.entries(pair).map(async ([side, page]) => {
        const sheet = side === "before" ? beforeSheet : afterSheet;
        if (!page) {
          sheet.replaceChildren(node("p", "No page on this revision."));
          sheet.hidden = false;
          return null;
        }
        const viewer = openPagePreview(sheet, active.urls[side]);
        active.viewers.push(viewer);
        sheet.replaceChildren();
        sheet.hidden = false;
        return await viewer.show(page) ? sheet.querySelector("canvas") : null;
      }));
      if (session !== active || active.navigation !== token) return;
      const result = imageDifference(...canvases);
      active.visual[index] = result;
      byId("compare-visual").textContent = {
        "page-added-or-removed": "This page appears in one revision.",
        "page-size-changed": "Page dimensions changed.",
        "visual-change": "This pair has visible changes.",
        "no-sampled-change": "No visible changes at preview resolution.",
      }[result.status];
    } catch (error) {
      if (session === active && active.navigation === token) byId("compare-visual").textContent = error.message;
    }
  }

  function showChanges(report) {
    const entries = byId("compare-changes");
    entries.replaceChildren();
    byId("compare-text-summary").textContent = report.textAvailable
      ? `Text changes (${report.changes.length})` : "No selectable text · Visual comparison";
    for (const change of report.changes.slice(0, 100)) {
      const entry = node("li", "");
      for (const [side, label] of [["before", "Kept"], ["after", "Current"]]) {
        if (!change[side]) continue;
        const preview = node("p", `${label} · ${change[side].slice(0, 500)}${change[side].length > 500 ? "…" : ""}`);
        preview.className = side === "before" ? "compare-removed" : "compare-added";
        entry.append(preview);
      }
      const target = report.pairs.findIndex(pair => change.afterPages.includes(pair.after) ||
        (!change.afterPages.length && change.beforePages.includes(pair.before)));
      if (target >= 0) {
        const jump = node("button", "Show page");
        jump.type = "button";
        jump.addEventListener("click", () => { pairChoice.value = target; void showPair(); });
        entry.append(jump);
      }
      entries.append(entry);
    }
    if (report.changes.length > 100) entries.append(node("li", "Additional changes are included in the JSON report."));
    byId("compare-text").open = report.changes.length > 0;
  }

  for (const [source, target] of [[beforeSheet, afterSheet], [afterSheet, beforeSheet]]) {
    source.addEventListener("scroll", () => {
      if (!byId("compare-zoom").value || byId("compare-zoom").value === "1") return;
      for (const [offset, content, viewport] of [
        ["scrollLeft", "scrollWidth", "clientWidth"], ["scrollTop", "scrollHeight", "clientHeight"],
      ]) {
        const range = source[content] - source[viewport];
        const next = range > 0 ? Math.round(source[offset] / range * (target[content] - target[viewport])) : 0;
        if (Math.abs(target[offset] - next) > 2) target[offset] = next;
      }
    });
  }

  keep.addEventListener("click", () => {
    if (!current) return;
    baseline = current;
    buttons();
    show("Kept this PDF for comparison. Edit the template or preview data, then compare.");
  });

  compare.addEventListener("click", async () => {
    if (!current || !baseline || current === baseline) return;
    if (current.pdf.size > MAX_BYTES || baseline.pdf.size > MAX_BYTES) {
      show("Each comparison PDF must be 16 MiB or smaller.", true);
      return;
    }
    const versions = {before: baseline, after: current};
    const active = {
      urls: {before: URL.createObjectURL(baseline.pdf), after: URL.createObjectURL(current.pdf)},
      tasks: new Set(), viewers: [], navigation: 0, closed: false, visual: {},
    };
    session = active;
    status.textContent = "Comparing revisions…";
    byId("compare-visual").textContent = "";
    for (const id of ["compare-actions", "compare-pages", "compare-text", "compare-notes"]) byId(id).hidden = true;
    dialog.showModal();
    try {
      const load = await pdfViewer();
      if (active.closed) return;
      for (const side of ["before", "after"]) {
        const pages = await extract(load, active.urls[side], active);
        active[side] = pages;
      }
      const hashes = await Promise.all(Object.values(versions).map(async ({pdf}) => digest(await pdf.arrayBuffer())));
      if (session !== active) return;
      active.hashes = {before: hashes[0], after: hashes[1]};
      active.report = comparePageText(active.before, active.after);
      const report = active.report;
      status.textContent = `${report.beforePages} → ${report.afterPages} pages.`
        + (versions.before.data === versions.after.data ? "" : " The preview data differs between revisions.")
        + (report.coarse ? " Large text changes are grouped in the report." : "");
      pairChoice.replaceChildren(...report.pairs.map(({before, after}, index) =>
        new Option(`Kept ${before ?? "—"} · Current ${after ?? "—"}`, index)));
      for (const id of ["compare-actions", "compare-pages", "compare-text", "compare-notes"]) byId(id).hidden = false;
      showChanges(report);
      void showPair();
    } catch (error) {
      if (session === active) status.textContent = error.message;
    }
  });

  pairChoice.addEventListener("change", showPair);
  byId("compare-zoom").addEventListener("change", (event) => {
    byId("compare-pages").style.setProperty("--compare-width", `${Number(event.target.value) * 100}%`);
  });
  for (const [side, sheet] of [["before", beforeSheet], ["after", afterSheet]]) {
    sheet.addEventListener("click", (event) => {
      if (!session?.report || !(event.target instanceof HTMLCanvasElement)) return;
      const box = event.target.getBoundingClientRect();
      noteSide.value = side;
      session.point = { ...noteTarget(session), x: (event.clientX - box.left) / box.width, y: (event.clientY - box.top) / box.height };
      byId("compare-notes").open = true;
      noteList(session);
    });
  }
  noteSide.addEventListener("change", () => { if (session?.report) noteList(session); });
  byId("compare-note-form").addEventListener("submit", (event) => {
    event.preventDefault();
    if (!session?.report) return;
    const target = noteTarget(session);
    const author = byId("compare-author").value.trim();
    const text = byId("compare-comment").value.trim();
    if (!target.page || !author || !text) return;
    const point = session.point;
    comments.push({ ...target, author, text, resolved: false, replies: [],
      ...(point?.revision === target.revision && point.page === target.page ? {point: {x: point.x, y: point.y}} : {}) });
    session.point = undefined;
    byId("compare-comment").value = "";
    noteList(session);
  });
  byId("compare-report").addEventListener("click", () => {
    if (!session?.report) return;
    const { hashes, report, visual } = session;
    const data = { ...report, revisions: hashes, visual,
      comments: comments.filter(item => Object.values(hashes).includes(item.revision)) };
    const uri = URL.createObjectURL(new Blob([JSON.stringify(data, null, 2)], { type: "application/json" }));
    const link = document.createElement("a");
    link.href = uri;
    link.download = "pressjet-comparison.json";
    link.click();
    setTimeout(() => URL.revokeObjectURL(uri), 1000);
  });
  dialog.addEventListener("close", close);

  return {
    setCurrent(value) {
      current = value;
      buttons();
    },
  };
}
