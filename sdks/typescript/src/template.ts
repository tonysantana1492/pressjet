/** Deterministic expansion of a compact JSON template into the native Pressjet document. */
import type { DocumentNode, PressjetNode, Style } from "./types.js";

// Tables and SVG artwork are not part of the template grammar: write tables as views, or build
// the native node.
type Kind = Exclude<PressjetNode["type"], "table" | "svg" | "field">;
type RecordValue = Record<string, unknown>;
type ExpandedNode = { type: Kind; properties: RecordValue; children: Child[] };
type Child = string | ExpandedNode;
type Emit = (record: RecordValue, output: Child[], budget: Budget) => void;

const MAX_DEPTH = 32;
const MAX_STEPS = 500_000;
const MAX_UNITS = 16 * 1024 * 1024;
const MAX_TEXT = 100_000;
const MAX_BARCODE_VALUE = 4000;
const BLOCKS: Kind[] = ["view", "text", "image", "barcode"];
const CHILDREN: Record<Kind, readonly Kind[]> = {
  document: ["page"],
  page: BLOCKS,
  view: BLOCKS,
  text: ["text", "image"],
  image: [],
  barcode: [],
};
const BOX_KEYS = ["style", "wrap", "break", "fixed", "hideOnFirstPage", "keepWithNext", "role", "alt", "id"];
const TAGGED_BLOCK_KEYS = [
  "keepTogether",
  "level",
  "lang",
  "headerScope",
  "columnSpan",
  "rowSpan",
  "tableHeaderId",
  "headers",
];
const HEADER_NAME = /^[A-Za-z0-9_.:-]{1,64}$/;
const PROPERTIES: Record<Kind, readonly string[]> = {
  document: [
    "title",
    "author",
    "lang",
    "hyphenationExceptions",
    "created",
    "conformance",
    "verification",
    "facturX",
  ],
  page: ["size", "style"],
  view: [...BOX_KEYS, ...TAGGED_BLOCK_KEYS, "tableColumns"],
  text: [...BOX_KEYS, ...TAGGED_BLOCK_KEYS, "pageNumberText", "href", "floatExclusion"],
  image: [...BOX_KEYS, "src", "inlineBaseline", "href"],
  barcode: [...BOX_KEYS, "format", "value", "errorCorrection", "columns"],
};
// The keys of the document's `verification` object and the JSON type of each.
const VERIFICATION_KEYS: Readonly<Record<string, "string" | "number" | "boolean">> = {
  id: "string",
  url: "string",
  format: "string",
  position: "string",
  size: "number",
  inset: "number",
  caption: "boolean",
};
const BOOLEAN_KEYS: ReadonlySet<string> = new Set([
  "fixed",
  "hideOnFirstPage",
  "wrap",
  "break",
  "keepTogether",
  "keepWithNext",
  "inlineBaseline",
]);
// The page size pattern of `spec/document.schema.json`.
const PAGE_SIZE =
  /^\s*((LETTER|A4|LEGAL|A5)(\s+(landscape|portrait))?|[0-9.]+(pt|px|in|cm|mm)?\s+[0-9.]+(pt|px|in|cm|mm)?)\s*$/;
