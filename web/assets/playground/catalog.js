// The playground's examples: an index of HTML documents and JSON templates, loaded on demand.
// JSON data keeps images as "asset:<file>" so the editor stays readable; they become data URLs
// only for the render.

export async function loadCatalog(base, fetchFn = (url) => fetch(url)) {
  const response = await fetchFn(new URL("examples/index.json", base));
  if (!response.ok) throw Error("Could not load the playground examples.");
  const catalog = await response.json();
  catalog.base = base;
  catalog.fetch = fetchFn;
  return catalog;
}

const cache = new Map();
async function text(catalog, path) {
  const url = new URL("examples/" + path, catalog.base).href;
  if (!cache.has(url)) {
    cache.set(url, catalog.fetch(url).then((response) => {
      if (!response.ok) throw Error("Could not load " + path);
      return response.text();
    }));
  }
  try {
    return await cache.get(url);
  } catch (error) {
    cache.delete(url);
    throw error;
  }
}

export function findExample(catalog, mode, id) {
  return catalog[mode]?.find((item) => item.id === id);
}

export async function loadExample(catalog, mode, id) {
  const item = findExample(catalog, mode, id);
  if (!item) throw Error("Unknown example " + id);
  if (mode === "html") return { html: await text(catalog, "html/" + item.file) };
  const [template, data] = await Promise.all([
    text(catalog, `json/${item.dir}/template.json`),
    text(catalog, `json/${item.dir}/data.json`),
  ]);
  return { template: formatJson(JSON.parse(template)), data: formatJson(JSON.parse(data)) };
}

export function assetFetcher(catalog) {
  return async (name) => {
    const response = await catalog.fetch(new URL("examples/assets/" + name, catalog.base).href);
    if (!response.ok) throw Error(`The asset "${name}" is not in the playground.`);
    return new Uint8Array(await response.arrayBuffer());
  };
}

const MIME = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg" };
const ASSET = /^asset:([A-Za-z0-9_-][A-Za-z0-9_.-]*)$/;

function base64(bytes) {
  let binary = "";
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

// Replace every "asset:<file>" string (at any depth) with a data URL. The input is not changed.
export async function resolveAssets(value, fetchAsset) {
  const pending = new Map();
  const load = (name) => {
    if (name.includes("..")) throw Error(`Asset names cannot contain "..": ${name}`);
    const mime = MIME[name.split(".").pop().toLowerCase()];
    if (!mime) throw Error(`Use a PNG or JPEG asset: ${name}`);
    if (!pending.has(name)) pending.set(name, fetchAsset(name).then((bytes) => `data:${mime};base64,${base64(bytes)}`));
    return pending.get(name);
  };
  const walk = async (node) => {
    if (typeof node === "string") {
      if (!node.startsWith("asset:")) return node;
      const match = ASSET.exec(node);
      if (!match) throw Error(`Asset names cannot contain folders: ${node.slice(6)}`);
      return load(match[1]);
    }
    if (Array.isArray(node)) return Promise.all(node.map(walk));
    if (node && typeof node === "object") {
      const entries = await Promise.all(Object.entries(node).map(async ([key, child]) => [key, await walk(child)]));
      return Object.fromEntries(entries);
    }
    return node;
  };
  return walk(value);
}

// Pretty JSON that keeps short arrays and objects on one line, so templates stay readable.
export function formatJson(value, indent = "", width = 96) {
  const flat = JSON.stringify(value);
  if (flat === undefined) return "null";
  if (typeof value !== "object" || value === null || indent.length + flat.length <= width) return flat;
  const inner = indent + "  ";
  if (Array.isArray(value)) {
    if (value.length === 0) return "[]";
    // Keep a template node's tag and properties on the first line: ["text", {...}, ...].
    let head = [];
    let rest = value;
    if (typeof value[0] === "string") {
      head = [JSON.stringify(value[0])];
      rest = value.slice(1);
      if (rest.length && rest[0] && typeof rest[0] === "object" && !Array.isArray(rest[0])) {
        const props = JSON.stringify(rest[0]);
        if (indent.length + head[0].length + props.length + 4 <= width) {
          head.push(props);
          rest = rest.slice(1);
        }
      }
    }
    const lines = rest.map((item) => inner + formatJson(item, inner, width));
    if (!lines.length) return "[" + head.join(", ") + "]";
    return "[" + head.map((h) => h + ",").join(" ") + (head.length ? "\n" : "\n") + lines.join(",\n") + "\n" + indent + "]";
  }
  const entries = Object.entries(value);
  if (entries.length === 0) return "{}";
  const lines = entries.map(([key, child]) => {
    const prefix = inner + JSON.stringify(key) + ": ";
    return prefix + formatJson(child, inner, width);
  });
  return "{\n" + lines.join(",\n") + "\n" + indent + "}";
}
