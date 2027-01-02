/** Deterministic expansion of a compact JSON template into the native Pressjet document. */
import type { DocumentNode, PressjetNode, Style } from "./types.js";

// Tables and SVG artwork are not part of the template grammar: write tables as views, or build
// the native node. A chart is, and its categories and each series' values can be bound to fields.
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
const BLOCKS: Kind[] = ["view", "text", "image", "barcode", "chart"];
const CHILDREN: Record<Kind, readonly Kind[]> = {
  document: ["page"],
  page: BLOCKS,
  view: BLOCKS,
  text: ["text", "image"],
  image: [],
  barcode: [],
  chart: [],
};
const BOX_KEYS = [
  "style",
  "wrap",
  "break",
  "breakSide",
  "fixed",
  "hideOnFirstPage",
  "keepWithNext",
  "role",
  "alt",
  "id",
];
const TAGGED_BLOCK_KEYS = [
  "namedStrings",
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
    "shrinkToFit",
    "lineMetrics",
    "splitMinHeight",
    "splitFlexMargins",
    "evenColumnShare",
    "pagination",
  ],
  page: ["size", "style", "pageReset", "pageGeometry"],
  view: [
    ...BOX_KEYS,
    ...TAGGED_BLOCK_KEYS,
    "tableColumns",
    "pageMask",
    "runningName",
    "runningContent",
    "runningAlign",
    "footnoteArea",
    "endnoteArea",
    "pageMargin",
    "sharedColumns",
    "sharedColumn",
    "columnWidth",
    "columnShare",
    "resizeGrip",
    "autoTableColumns",
    "continueText",
    "repeatAtFoot",
    "columns",
  ],
  text: [
    ...BOX_KEYS,
    ...TAGGED_BLOCK_KEYS,
    "resizeGrip",
    "inlineMiddle",
    "pageNumberText",
    "href",
    "floatExclusion",
    "marginContent",
    "pageTarget",
    "textTarget",
    "targetStyle",
    "leader",
    "footnoteCall",
    "footnoteBlock",
    "endnoteReference",
    "firstLine",
    "sharedColumn",
    "columnWidth",
    "columnShare",
  ],
  image: [...BOX_KEYS, "src", "inlineBaseline", "inlineMiddle", "pixelSize", "href"],
  barcode: [...BOX_KEYS, "format", "value", "errorCorrection", "columns"],
  chart: [
    "kind",
    "alt",
    "categories",
    "series",
    "points",
    "stacked",
    "horizontal",
    "legend",
    "valueLabels",
    "grid",
    "dataTable",
    "axis",
    "style",
    "keepWithNext",
    "break",
    "id",
  ],
};
const MAX_LABEL = 200;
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
  "shrinkToFit",
  "splitMinHeight",
  "splitFlexMargins",
  "evenColumnShare",
  "resizeGrip",
  "inlineMiddle",
  "pageMargin",
  "sharedColumns",
  "autoTableColumns",
  "continueText",
  "repeatAtFoot",
  "footnoteArea",
  "endnoteArea",
  "footnoteBlock",
  "endnoteReference",
  "fixed",
  "hideOnFirstPage",
  "wrap",
  "break",
  "keepTogether",
  "keepWithNext",
  "inlineBaseline",
  "pixelSize",
  "stacked",
  "horizontal",
  "valueLabels",
  "grid",
  "dataTable",
]);
// The page size pattern of `spec/document.schema.json`.
const PAGE_SIZE =
  /^\s*((LETTER|A4|LEGAL|A5)(\s+(landscape|portrait))?|[0-9.]+(pt|px|in|cm|mm)?\s+[0-9.]+(pt|px|in|cm|mm)?)\s*$/;
// A grid's tracks: `gridTemplateColumns` or `gridTemplateRows`, up to 256 short track sizes.
const gridTracks = (name: string, value: unknown): boolean =>
  (name === "gridTemplateColumns" || name === "gridTemplateRows") &&
  Array.isArray(value) &&
  value.length <= 256 &&
  value.every((track) => typeof track === "string" && track.length <= 160);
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
  "tabSize",
  "letterSpacing",
  "lineHeight",
  "textAlign",
  "textAlignLast",
  "verticalAlign",
  "textDirection",
  "textWrap",
  "hyphens",
  "wordSpacing",
  "baselineShift",
  "wordBreak",
  "textIndent",
  "whiteSpace",
  "overflowWrap",
  "visibility",
  "gridTemplateColumns",
  "gridTemplateRows",
  "gridAutoColumns",
  "gridAutoRows",
  "gridAutoFlow",
  "gridColumn",
  "gridRow",
  "aspectRatio",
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
  "float",
  "clear",
  "zIndex",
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