const STYLE_KEYS: ReadonlySet<string> = new Set<keyof Style>([
  "display",
  "boxSizing",
  "flex",
  "flexDirection",
  "flexWrap",
  "alignSelf",
  "alignItems",
  "justifyContent",
  "gap",
  "width",
  "height",
  "maxWidth",
  "maxHeight",
  "minWidth",
  "minHeight",
  "padding",
  "paddingVertical",
  "paddingHorizontal",
  "paddingTop",
  "paddingBottom",
  "paddingLeft",
  "paddingRight",
  "margin",
  "marginTop",
  "marginBottom",
  "marginLeft",
  "marginRight",
  "marginVertical",
  "marginHorizontal",
  "fontFamily",
  "fontSize",
  "fontWeight",
  "fontStyle",
  "letterSpacing",
  "lineHeight",
  "textAlign",
  "textWrap",
  "hyphens",
  "fontFeatureSettings",
  "fontVariantNumeric",
  "maxLines",
  "textOverflow",
  "textDecoration",
  "orphans",
  "widows",
  "color",
  "backgroundColor",
  "backgroundImage",
  "boxShadow",
  "position",
  "top",
  "bottom",
  "left",
  "right",
  "borderRadius",
  "borderBottomLeftRadius",
  "borderBottomRightRadius",
  "borderTopRightRadius",
  "borderTopLeftRadius",
  "borderWidth",
  "borderColor",
  "borderStyle",
  "borderTop",
  "borderRight",
  "borderBottom",
  "borderLeft",
  "borderTopWidth",
  "borderRightWidth",
  "borderBottomWidth",
  "borderLeftWidth",
  "borderTopColor",
  "borderRightColor",
  "borderBottomColor",
  "borderLeftColor",
  "borderTopStyle",
  "borderRightStyle",
  "borderBottomStyle",
  "borderLeftStyle",
  "objectFit",
  "objectPosition",
  "opacity",
  "transform",
  "transformOrigin",
]);

function fail(path: string, reason: string): never {
  throw new TypeError(`Pressjet template at ${path}: ${reason}`);
}

function record(value: unknown): value is RecordValue {
  return (
    typeof value === "object" &&
    value !== null &&
    (Object.getPrototypeOf(value) === Object.prototype || Object.getPrototypeOf(value) === null)
  );
}

// Read JSON data properties only. Keys such as "__proto__" or "a.b" are just exact own keys.
function own(object: object, key: string | number, path: string): unknown {
  const property = Object.getOwnPropertyDescriptor(object, key);
  if (!property || !property.enumerable || !Object.hasOwn(property, "value")) {
    fail(path, `expected own JSON field ${JSON.stringify(String(key).slice(0, 160))}`);
  }
  return property.value;
}

class Budget {
  steps = MAX_STEPS;
  units = MAX_UNITS;

  charge(units: number, path: string): void {
    this.units -= units;
    if (this.units < 0) fail(path, "text and property size limit exceeded");
  }

  take(path: string, units = 0): void {
    if (--this.steps < 0) fail(path, "work limit exceeded");
    this.charge(units, path);
  }
}

function fieldName(value: unknown, path: string): string {
  if (typeof value !== "string" || value.length > 160) {
    fail(path, "expected a field name of at most 160 UTF-16 units");
  }
  return value;
}

function embeddedImage(value: string): boolean {
  let payload = value;
  if (value.startsWith("data:")) {
    const header = /^data:image\/(?:png|jpeg);base64,/.exec(value);
    if (!header) return false;
    payload = value.slice(header[0].length);
  }
  return (
    (payload.startsWith("iVBORw0KGgo") || payload.startsWith("/9j/")) &&
    payload.length % 4 === 0 &&
    /^[a-zA-Z0-9+/]+={0,2}$/.test(payload) &&
    !/\s/.test(payload)
  );
}

