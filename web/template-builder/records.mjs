import { MAX_BYTES, parseFile } from "./model.mjs";

const maxRecords = 24;
const encoder = new TextEncoder();
const kind = "pressjet-preview-records";

function checkName(name) {
  if (typeof name !== "string" || !name.trim() || name.trim() !== name || name.length > 80) {
    throw new Error("Record names must contain 1 to 80 characters.");
  }
}

function checkData(text) {
  if (typeof text !== "string") throw new Error("A record must contain JSON text.");
  const parsed = parseFile(text);
  if (!parsed || Array.isArray(parsed) || typeof parsed !== "object") {
    throw new Error("Preview data must be a JSON object.");
  }
}

export function readRecords(text) {
  const file = parseFile(text);
  if (file?.kind !== kind || file.version !== 1 || !Array.isArray(file.records)
    || file.records.length < 1 || file.records.length > maxRecords
    || !Number.isInteger(file.selected) || file.selected < 0 || file.selected >= file.records.length) {
    throw new Error("Choose a PressJet preview records file.");
  }
  const names = new Set();
  const records = file.records.map((record) => {
    if (!record || typeof record !== "object") throw new Error("Invalid preview record.");
    const { name, json } = record;
    checkName(name);
    checkData(json);
    if (names.has(name)) throw new Error("Record names must be unique.");
    names.add(name);
    return { name, json };
  });
  return { records, selected: file.selected };
}

export function mountRecords(panel, data, replaceData) {
  const byId = (id) => panel.querySelector("#" + id);
  const list = byId("record-select");
  const name = byId("record-name");
  const status = byId("record-status");
  let records = [{ name: "Default", json: data.value }];
  let selected = 0;
  let removed;
  let importId = 0;

  function display() {
    list.replaceChildren(...records.map((record, index) => new Option(record.name, index)));
    list.value = String(selected);
    name.value = records[selected].name;
    byId("record-copy").disabled = records.length >= maxRecords;
    byId("record-remove").disabled = records.length < 2;
    byId("record-restore").disabled = !removed || records.length >= maxRecords;
  }

  function syncActive() {
    records[selected].json = data.value;
    if (records.reduce((total, record) => total + encoder.encode(record.json).length, 0) > MAX_BYTES) {
      throw new Error("Preview records exceed 4 MiB. Shorten the active JSON before switching or duplicating.");
    }
  }

  function apply(index) {
    selected = index;
    replaceData(records[selected].json);
    display();
  }

  function run(action) {
    status.textContent = "";
    try {
      action();
    } catch (error) {
      status.textContent = error.message;
      display();
    }
  }

  function uniqueName(base) {
    let candidate = base;
    for (let suffix = 2; records.some((record) => record.name === candidate); suffix++) {
      candidate = base.slice(0, 74) + " " + suffix;
    }
    return candidate;
  }

  function download(text, filename) {
    const url = URL.createObjectURL(new Blob([text], {type: "application/json"}));
    const link = document.createElement("a");
    link.href = url;
    link.download = filename;
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }

  list.addEventListener("change", () => run(() => {
    syncActive();
    apply(Number(list.value));
  }));
  name.addEventListener("change", () => run(() => {
    const label = name.value.trim();
    checkName(label);
    if (records.some((record, index) => index !== selected && record.name === label)) {
      throw new Error("Choose a different record name.");
    }
    records[selected].name = label;
    display();
  }));
  byId("record-copy").addEventListener("click", () => run(() => {
    syncActive();
    const record = records[selected];
    const total = records.reduce((sum, item) => sum + encoder.encode(item.json).length, 0);
    if (total + encoder.encode(record.json).length > MAX_BYTES) throw new Error("Preview records exceed 4 MiB.");
    records.push({ name: uniqueName(record.name.slice(0, 70) + " copy"), json: record.json });
    apply(records.length - 1);
    name.focus();
    name.select();
  }));
  byId("record-remove").addEventListener("click", () => run(() => {
    records[selected].json = data.value;
    [removed] = records.splice(selected, 1);
    apply(Math.min(selected, records.length - 1));
    status.textContent = "Record removed.";
  }));
  byId("record-restore").addEventListener("click", () => run(() => {
    syncActive();
    const total = records.reduce((sum, item) => sum + encoder.encode(item.json).length, 0);
    if (total + encoder.encode(removed.json).length > MAX_BYTES) throw new Error("Preview records exceed 4 MiB.");
    records.push({ ...removed, name: uniqueName(removed.name) });
    removed = undefined;
    apply(records.length - 1);
  }));
  byId("record-data").addEventListener("click", () => run(() => {
    checkData(data.value);
    download(data.value, "pressjet-preview-data.json");
  }));
  byId("record-save").addEventListener("click", () => run(() => {
    syncActive();
    const text = JSON.stringify({ kind, version: 1, selected, records });
    readRecords(text);
    download(text, "pressjet-preview-records.json");
  }));
  byId("record-open").addEventListener("change", async (event) => {
    const input = event.currentTarget;
    const file = input.files[0];
    input.value = "";
    if (!file) return;
    const request = ++importId;
    status.textContent = "";
    try {
      if (file.size > MAX_BYTES) throw new Error("Files must be 4 MiB or smaller.");
      const result = readRecords(await file.text());
      if (request !== importId) return;
      records = result.records;
      removed = undefined;
      apply(result.selected);
    } catch (error) {
      if (request === importId) status.textContent = error.message;
    }
  });
  display();
}