// A chart's categories or one series' values, taken from a field of the record when expanding.
type ChartBinding = {
  path: string;
  field: string;
  // "categories", or the list ("series" or "points") and the index of the series whose values it fills.
  slot: "categories" | { list: "series" | "points"; index: number };
};

function fieldTuple(value: unknown, path: string): string | undefined {
  if (!Array.isArray(value) || value.length !== 2 || own(value, 0, path) !== "field") return undefined;
  return fieldName(own(value, 1, path), path);
}

function label(value: unknown): value is string {
  return typeof value === "string" && value.length <= MAX_LABEL;
}

function chartNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

// Validate the literal parts of a chart's categories, series, points or axis, and find its field
// bindings. Returns the property to keep and its size in units.
function readChartProperty(
  key: "categories" | "series" | "points" | "axis",
  value: unknown,
  path: string,
  source: Budget,
  bindings: ChartBinding[],
): { kept: unknown; units: number } {
  const bad = (reason: string): never => fail(path, `invalid ${key} property: ${reason}`);
  const bind = (field: string, slot: ChartBinding["slot"], place: string): void => {
    const at = `${path}/1/${place}`;
    source.take(at, field.length);
    bindings.push({ path: at, field, slot });
  };
  let units = 0;
  if (key === "categories") {
    const field = fieldTuple(value, `${path}/1/categories`);
    if (field !== undefined) {
      bind(field, "categories", "categories");
      return { kept: [], units };
    }
    if (!Array.isArray(value)) return bad("expected an array");
    const names: string[] = [];
    for (let index = 0; index < value.length; index++) {
      const name = own(value, index, path);
      if (!label(name)) return bad("categories are short strings");
      units += name.length;
      names.push(name);
    }
    return { kept: names, units };
  }
  if (key === "axis") {
    if (!record(value)) return bad("expected an object");
    const axis: RecordValue = {};
    for (const name of Object.keys(value)) {
      const entry = own(value, name, path);
      if (name === "minimum" || name === "maximum") {
        if (!chartNumber(entry)) return bad("a limit is a number");
        units += String(entry).length;
      } else if (name === "title") {
        if (!label(entry)) return bad("a title is a short string");
        units += entry.length;
      } else {
        return bad("unknown axis property");
      }
      units += name.length;
      axis[name] = entry;
    }
    return { kept: axis, units };
  }
  if (!Array.isArray(value)) return bad("expected an array");
  const list: RecordValue[] = [];
  for (let index = 0; index < value.length; index++) {
    const item = own(value, index, path);
    if (!record(item)) return bad("expected objects");
    const kept: RecordValue = {};
    for (const name of Object.keys(item)) {
      const entry = own(item, name, path);
      if (name === "name") {
        if (!label(entry)) return bad("a name is a short string");
        units += entry.length;
      } else if (name === "color") {
        if (typeof entry !== "string" || entry.length > 160) return bad("a color is a string");
        units += entry.length;
      } else if (name === "values") {
        const field = fieldTuple(entry, `${path}/1/${key}/${index}/values`);
        if (field !== undefined) {
          bind(field, { list: key, index }, `${key}/${index}/values`);
          kept[name] = [];
          units += name.length;
          continue;
        }
        if (!Array.isArray(entry)) return bad("values are an array");
        const values: unknown[] = [];
        for (let at = 0; at < entry.length; at++) {
          const number = own(entry, at, path);
          if (key === "series") {
            if (!chartNumber(number)) return bad("values are numbers");
            units += String(number).length;
            values.push(number);
          } else {
            const pair = Array.isArray(number) && number.length === 2 ? number : undefined;
            const x = pair && own(pair, 0, path);
            const y = pair && own(pair, 1, path);
            if (!chartNumber(x) || !chartNumber(y)) return bad("points are [x, y] numbers");
            units += String(x).length + String(y).length;
            values.push([x, y]);
          }
        }
        kept[name] = values;
        units += name.length;
        continue;
      } else {
        return bad("unknown series property");
      }
      units += name.length;
      kept[name] = entry;
    }
    list.push(kept);
  }
  return { kept: list, units };
}

function boundNumbers(value: unknown, list: "series" | "points", field: string, path: string): unknown[] {
  const shown = JSON.stringify(field);
  if (!Array.isArray(value)) fail(path, `field ${shown} must be an array of numbers`);
  const values: unknown[] = [];
  for (let index = 0; index < value.length; index++) {
    const entry = own(value, index, path);
    if (list === "series") {
      if (!chartNumber(entry)) fail(path, `field ${shown} item ${index} must be a number`);
      values.push(entry);
    } else {
      const x = Array.isArray(entry) && entry.length === 2 ? own(entry, 0, path) : undefined;
      const y = Array.isArray(entry) && entry.length === 2 ? own(entry, 1, path) : undefined;
      if (!chartNumber(x) || !chartNumber(y)) fail(path, `field ${shown} item ${index} must be [x, y]`);
      values.push([x, y]);
    }
  }
  return values;
}