// Validate native property names and scalar shapes once. The renderer checks CSS values,
// actual image bytes and layout with its usual native validation.
function readProperties(
  kind: Kind,
  input: RecordValue,
  path: string,
  source: Budget,
): {
  props: RecordValue;
  units: number;
  imageField: string | undefined;
  valueField: string | undefined;
} {
  const props: RecordValue = {};
  let units = 0;
  let imageField: string | undefined;
  let valueField: string | undefined;
  for (const key of Object.keys(input)) {
    if (!PROPERTIES[kind].includes(key)) fail(path, `unknown ${kind} property ${key.slice(0, 80)}`);
    const value = own(input, key, path);
    if (key === "style") {
      if (!record(value)) fail(path, "style must be an object");
      const style: RecordValue = {};
      for (const name of Object.keys(value)) {
        if (!STYLE_KEYS.has(name)) fail(path, `unknown style property ${name.slice(0, 80)}`);
        const scalar = own(value, name, path);
        if (
          !(typeof scalar === "number" && Number.isFinite(scalar) && Math.abs(scalar) <= 100_000) &&
          !(typeof scalar === "string" && scalar.length <= 160)
        ) {
          fail(path, `invalid style value for ${name}`);
        }
        style[name] = scalar;
        units += name.length + String(scalar).length;
      }
      props.style = style;
    } else if (BOOLEAN_KEYS.has(key)) {
      if (typeof value !== "boolean") fail(path, `${key} must be a boolean`);
      props[key] = value;
    } else if (key === "floatExclusion") {
      if (!record(value) || Object.keys(value).length !== 3) fail(path, "invalid float exclusion");
      const side = own(value, "side", path);
      const width = own(value, "width", path);
      const height = own(value, "height", path);
      const dimension = (number: unknown): number is number =>
        typeof number === "number" && number > 0 && number <= 2000;
      if ((side !== "left" && side !== "right") || !dimension(width) || !dimension(height)) {
        fail(path, "invalid float exclusion");
      }
      units += side.length + String(width).length + String(height).length;
      props.floatExclusion = { side, width, height };
    } else if (key === "level") {
      if (typeof value !== "number" || !Number.isInteger(value) || value < 1 || value > 6) {
        fail(path, "level must be an integer from 1 to 6");
      }
      units += 1;
      props[key] = value;
    } else if (key === "columnSpan" || key === "rowSpan") {
      if (typeof value !== "number" || !Number.isInteger(value) || value < 1 || value > 64) {
        fail(path, `${key} must be an integer from 1 to 64`);
      }
      units += 2;
      props[key] = value;
    } else if (key === "tableColumns") {
      if (!Array.isArray(value) || value.length < 1 || value.length > 256) {
        fail(path, "a table grid needs 1 to 256 columns");
      }
      const tracks: (number | string)[] = [];
      for (let index = 0; index < value.length; index++) {
        const track = own(value, index, path);
        if (typeof track === "number" && track >= 0.01 && track <= 10_000) {
          units += 10;
        } else if (
          typeof track === "string" &&
          /^\d+(?:\.\d+)?(?:pt|%)$/.test(track) &&
          Number.parseFloat(track) <= (track.endsWith("%") ? 100 : 100_000)
        ) {
          units += track.length;
        } else {
          fail(path, "a table column is a positive track weight, point length or percentage");
        }
        tracks.push(track);
      }
      props[key] = tracks;
    } else if (key === "headers") {
      if (!Array.isArray(value) || value.length < 1 || value.length > 64) {
        fail(path, "headers must list 1 to 64 distinct header names");
      }
      const names = new Set<string>();
      for (let index = 0; index < value.length; index++) {
        const name = own(value, index, path);
        if (typeof name !== "string" || !HEADER_NAME.test(name) || names.has(name)) {
          fail(path, "headers must list 1 to 64 distinct header names");
        }
        names.add(name);
        units += name.length;
      }
      props[key] = [...names];
    } else if (key === "conformance" && Array.isArray(value)) {
      if (value.length > 2) fail(path, "conformance lists at most 2 standards");
      const standards: string[] = [];
      for (let index = 0; index < value.length; index++) {
        const standard = own(value, index, path);
        if (typeof standard !== "string" || standard.length > 160) {
          fail(path, "conformance must be a standard or a list of them");
        }
        standards.push(standard);
        units += standard.length;
      }
      props[key] = standards;
    } else if (key === "verification") {
      if (!record(value)) fail(path, "verification must be an object");
      const verification: RecordValue = {};
      for (const name of Object.keys(value)) {
        const type = Object.hasOwn(VERIFICATION_KEYS, name) ? VERIFICATION_KEYS[name] : undefined;
        if (type === undefined) fail(path, `unknown verification property ${name.slice(0, 80)}`);
        const scalar = own(value, name, path);
        if (
          typeof scalar !== type ||
          (typeof scalar === "number" && !Number.isFinite(scalar)) ||
          (typeof scalar === "string" && scalar.length > 200)
        ) {
          fail(path, `verification ${name} must be a ${type}`);
        }
        verification[name] = scalar;
        units += name.length + String(scalar).length;
      }
      props[key] = verification;
    } else if (key === "errorCorrection" && typeof value === "number") {
      if (!Number.isInteger(value) || value < 0 || value > 8) {
        fail(path, "errorCorrection must be L, M, Q, H or an integer from 0 to 8");
      }
      units += 1;
      props[key] = value;
    } else if (key === "columns") {
      if (typeof value !== "number" || !Number.isInteger(value) || value < 1 || value > 30) {
        fail(path, "columns must be an integer from 1 to 30");
      }
      units += 2;
      props[key] = value;
    } else if (key === "value" && Array.isArray(value)) {
      const at = `${path}/1/value`;
      if (value.length !== 2 || own(value, 0, at) !== "field") fail(at, 'expected ["field","key"]');
      valueField = fieldName(own(value, 1, at), at);
      source.take(at, valueField.length);
      props.value = "";
    } else if (key === "src" && Array.isArray(value)) {
      const at = `${path}/1/src`;
      if (value.length !== 2 || own(value, 0, at) !== "field") fail(at, 'expected ["field","key"]');
      imageField = fieldName(own(value, 1, at), at);
      source.take(at, imageField.length);
      props.src = "";
    } else {
      if (typeof value !== "string" || value.length > MAX_UNITS)
        fail(path, `${key} must be a bounded string`);
      if (key === "size" && (value.length > 64 || !PAGE_SIZE.test(value))) fail(path, "unknown page size");
      if (key === "src" && !embeddedImage(value)) fail(path, "image src must be embedded base64");
      if (key === "value") barcodeValue(value, path);
      if (key === "tableHeaderId" && !HEADER_NAME.test(value)) fail(path, "invalid table header name");
      if (key === "headerScope" && !["row", "column", "both"].includes(value)) {
        fail(path, "headerScope must be row, column or both");
      }
      units += value.length;
      props[key] = value;
    }
    units += key.length;
  }
  if (kind === "image" && !Object.hasOwn(props, "src")) fail(path, "image needs a src");
  if (kind === "barcode" && !(Object.hasOwn(props, "format") && Object.hasOwn(props, "value"))) {
    fail(path, "barcode needs a format and a value");
  }
  return { props, units, imageField, valueField };
}

