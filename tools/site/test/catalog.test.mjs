import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolveAssets, loadCatalog, loadExample } from "../../../web/assets/playground/catalog.js";

const fakeFetch = async (name) => new Uint8Array([name.length, 1, 2]);

test("asset references are replaced at any depth with data URLs by extension", async () => {
  const data = {
    logo: "asset:logo.png",
    items: [{ photo: "asset:hall.jpg", label: "asset" }, "asset:b.jpeg"],
    note: "not an asset:logo.png",
    count: 3,
  };
  const out = await resolveAssets(data, fakeFetch);
  assert.match(out.logo, /^data:image\/png;base64,/);
  assert.match(out.items[0].photo, /^data:image\/jpeg;base64,/);
  assert.match(out.items[1], /^data:image\/jpeg;base64,/);
  assert.equal(out.items[0].label, "asset");
  assert.equal(out.note, "not an asset:logo.png");
  assert.equal(out.count, 3);
  assert.equal(data.logo, "asset:logo.png", "input is not mutated");
});

test("each asset is fetched once", async () => {
  let calls = 0;
  await resolveAssets(["asset:a.png", "asset:a.png", { x: "asset:a.png" }], async () => (calls++, new Uint8Array([1])));
  assert.equal(calls, 1);
});

test("asset names with paths are refused", async () => {
  for (const bad of ["asset:../x.png", "asset:a/b.png", "asset:x.gif"]) {
    await assert.rejects(resolveAssets({ bad }, fakeFetch), /asset/i);
  }
});

const webRoot = new URL("../../../web/assets/playground/", import.meta.url);
const fileFetch = async (url) => new Response(await readFile(new URL(url)));

test("every catalog example loads from disk", async () => {
  const catalog = await loadCatalog(webRoot, fileFetch);
  assert.ok(catalog.html.length >= 7, "seven HTML examples");
  assert.ok(catalog.json.length >= 5, "at least five JSON examples");
  for (const item of [...catalog.html, ...catalog.json]) {
    assert.ok(item.title && item.tests, item.id + " has a title and a tests line");
  }
  for (const item of catalog.html) {
    const { html } = await loadExample(catalog, "html", item.id);
    assert.match(html, /<html|<style/i, item.id);
  }
  for (const item of catalog.json) {
    const { template, data } = await loadExample(catalog, "json", item.id);
    assert.doesNotThrow(() => JSON.parse(template), item.id);
    assert.doesNotThrow(() => JSON.parse(data), item.id);
    assert.ok(template.includes("\n  "), item.id + " template is pretty-printed");
  }
});
