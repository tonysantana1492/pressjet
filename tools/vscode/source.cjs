const { createHash } = require("node:crypto");
const { findNodeAtLocation, parseTree } = require("jsonc-parser");

function fragmentRange(text, source, pointer) {
  const hash = createHash("sha256").update(text, "utf8").digest("hex");
  if (hash !== source.sha256) throw new Error("Save the source and wait for the preview to refresh");
  const path = (source.pointerPrefix + pointer).slice(1).split("/").map((segment) => {
    if (/^(0|[1-9][0-9]*)$/.test(segment)) return Number(segment);
    return segment.replace(/~1/g, "/").replace(/~0/g, "~");
  });
  const errors = [];
  const tree = parseTree(text, errors, { disallowComments: true });
  const node = errors.length || !tree ? undefined : findNodeAtLocation(tree, path);
  return node && { start: node.offset, end: node.offset + node.length };
}

module.exports = { fragmentRange };
