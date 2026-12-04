import type { Inspection } from "./types.js";

/**
 * The JSON Pointer in the layout of node `id` of an inspection report: `""` for the document, then
 * `/children/{index}` for each level down the node's parents, as `inspection.nodes` links them.
 * Throws a `RangeError` when the report does not list the node, one of its parents, or the index of
 * a node below the document.
 */
export function inspectionPointer(inspection: Inspection, id: number): string {
  const indices: number[] = [];
  let at = id;
  // A report's nesting is far shallower; the bound stops a report whose parents loop.
  for (let level = 0; level < 1000; level += 1) {
    const node = inspection.nodes[String(at)];
    if (node === undefined) break;
    if (node.pointer === undefined && node.parent !== undefined) {
      if (node.index === undefined) {
        throw new RangeError(`The inspection does not list the index of node ${at}`);
      }
      indices.push(node.index);
      at = node.parent;
      continue;
    }
    return (
      (node.pointer ?? "") +
      indices
        .reverse()
        .map((index) => `/children/${index}`)
        .join("")
    );
  }
  throw new RangeError(`The inspection does not list node ${id} and its parents`);
}