const PAGED_STYLES = [
  "decimal",
  "decimal-leading-zero",
  "lower-roman",
  "upper-roman",
  "lower-alpha",
  "upper-alpha",
  "lower-latin",
  "upper-latin",
];
const PAGED_SELECTIONS = ["first", "start", "last", "first-except"];
const PAGED_ARRAYS = new Set(["pageGeometry", "namedStrings", "runningContent", "marginContent"]);
const inRange = (value: unknown, min: number, max: number): value is number =>
  typeof value === "number" && value >= min && value <= max;
const boundedString = (value: unknown, min: number, max: number): value is string =>
  typeof value === "string" && value.length >= min && value.length <= max;

function pagedArray(key: string, value: unknown, path: string): unknown[] {
  // Copy only bounded JSON values. The engine checks whether they fit their layout context.
  const invalid = (): never => fail(path, `invalid ${key}`);
  const items = (array: unknown, min: number, max: number): unknown[] => {
    if (!Array.isArray(array) || array.length < min || array.length > max) return invalid();
    return Array.from({ length: array.length }, (_, index) => own(array, index, path));
  };
  if (key === "runningContent") {
    const [name, select] = items(value, 2, 2);
    if (!boundedString(name, 1, 256) || typeof select !== "string" || !PAGED_SELECTIONS.includes(select)) {
      return invalid();
    }
    return [name, select];
  }
  if (key === "namedStrings") {
    return items(value, 0, 16).map((entry) => {
      const [name, text] = items(entry, 2, 2);
      if (!boundedString(name, 1, 256) || !boundedString(text, 0, 4096)) return invalid();
      return [name, text];
    });
  }
  if (key === "marginContent") {
    return items(value, 1, 32).map((entry) => {
      if (boundedString(entry, 0, 4096)) return entry;
      if (!record(entry)) return invalid();
      const names = Object.keys(entry);
      if (names.length === 2 && Object.hasOwn(entry, "string") && Object.hasOwn(entry, "select")) {
        const name = own(entry, "string", path);
        const select = own(entry, "select", path);
        if (boundedString(name, 1, 256) && typeof select === "string" && PAGED_SELECTIONS.includes(select)) {
          return { string: name, select };
        }
      }
      if (!Object.hasOwn(entry, "counter") || names.length > 2) return invalid();
      const counter = own(entry, "counter", path);
      if (counter !== "page" && counter !== "pages") return invalid();
      if (names.length === 1) return { counter };
      if (!Object.hasOwn(entry, "style")) return invalid();
      const style = own(entry, "style", path);
      if (typeof style === "string" && PAGED_STYLES.includes(style)) return { counter, style };
      return invalid();
    });
  }
  return items(value, 0, 8).map((entry) => {
    if (!record(entry) || Object.keys(entry).length !== 4) return invalid();
    const mask = own(entry, "mask", path);
    const width = own(entry, "width", path);
    const height = own(entry, "height", path);
    const padding = items(own(entry, "padding", path), 4, 4);
    if (
      !inRange(mask, 1, 32767) ||
      !Number.isInteger(mask) ||
      !inRange(width, 1, 14400) ||
      !inRange(height, 1, 14400) ||
      !padding.every((side) => inRange(side, 0, 14400))
    ) {
      return invalid();
    }
    return { mask, width, height, padding };
  });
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
  bindings: ChartBinding[];
} {
  const props: RecordValue = {};
  const bindings: ChartBinding[] = [];
  let units = 0;
  let imageField: string | undefined;
  let valueField: string | undefined;
  for (const key of Object.keys(input)) {
    if (!PROPERTIES[kind].includes(key)) fail(path, `unknown ${kind} property ${key.slice(0, 80)}`);
    const value = own(input, key, path);
    if (key === "style" || key === "firstLine") {
      if (!record(value)) fail(path, `${key} must be an object`);
      const style: RecordValue = {};
      for (const name of Object.keys(value)) {
        if (!STYLE_KEYS.has(name)) fail(path, `unknown style property ${name.slice(0, 80)}`);
        const scalar = own(value, name, path);
        if (
          !(typeof scalar === "number" && Number.isFinite(scalar) && Math.abs(scalar) <= 100_000) &&
          !(typeof scalar === "string" && scalar.length <= 160) &&
          !gridTracks(name, scalar)
        ) {
          fail(path, `invalid style value for ${name}`);
        }
        style[name] = scalar;
        units += name.length + String(scalar).length;
      }
      props[key] = style;
    } else if (key === "columnWidth" || key === "columnShare") {
      const maximum = key === "columnShare" ? 100 : 100_000;
      if (typeof value !== "number" || !(value > 0) || value > maximum) fail(path, `invalid ${key}`);
      props[key] = value;
      units += String(value).length;
    } else if (key === "sharedColumn") {
      if (!inRange(value, 0, 255) || !Number.isInteger(value)) fail(path, "invalid sharedColumn");
      props[key] = value;
      units += String(value).length;
    } else if (
      kind === "chart" &&
      (key === "categories" || key === "series" || key === "points" || key === "axis")
    ) {
      const chart = readChartProperty(key, value, path, source, bindings);
      props[key] = chart.kept;
      units += chart.units;
    } else if (key === "break" && value === "page") {
      units += 4;
      props[key] = value;
    } else if (BOOLEAN_KEYS.has(key)) {
      if (typeof value !== "boolean") fail(path, `${key} must be a boolean`);
      props[key] = value;
    } else if (PAGED_ARRAYS.has(key)) {
      const checked = pagedArray(key, value, path);
      props[key] = checked;
      units += JSON.stringify(checked).length;
    } else if (key === "pageReset" || key === "pageMask") {
      const [min, max] = key === "pageReset" ? [0, 1_000_000] : [1, 32_767];
      if (!inRange(value, min, max) || !Number.isInteger(value)) fail(path, `invalid ${key}`);
      props[key] = value;
      units += String(value).length;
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
    } else if (key === "columnSpan" && value === "all") {
      units += 3;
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
    } else if (key === "columns" && record(value)) {
      const columns: RecordValue = {};
      const names = Object.keys(value);
      if (names.length > 5) fail(path, "invalid columns");
      for (const name of names) {
        const scalar = own(value, name, path);
        const number =
          ["count", "width", "gap"].includes(name) && typeof scalar === "number" && Number.isFinite(scalar);
        const word = ["rule", "fill"].includes(name) && typeof scalar === "string" && scalar.length <= 160;
        if (!number && !word) fail(path, "invalid columns");
        columns[name] = scalar;
        units += name.length + String(scalar).length;
      }
      props[key] = columns;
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
      if ((key === "pageTarget" || key === "textTarget") && !HEADER_NAME.test(value)) {
        fail(path, `invalid ${key}`);
      }
      if (key === "breakSide" && value !== "left" && value !== "right") fail(path, "invalid breakSide");
      if (key === "pagination" && value !== "smart" && value !== "chromium") {
        fail(path, "pagination must be smart or chromium");
      }
      if (key === "lineMetrics" && value !== "font" && value !== "pixel") {
        fail(path, "lineMetrics must be font or pixel");
      }
      if (key === "runningAlign" && !["left", "right", "center", "justify"].includes(value)) {
        fail(path, "invalid runningAlign");
      }
      if (key === "runningName" && !boundedString(value, 1, 256)) fail(path, "invalid runningName");
      if (key === "targetStyle" && !PAGED_STYLES.includes(value)) fail(path, "invalid targetStyle");
      if (key === "leader" && (value.length !== 1 || !/^[ -~]$/.test(value))) fail(path, "invalid leader");
      if (key === "footnoteCall" && (!value.trim() || value.length > 256)) fail(path, "invalid footnoteCall");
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
  if (kind === "chart" && !Object.hasOwn(props, "kind")) fail(path, "chart needs a kind");
  return { props, units, imageField, valueField, bindings };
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
    if (!parent || parent === "image" || parent === "barcode" || parent === "chart") {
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
  const { props, units, imageField, valueField, bindings } = readProperties(
    kind,
    hasProps ? first : {},
    path,
    source,
  );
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
    for (const { path: at, field, slot } of bindings) {
      budget.take(at);
      const value = own(row, field, at);
      if (slot === "categories") {
        if (!Array.isArray(value)) fail(at, `field ${JSON.stringify(field)} must be an array of strings`);
        const names: string[] = [];
        for (let index = 0; index < value.length; index++) {
          const name = own(value, index, at);
          // The same bound as a literal category.
          if (typeof name !== "string" || name.length > MAX_LABEL) {
            fail(at, `field ${JSON.stringify(field)} item ${index} must be a short string`);
          }
          budget.charge(name.length, at);
          names.push(name);
        }
        properties.categories = names;
      } else {
        const values = boundNumbers(value, slot.list, field, at);
        for (const entry of values) {
          budget.charge(String(entry instanceof Array ? entry.join() : entry).length, at);
        }
        const series = (properties[slot.list] as RecordValue[]).map((item) => ({ ...item }));
        series[slot.index]!.values = values;
        properties[slot.list] = series;
      }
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
