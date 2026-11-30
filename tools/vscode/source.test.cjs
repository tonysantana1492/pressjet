const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { test } = require("node:test");
const { fragmentRange } = require("./source.cjs");

test("locates the correct anonymous node after emoji and CRLF", () => {
  const node = '{"type":"text","children":["Repeated"]}';
  const layout = '{\r\n"properties":{"title":"😀"},\r\n"children":[' + node + ',' + node + ']}';
  for (const pointerPrefix of ["", "/layout"]) {
    const text = pointerPrefix ? '{"version":1,"layout":' + layout + '}' : layout;
    const source = { pointerPrefix, sha256: createHash("sha256").update(text).digest("hex") };
    const first = fragmentRange(text, source, "/children/0");
    const second = fragmentRange(text, source, "/children/1");
    assert.deepEqual(first, { start: text.indexOf(node), end: text.indexOf(node) + node.length });
    assert.deepEqual(second, { start: text.lastIndexOf(node), end: text.lastIndexOf(node) + node.length });
    assert.equal(fragmentRange(text, source, "/children/2"), undefined);
    assert.throws(() => fragmentRange(text + "\n", source, "/children/0"), /refresh/);
  }
});
