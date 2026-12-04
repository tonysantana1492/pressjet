import type { Inspection } from "./types.js";

/**
 * The JSON Pointer in the layout of node `id` of an inspection report: `""` for the document, then
 * `/children/{index}` for each level down the node's parents, as `inspection.nodes` links them.
 * Throws a `RangeError` when the report does not list the node or one of its parents.
 */
export function inspectionPointer(inspection: Inspection, id: number): string {
  const indices: number[] = [];
  let at = id;
  // A report's nesting is far shallower; the bound stops a report whose parents loop.
  for (let level = 0; level < 1000; level += 1) {
    const node = inspection.nodes[String(at)];
    if (node === undefined) break;
    if (node.pointer === undefined && node.parent !== undefined) {
      indices.push(node.index ?? 0);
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
