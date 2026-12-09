import { test } from "node:test";
import assert from "node:assert/strict";
import { parseLocation, toSearch, createDrafts } from "../../../web/assets/playground/state.js";

const catalog = {
  html: [{ id: "invoice" }, { id: "quarterly-report" }, { id: "field-guide" }],
  json: [{ id: "shipping-label" }, { id: "sales-dashboard" }],
};

test("legacy paged-media link opens the HTML field guide", () => {
  assert.deepEqual(parseLocation("?example=paged-media", catalog), { mode: "html", exampleId: "field-guide" });
});

test("legacy invoice HTML link opens the HTML invoice", () => {
  assert.deepEqual(parseLocation("?example=invoice&input=html", catalog), { mode: "html", exampleId: "invoice" });
});

test("legacy JSON-only samples open the first JSON example", () => {
  for (const old of ["dispatch-slip", "project-brief", "meeting-agenda", "invoice"]) {
    assert.deepEqual(parseLocation("?example=" + old, catalog), { mode: "json", exampleId: "shipping-label" });
  }
});

test("unknown example falls back to the first one of the mode", () => {
  assert.deepEqual(parseLocation("?mode=json&example=nope", catalog), { mode: "json", exampleId: "shipping-label" });
  assert.deepEqual(parseLocation("?mode=weird", catalog), { mode: "html", exampleId: "invoice" });
});

test("empty search opens the first HTML example", () => {
  assert.deepEqual(parseLocation("", catalog), { mode: "html", exampleId: "invoice" });
});

test("known mode and example round-trip", () => {
  const state = { mode: "json", exampleId: "sales-dashboard" };
  assert.equal(toSearch(state), "?mode=json&example=sales-dashboard");
  assert.deepEqual(parseLocation(toSearch(state), catalog), state);
});

function memoryStorage() {
  const map = new Map();
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, String(v)),
    removeItem: (k) => map.delete(k),
    key: (i) => [...map.keys()][i] ?? null,
    get length() { return map.size; },
  };
}

test("drafts are stored per mode, example and file", () => {
  const drafts = createDrafts(memoryStorage());
  drafts.set("json", "shipping-label", "data", "{}");
  drafts.set("json", "shipping-label", "template", "[]");
  drafts.set("json", "sales-dashboard", "data", "{1}");
  assert.equal(drafts.get("json", "shipping-label", "data"), "{}");
  assert.equal(drafts.get("html", "shipping-label", "data"), undefined);
  drafts.clear("json", "shipping-label");
  assert.equal(drafts.get("json", "shipping-label", "data"), undefined);
  assert.equal(drafts.get("json", "shipping-label", "template"), undefined);
  assert.equal(drafts.get("json", "sales-dashboard", "data"), "{1}");
});

test("drafts never throw when storage throws or is missing", () => {
  const broken = new Proxy({}, { get() { throw new Error("SecurityError"); } });
  for (const storage of [broken, undefined, null]) {
    const drafts = createDrafts(storage);
    assert.equal(drafts.get("html", "invoice", "html"), undefined);
    assert.doesNotThrow(() => drafts.set("html", "invoice", "html", "x"));
    assert.doesNotThrow(() => drafts.clear("html", "invoice"));
    assert.equal(drafts.has("html", "invoice"), false);
  }
});

test("has() reports whether an example was edited", () => {
  const drafts = createDrafts(memoryStorage());
  assert.equal(drafts.has("html", "invoice"), false);
  drafts.set("html", "invoice", "html", "<p>");
  assert.equal(drafts.has("html", "invoice"), true);
});
