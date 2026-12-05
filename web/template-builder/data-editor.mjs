import { parseFile } from "./model.mjs";

const pageSize = 20;
const historyLimit = 20;
const historyBytes = 4 * 1024 * 1024;
const isObject = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
const labelFor = (path) => path.reduce((label, key) => label + `[${JSON.stringify(key)}]`, "Data");
const onPath = (prefix, path) => prefix.every((part, index) => part === path[index]) && prefix.length <= path.length;

function element(tag, text) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
}

function action(text, run, label = text) {
  const button = element("button", text);
  button.type = "button";
  button.setAttribute("aria-label", label);
  button.addEventListener("click", run);
  return button;
}

function parseData(text) {
  const result = parseFile(text);
  if (!isObject(result)) throw new Error("Preview data must be a JSON object.");
  const pending = [result];
  while (pending.length) {
    const value = pending.pop();
    if (value !== null && typeof value === "object") {
      for (const child of Object.values(value)) pending.push(child);
    } else if (typeof value === "number" &&
      (!Number.isFinite(value) || Object.is(value, -0) || (Number.isInteger(value) && !Number.isSafeInteger(value)))) {
      throw new Error("Use the JSON editor for numbers outside the visual editor’s range.");
    }
  }
  return result;
}

export function mountDataEditor({ panel, textarea, visual, status, onChange }) {
  const rawButton = panel.querySelector("#data-raw");
  const visualButton = panel.querySelector("#data-visual");
  const undo = panel.querySelector("#data-undo");
  const redo = panel.querySelector("#data-redo");
  const past = [];
  const future = [];
  let recorded = textarea.value;
  let mode = "visual";
  const offsets = new Map();

  function log(history, text) {
    history.push(text);
    let size = history.reduce((total, entry) => total + entry.length * 2, 0);
    while (history.length > historyLimit || size > historyBytes) size -= history.shift().length * 2;
  }

  function updateButtons() {
    undo.disabled = !past.length && textarea.value === recorded;
    redo.disabled = !future.length || textarea.value !== recorded;
  }

  function record() {
    if (textarea.value === recorded) return;
    log(past, recorded);
    recorded = textarea.value;
    future.length = 0;
    updateButtons();
  }

  function restore(from, to) {
    record();
    if (!from.length) return;
    log(to, recorded);
    textarea.value = recorded = from.pop();
    updateButtons();
    refresh();
    onChange();
  }

  function change(run, focus) {
    try {
      const data = parseData(textarea.value);
      run(data);
      const next = JSON.stringify(data, null, 2);
      parseData(next);
      textarea.value = next;
      record();
      status.textContent = "";
      if (focus) {
        refresh(focus);
        (visual.querySelector("[data-data-focus]") ?? visualButton).focus();
      }
      onChange();
    } catch (error) {
      status.textContent = error.message;
    }
  }

  function leaf(value, path, missing = false) {
    const input = element("input");
    const type = typeof value;
    const checkbox = type === "boolean";
    const text = type === "string";
    input.setAttribute("aria-label", labelFor(path));
    if (checkbox) {
      input.type = "checkbox";
      input.checked = value;
    } else {
      input.value = missing ? "" : text ? value : JSON.stringify(value);
      if (missing) input.placeholder = "Missing · enter JSON";
      else if (value === null) input.title = "Null · enter a JSON value to replace it";
      else if (type === "number") input.inputMode = "decimal";
    }
    input.addEventListener("change", () => {
      if (missing && !input.value.trim()) return;
      change((data) => {
        const owner = path.slice(0, -1).reduce((node, key) => node[key], data);
        const next = checkbox ? input.checked : text ? input.value : parseFile(input.value);
        if (type === "number" && typeof next !== "number") throw new Error("Enter a JSON number.");
        Object.defineProperty(owner, path.at(-1), { value: next, writable: true, configurable: true, enumerable: true });
      }, missing || value === null ? path : undefined);
    });
    return input;
  }

  function collection(value, path, target, focus) {
    const panel = element("details");
    const summary = element("summary", Array.isArray(value) ? `${value.length} items` : `${Object.keys(value).length} fields`);
    const body = element("div");
    panel.append(summary, body);
    target.append(panel);
    const populate = () => {
      if (panel.open && !body.childElementCount) fields(value, path, body, focus);
    };
    panel.addEventListener("toggle", populate);
    if (focus && onPath(path, focus)) {
      panel.open = true;
      populate();
      if (path.length === focus.length) summary.dataset.dataFocus = "";
    }
  }

  function showValue(value, path, target, focus, missing) {
    if (value !== null && typeof value === "object") collection(value, path, target, focus);
    else {
      const input = leaf(value, path, missing);
      if (focus && path.length === focus.length && onPath(path, focus)) input.dataset.dataFocus = "";
      target.append(input);
    }
  }

  function fields(value, path, target, focus) {
    const array = Array.isArray(value);
    const keys = Object.keys(value);
    const id = JSON.stringify(path);
    const found = focus && onPath(path, focus) ? keys.indexOf(String(focus[path.length])) : -1;
    if (found >= 0) offsets.set(id, Math.floor(found / pageSize) * pageSize);
    const last = Math.max(0, Math.floor((keys.length - 1) / pageSize) * pageSize);
    const start = Math.min(offsets.get(id) ?? 0, last);
    const visible = keys.slice(start, start + pageSize);
    const inData = (data) => path.reduce((node, key) => node[key], data);
    const redraw = (offset) => {
      offsets.set(id, offset);
      target.replaceChildren();
      fields(inData(parseData(textarea.value)), path, target);
      target.querySelector("button")?.focus();
    };
    if (keys.length > pageSize) {
      const nav = element("div");
      nav.className = "row-actions";
      const previous = action("Previous", () => redraw(start - pageSize), `Previous entries in ${labelFor(path)}`);
      const next = action("Next", () => redraw(start + pageSize), `Next entries in ${labelFor(path)}`);
      previous.disabled = start === 0;
      next.disabled = start === last;
      nav.append(previous, element("span", `${start + 1}–${start + visible.length} of ${keys.length}`), next);
      target.append(nav);
    }
    const append = (newValue) => change((data) => inData(data).push(newValue), [...path, keys.length]);
    const records = array && value.length && visible.every((key) => isObject(value[key]));
    const columns = records ? [...new Set(visible.flatMap((key) => Object.keys(value[key])))].slice(0, 13) : [];
    if (records && columns.length > 0 && columns.length <= 12) {
      const table = element("table");
      const head = table.createTHead().insertRow();
      for (const name of ["Row", ...columns, "Actions"]) {
        const heading = element("th", name);
        heading.scope = "col";
        head.append(heading);
      }
      const body = table.createTBody();
      for (const key of visible) {
        const index = Number(key);
        const row = body.insertRow();
        const heading = element("th", String(index + 1));
        heading.scope = "row";
        if (focus && onPath([...path, index], focus)) {
          row.classList.add("data-selected");
          heading.tabIndex = -1;
          if (focus.length === path.length + 1) heading.dataset.dataFocus = "";
        }
        row.append(heading);
        for (const name of columns) {
          const record = value[key];
          const exists = Object.hasOwn(record, name);
          showValue(exists ? record[name] : undefined, [...path, index, name], row.insertCell(), focus, !exists);
        }
        row.insertCell().append(action("Duplicate", () => change((data) => {
          const items = inData(data);
          items.splice(index + 1, 0, structuredClone(items[index]));
        }, [...path, index + 1]), `Duplicate row ${index + 1}`));
      }
      const scroll = element("div");
      scroll.className = "data-table";
      scroll.setAttribute("aria-label", `Table of ${labelFor(path)}`);
      scroll.tabIndex = 0;
      scroll.append(table);
      target.append(scroll);
    } else {
      const list = element("ul");
      for (const key of visible) {
        const part = array ? Number(key) : key;
        const row = element("li");
        row.append(element("span", array ? `Item ${part + 1}` : key));
        showValue(value[key], [...path, part], row, focus);
        list.append(row);
      }
      target.append(list);
    }
    if (array) {
      target.append(action(records || !value.length ? "Add row" : "Add item", () => append(records || !value.length ? {} : null)));
    } else {
      const form = element("form");
      const key = element("input");
      key.placeholder = "Field name";
      key.required = true;
      key.setAttribute("aria-label", `New field in ${labelFor(path)}`);
      const add = element("button", "Add field");
      add.type = "submit";
      form.append(key, add);
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        change((data) => {
          const owner = inData(data);
          if (Object.hasOwn(owner, key.value)) throw new Error("That field already exists.");
          Object.defineProperty(owner, key.value, { value: null, writable: true, configurable: true, enumerable: true });
        }, [...path, key.value]);
      });
      target.append(form);
    }
  }

  function refresh(focus) {
    if (mode !== "visual") return;
    status.textContent = "";
    visual.replaceChildren();
    try {
      fields(parseData(textarea.value), [], visual, focus);
    } catch (error) {
      status.textContent = error.message;
    }
  }

  function choose(next) {
    record();
    mode = next;
    const raw = mode === "raw";
    panel.querySelector("#data-source").hidden = !raw;
    visual.hidden = raw;
    rawButton.setAttribute("aria-pressed", String(raw));
    visualButton.setAttribute("aria-pressed", String(!raw));
    status.textContent = "";
    refresh();
  }

  rawButton.addEventListener("click", () => choose("raw"));
  visualButton.addEventListener("click", () => choose("visual"));
  undo.addEventListener("click", () => restore(past, future));
  redo.addEventListener("click", () => restore(future, past));
  textarea.addEventListener("input", () => {
    updateButtons();
    onChange();
  });
  textarea.addEventListener("change", record);
  panel.addEventListener("toggle", () => {
    if (panel.open && !visual.childElementCount) refresh();
  });
  updateButtons();

  return {
    replace(text) {
      textarea.value = recorded = text;
      past.length = future.length = 0;
      offsets.clear();
      updateButtons();
      refresh();
      onChange();
    },
    reveal(path) {
      choose("visual");
      panel.open = true;
      refresh(path);
      (visual.querySelector("[data-data-focus]") ?? visualButton).focus();
    },
  };
}
