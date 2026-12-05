const FORMAT = "pressjet.visual-template";
export const MAX_BYTES = 4 * 1024 * 1024;
const MAX_DEPTH = 32;
const MAX_WORK = 100_000;
const MAX_NODES = 25_000;
const MAX_ROWS = 1000;
const encoder = new TextEncoder();

export const sizes = ["LETTER", "A4", "LEGAL", "A5"];
const node = (kind, properties, ...children) => [kind, properties, ...children];
const object = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
const has = (value, key) => Object.hasOwn(value, key);
const field = (key, row) => {
  if (!has(row, key)) throw new Error(`Missing JSON value for "${key}"`);
  return row[key];
};

export function parseFile(text) {
  if (encoder.encode(text).length > MAX_BYTES) throw new Error("Files must be 4 MiB or smaller.");
  return JSON.parse(text);
}

function budget(limit) {
  let remaining = limit;
  return () => {
    if (--remaining < 0) throw new Error("Template work limit exceeded.");
  };
}

function key(value) {
  if (typeof value !== "string" || value.length < 1 || value.length > 160) {
    throw new Error("A data key must be 1 to 160 characters.");
  }
  return value;
}

function describe(source, parent, depth, step) {
  step();
  if (depth > MAX_DEPTH) throw new Error("Template nesting exceeds 32 levels.");
  if (typeof source === "string" && parent === "text") return { text: source };
  if (!Array.isArray(source)) throw new Error("Expected a document node.");
  const [kind, first, second] = source;
  if (kind === "when" || kind === "each") {
    if (!parent || source.length !== 3) throw new Error("Invalid conditional or repeat directive.");
    return { directive: kind, key: key(first), child: describe(second, parent, depth + 1, step) };
  }
  if (kind === "field" && parent === "text") {
    if (source.length !== 2) throw new Error("Invalid inline data field.");
    return { binding: key(first) };
  }
  const permitted = {
    "": ["document"], document: ["page"], page: ["text", "view", "table", "image", "svg", "barcode", "field"],
    view: ["text", "view", "table", "image", "svg", "barcode", "field"],
    text: ["text", "image"], table: [], image: [], svg: [], barcode: [], field: [],
  };
  if (!permitted[parent]?.includes(kind)) throw new Error(`Invalid ${String(kind)} node inside ${parent || "template"}.`);
  const properties = object(first) ? first : {};
  const children = source.slice(object(first) ? 2 : 1);
  return { kind, properties, children: children.map((child) => describe(child, kind, depth + 1, step)) };
}

export function readTemplate(input) {
  const version = object(input) && (has(input, "version") ? input.version : input.v);
  if (version !== 1 || (has(input, "v") && input.v !== 1) || (input.format && input.format !== FORMAT)) {
    throw new Error("Expected a version 1 PressJet template.");
  }
  if (encoder.encode(JSON.stringify(input)).length > MAX_BYTES) throw new Error("Template exceeds 4 MiB.");
  describe(input.root, "", 0, budget(MAX_WORK));
  return { version: 1, format: FORMAT, root: input.root };
}

function scalar(value) {
  if (typeof value === "string" || Number.isFinite(value)) return String(value);
  throw new Error("Inline fields need a string or finite number.");
}

