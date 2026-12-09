// Playground state that lives outside the page: the URL says which example is open,
// localStorage keeps the visitor's edits per example. No DOM here, so Node can test it.

export const MODES = ["html", "json"];

// Links to the previous playground keep working.
const LEGACY = {
  "paged-media": { mode: "html", exampleId: "field-guide" },
};
const LEGACY_JSON = new Set(["dispatch-slip", "project-brief", "meeting-agenda", "invoice"]);

export function parseLocation(search, catalog) {
  const params = new URLSearchParams(search);
  const wanted = params.get("example");
  if (!params.has("mode") && wanted) {
    if (LEGACY[wanted]) return fallback(catalog, LEGACY[wanted].mode, LEGACY[wanted].exampleId);
    if (wanted === "invoice" && params.get("input") === "html") return fallback(catalog, "html", "invoice");
    if (LEGACY_JSON.has(wanted)) return fallback(catalog, "json");
  }
  const mode = MODES.includes(params.get("mode")) ? params.get("mode") : "html";
  return fallback(catalog, mode, wanted);
}

function fallback(catalog, mode, exampleId) {
  const list = catalog[mode] ?? [];
  const found = list.find((item) => item.id === exampleId);
  return { mode, exampleId: (found ?? list[0])?.id };
}

export function toSearch({ mode, exampleId }) {
  return "?" + new URLSearchParams({ mode, example: exampleId }).toString();
}

const PREFIX = "pj-playground:v1:";
const draftKey = (mode, id, file) => `${PREFIX}${mode}:${id}:${file}`;

// Storage can be missing or throw (private windows, blocked site data): drafts are a convenience.
export function createDrafts(storage) {
  const attempt = (fn, otherwise) => {
    try {
      return storage ? fn() : otherwise;
    } catch {
      return otherwise;
    }
  };
  const keysOf = (mode, id) => attempt(() => {
    const prefix = draftKey(mode, id, "");
    const keys = [];
    for (let i = 0; i < storage.length; i++) {
      const key = storage.key(i);
      if (key?.startsWith(prefix)) keys.push(key);
    }
    return keys;
  }, []);
  return {
    get: (mode, id, file) => attempt(() => storage.getItem(draftKey(mode, id, file)) ?? undefined, undefined),
    set: (mode, id, file, text) => attempt(() => storage.setItem(draftKey(mode, id, file), text)),
    has: (mode, id) => keysOf(mode, id).length > 0,
    clear: (mode, id) => {
      for (const key of keysOf(mode, id)) attempt(() => storage.removeItem(key));
    },
  };
}
