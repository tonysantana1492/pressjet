import { inspectionPointer } from "./runtime/renderer.js";

function locationFor(diagnostic, inspection, idsByPointer) {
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

function makeAction(text, action) {
  const button = document.createElement("button");
  button.className = "btn xs";
  button.type = "button";
  button.textContent = text;
  button.addEventListener("click", action);
  return button;
}

export function showDiagnostics(panel, summary, list, {
  diagnostics, inspection, input, goToPage, goToLine, originActions,
}) {
  list.replaceChildren();
  const omitted = inspection?.omittedDiagnostics ?? 0;
  const findings = inspection?.diagnostics ?? diagnostics;
  const count = findings.length + omitted;
  summary.textContent = count ? `Diagnostics (${count})` : "Diagnostics";
  panel.hidden = !count && !inspection;
  panel.open = count > 0;

  const idsByPointer = new Map();
  if (findings.some(({ pointer }) => pointer) && inspection) {
    for (const id of Object.keys(inspection.nodes)) {
      idsByPointer.set(inspectionPointer(inspection, id), id);
    }
  }
  const groups = new Map();
  for (const finding of findings) {
    const page = finding.page ?? 0;
    if (!groups.has(page)) groups.set(page, []);
    groups.get(page).push(finding);
  }

  function paragraph(parent, text, className) {
    const item = document.createElement("p");
    item.textContent = text;
    if (className) item.className = className;
    parent.append(item);
  }

  for (const page of [...groups.keys()].sort((left, right) => left - right)) {
    const title = document.createElement("h3");
    title.textContent = page ? `Page ${page}` : "Document";
    const entries = document.createElement("ul");
    list.append(title, entries);
    for (const diagnostic of groups.get(page)) {
      const entry = document.createElement("li");
      const { line, box } = locationFor(diagnostic, inspection, idsByPointer);
      paragraph(entry, `${diagnostic.severity === "error" ? "Error" : "Warning"} · ${diagnostic.message}`);
      if (diagnostic.fix) paragraph(entry, diagnostic.fix, "pg-fix");
      if (diagnostic.pointer && input === "json") {
        paragraph(entry, `Generated layout path ${diagnostic.pointer}`, "pg-fix");
      }
      const actions = document.createElement("div");
      actions.className = "pg-diagnostic-actions";
      if (page) actions.append(makeAction(`Show page ${page}`, () => goToPage(page, box)));
      if (input === "html" && Number.isInteger(line)) {
        actions.append(makeAction(`Go to HTML line ${line}`, () => goToLine(line)));
      }
      for (const { label, run } of originActions?.(diagnostic.pointer) ?? []) {
        actions.append(makeAction(label, run));
      }
      if (actions.childElementCount) entry.append(actions);
      entries.append(entry);
    }
  }
  if (omitted) paragraph(list, `${omitted} more findings exceeded the inspection limit.`);
  if (!count && inspection) paragraph(list, "No rendering diagnostics.");
}