/** Expand an editor template to the native document format. The WASM engine handles layout. */
export function expandVisualTemplate(template, data, { origins } = {}) {
  if (!object(data)) throw new Error("Variables must be a JSON object.");
  const checked = readTemplate(template);
  const step = budget(MAX_WORK);
  const emitNode = budget(MAX_NODES);
  let remaining = MAX_BYTES - 64;
  const charge = (value, overhead) => {
    const text = JSON.stringify(value);
    if (text.length + overhead > remaining) throw new Error("Expanded template exceeds 4 MiB.");
    remaining -= encoder.encode(text).byteLength + overhead;
    if (remaining < 0) throw new Error("Expanded template exceeds 4 MiB.");
  };
  const root = describe(checked.root, "", 0, step);
  const locations = origins && new WeakMap();
  if (locations) {
    const content = (instruction) => instruction.directive ? content(instruction.child) : instruction;
    root.children.forEach((instruction, pageIndex) => {
      const page = content(instruction);
      locations.set(page, { pageIndex, blockIndex: -1 });
      page.children.forEach((block, blockIndex) => locations.set(content(block), { pageIndex, blockIndex }));
    });
  }
  function emit(instruction, row, context, output, dataPath, inherited) {
    step();
    if (instruction.directive) {
      const value = field(instruction.key, row);
      if (instruction.directive === "when") {
        if (typeof value !== "boolean") throw new Error("A condition needs a JSON boolean.");
        if (value) emit(instruction.child, row, context, output, dataPath, inherited);
      } else {
        if (!Array.isArray(value) || value.length > MAX_ROWS) throw new Error("A repeat needs an array of at most 1,000 objects.");
        for (const [index, item] of value.entries()) {
          if (!object(item)) throw new Error("Each item in a repeat must be an object.");
          emit(instruction.child, item, [...context, index + 1], output,
            origins ? [...dataPath, instruction.key, index] : dataPath, inherited);
        }
      }
      return;
    }
    emitNode();
    if ("text" in instruction || "binding" in instruction) {
      const text = "text" in instruction ? instruction.text : scalar(field(instruction.binding, row));
      charge(text, 1);
      output.push(text);
      return;
    }
    const { kind, properties: raw, children: source } = instruction;
    const properties = Object.fromEntries(Object.entries(raw).map(([name, value]) => {
      const bindable = name === "src" || name === "value";
      const bound = bindable && Array.isArray(value) && value.length === 2 && value[0] === "field";
      return [name, bound ? field(key(value[1]), row) : value];
    }));
    const visibleLabel = kind === "field" && properties.visibleLabel === true;
    if (kind === "field") delete properties.visibleLabel;
    if (kind === "field" && context.length && typeof properties.name === "string") {
      const suffix = `_${context.join("_")}`;
      if (suffix.length >= 64 || properties.name.length + suffix.length > 64) {
        throw new Error("Repeated field name exceeds 64 characters.");
      }
      properties.name += suffix;
    }
    charge(properties, kind.length + 51);
    const children = [];
    const origin = locations?.get(instruction) ?? inherited;
    source.forEach((child) => emit(child, row, context, children, dataPath, origin));
    const value = { type: kind, properties, children };
    if (origins && origin) origins.set(value, { ...origin, dataPath });
    if (visibleLabel && typeof properties.label === "string") {
      emitNode();
      emitNode();
      charge(properties.label, 135);
      const wrapper = { type: "view", properties: { style: { gap: 4, marginBottom: 9 } }, children: [
        { type: "text", properties: { style: { fontSize: 10 } }, children: [properties.label] },
        value,
      ] };
      if (origins && origin) origins.set(wrapper, { ...origin, dataPath });
      output.push(wrapper);
    } else {
      output.push(value);
    }
  }
  const output = [];
  emit(root, data, [], output, []);
  const layout = output[0];
  if (!layout.children.length) throw new Error("The expanded template needs a page.");
  return layout;
}

/** Return the template selection that owns a node of the generated layout. */
export function templateOrigin(layout, origins, pointer) {
  if (!/^(?:\/children\/\d+)+$/.test(pointer)) return undefined;
  let node = layout;
  let origin;
  for (const index of pointer.split("/children/").slice(1)) {
    node = node?.children?.[Number(index)];
    if (node && origins.has(node)) origin = origins.get(node);
  }
  return origin;
}

/** Split a block tuple from its conditions for the editor's property panel. */
export function unwrap(block) {
  const directives = [];
  while (["when", "each"].includes(block[0])) {
    directives.push([block[0], block[1]]);
    block = block[2];
  }
  return { block, directives };
}

export function wrap(block, directives) {
  return directives.reduceRight((inner, [name, fieldName]) => [name, fieldName, inner], block);
}

export function properties(block) {
  if (!object(block[1])) block.splice(1, 0, {});
  return block[1];
}

export function makePage() {
  return node("page", { size: "A4", style: { padding: 44, display: "block" } });
}

export function makeTemplate() {
  const page = makePage();
  page.push(node("text", {
    role: "heading", level: 1, style: { fontFamily: "Archivo", fontSize: 30, marginBottom: 15 },
  }, "New document"));
  page.push(node("text", {}, "Write here or insert a block."));
  return { version: 1, format: FORMAT, root: node("document", { title: "New document", lang: "en" }, page) };
}

export function tableFromText(text) {
  const lines = text.trimEnd().split("\n").map((line) => line.split("\t"));
  const width = lines[0].length;
  if (width < 1 || width > 20 || lines.length > 200 || lines.some((items) => items.length !== width)) {
    throw new Error("A table must have 1–20 columns, equal row lengths and at most 200 rows.");
  }
  return node("view", { role: "table", style: { marginBottom: 10 } }, ...lines.map((values, n) =>
    node("view", { role: "row", style: { flexDirection: "row" } }, ...values.map((text) =>
      node("view", { role: n === 0 ? "headerCell" : "cell", style: {
        padding: 5, flex: "1 1 0", borderWidth: 0.5, borderColor: "#9ba7a4",
        ...(n === 0 ? { backgroundColor: "#e9f1ee" } : {}),
      } }, node("text", {}, text || " ")),
    )),
  ));
}

export function blockType(block) {
  const [kind, props = {}] = block;
  if (kind === "field") return props.kind === "signature" ? "signature" : "field";
  if (kind === "view" && props.role === "table") return "table";
  if (kind === "text" && props.fixed && props.style?.position === "absolute") {
    if (props.style.top !== undefined) return "header";
    if (props.style.bottom !== undefined) return "footer";
  }
  return kind;
}

export async function readImage(file) {
  if (!["image/png", "image/jpeg"].includes(file.type) || file.size > 2 * 1024 * 1024) {
    throw new Error("Choose a PNG or JPEG of at most 2 MiB.");
  }
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(new Error("The image could not be read."));
    reader.readAsDataURL(file);
  });
}
