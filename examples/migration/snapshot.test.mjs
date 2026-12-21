import assert from "node:assert/strict";
import test from "node:test";
import { snapshot } from "./snapshot.mjs";

test("snapshot writes live controls to the clone and removes scripts", async () => {
  const changes = [];
  const originals = [
    { type: "text", value: "Final" },
    { type: "checkbox", checked: true },
    { type: "password", value: "private" },
    { selected: true },
    { value: "Notes" },
  ];
  const controls = ["input", "input", "input", "option", "textarea"].map(localName => ({
    localName,
    setAttribute: (...args) => changes.push(args),
    toggleAttribute: (...args) => changes.push(args),
    removeAttribute: name => changes.push(["remove", name]),
  }));
  const clone = {
    querySelectorAll: s => s === "script" ? [{remove() { changes.push(["script"]); }}] : controls,
    outerHTML: "<html></html>",
  };
  globalThis.document = {
    fonts: { ready: Promise.resolve() },
    querySelectorAll: () => originals,
    documentElement: { cloneNode: () => clone },
  };
  try {
    assert.equal(await snapshot({ evaluate: fn => fn() }), clone.outerHTML);
    assert.equal(controls[4].textContent, "Notes");
    assert.deepEqual(changes, [["value", "Final"], ["checked", true], ["remove", "value"], ["selected", true], ["script"]]);
  } finally {
    delete globalThis.document;
  }
});