function barcodeValue(value: string, path: string): void {
  if (value.length === 0 || value.length > MAX_BARCODE_VALUE) {
    fail(path, "a barcode value is 1 to 4000 UTF-16 units");
  }
}

function textValue(value: string, output: Child[], budget: Budget, path: string): void {
  if (value.length > MAX_TEXT) fail(path, "one text child exceeds 100000 UTF-16 units");
  budget.take(path, value.length);
  output.push(value);
}

function compile(
  value: unknown,
  parent: Kind | undefined,
  path: string,
  depth: number,
  source: Budget,
): Emit {
  source.take(path);
  if (depth > MAX_DEPTH) fail(path, "template nesting exceeds 32 levels");
  if (typeof value === "string" && parent === "text") {
    if (value.length > MAX_TEXT) fail(path, "one text child exceeds 100000 UTF-16 units");
    source.charge(value.length, path);
    return (_row, output, budget) => textValue(value, output, budget, path);
  }
  if (!Array.isArray(value) || value.length === 0) fail(path, "expected a node or directive tuple");
  const tag = own(value, 0, path);
  if (tag === "each" || tag === "field") {
    if (value.length !== (tag === "each" ? 3 : 2)) fail(path, `invalid ${tag} tuple length`);
    const key = fieldName(own(value, 1, path), path);
    if (tag === "field") {
      if (parent !== "text") fail(path, "field belongs inside text");
      return (row, output, budget) => {
        const scalar = own(row, key, path);
        if (typeof scalar !== "string" && !(typeof scalar === "number" && Number.isFinite(scalar))) {
          fail(path, `field ${JSON.stringify(key)} must be a string or finite number`);
        }
        textValue(String(scalar), output, budget, path);
      };
    }
    if (!parent || parent === "image" || parent === "barcode") {
      fail(path, "each belongs inside a container or text");
    }
    const item = compile(own(value, 2, path), parent, `${path}/2`, depth + 1, source);
    return (row, output, budget) => {
      budget.take(path);
      const items = own(row, key, path);
      if (!Array.isArray(items)) fail(path, `field ${JSON.stringify(key)} must be an array`);
      if (items.length > budget.steps) fail(path, "work limit exceeded");
      for (let index = 0; index < items.length; index++) {
        const current = own(items, index, path);
        if (!record(current)) fail(path, `row ${index} of ${JSON.stringify(key)} must be an object`);
        item(current, output, budget);
      }
    };
  }
  if (typeof tag !== "string" || !Object.hasOwn(CHILDREN, tag)) fail(path, "unknown node or directive");
  const kind = tag as Kind;
  if (parent ? !CHILDREN[parent].includes(kind) : kind !== "document") fail(path, `unexpected ${kind} node`);
  const first = value.length > 1 ? own(value, 1, path) : undefined;
  const hasProps = record(first);
  const { props, units, imageField, valueField } = readProperties(kind, hasProps ? first : {}, path, source);
  source.charge(units, path);
  const children: Emit[] = [];
  for (let i = hasProps ? 2 : 1; i < value.length; i++) {
    children.push(compile(own(value, i, path), kind, `${path}/${i}`, depth + 1, source));
  }
  return (row, output, budget) => {
    budget.take(path, units);
    const properties = { ...props };
    if (imageField !== undefined) {
      const at = `${path}/1/src`;
      const image = own(row, imageField, at);
      if (typeof image !== "string") fail(at, "image field must contain an embedded PNG or JPEG string");
      budget.take(at, image.length);
      if (!embeddedImage(image)) fail(at, "image field must contain embedded PNG or JPEG base64");
      properties.src = image;
    }
    if (valueField !== undefined) {
      const at = `${path}/1/value`;
      const scalar = own(row, valueField, at);
      if (typeof scalar !== "string" && !(typeof scalar === "number" && Number.isFinite(scalar))) {
        fail(at, `field ${JSON.stringify(valueField)} must be a string or finite number`);
      }
      const value = String(scalar);
      budget.take(at, value.length);
      barcodeValue(value, at);
      properties.value = value;
    }
    if (record(props.style)) properties.style = { ...props.style };
    const node: ExpandedNode = { type: kind, properties, children: [] };
    for (const child of children) child(row, node.children, budget);
    if (kind === "document" && !node.children.length) fail(path, "document needs at least one page");
    output.push(node);
  };
}

/** Expand version 1 JSON using application-owned records. The result can be passed to renderLocal or generate. */
export function expandTemplate(template: unknown, data: unknown = {}): DocumentNode {
  if (!record(template) || Object.keys(template).length !== 2 || own(template, "v", "/") !== 1)
    fail("/", "expected exactly {v:1,root:[...]}");
  if (!record(data)) fail("/", "data must be a JSON object");
  const emit = compile(own(template, "root", "/"), undefined, "/root", 0, new Budget());
  const output: Child[] = [];
  emit(data, output, new Budget());
  // The root and every parent/child pair were checked when compiling the template.
  return output[0] as DocumentNode;
}
