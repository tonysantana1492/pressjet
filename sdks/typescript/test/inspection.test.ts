import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { inspectionPointer, type Inspection, type InspectionBox } from "../src/index.js";

const read = (path: string): unknown => JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));

/** Follows an RFC 6901 pointer whose segments are `children` and indices. */
function at(layout: unknown, pointer: string): unknown {
  return pointer
    .split("/")
    .slice(1)
    .reduce<unknown>((node, key) => (node as Record<string, unknown>)[key], layout);
}

describe("inspectionPointer", () => {
  it("spells the pointer of every box in the golden invoice report", () => {
    const inspection = read("../../../spec/fixtures/inspection/invoice.inspection.json") as Inspection;
    const layout = read("../../../spec/fixtures/invoice.document.json");
    const boxes: InspectionBox[] = inspection.pages.flatMap((page) => page.boxes);
    let checked = 0;
    while (boxes.length > 0) {
      const box = boxes.pop()!;
      const pointer = inspectionPointer(inspection, box.id);
      expect(pointer).toMatch(/^(\/children\/\d+)+$/);
      expect((at(layout, pointer) as { type: string }).type).toBe(box.kind);
      boxes.push(...(box.children ?? []));
      checked += 1;
    }
    expect(checked).toBeGreaterThan(10);
    expect(inspectionPointer(inspection, 0)).toBe("");
  });

  it("starts from a node's own pointer and refuses an id it cannot follow", () => {
    const inspection = {
      nodes: {
        "0": {},
        "1": { parent: 0, index: 2 },
        "4": { parent: 1, index: 0, line: 3, tag: "p" },
        "7": { pointer: "/children/0/children/5" },
        "8": { parent: 7, index: 1 },
        "9": { parent: 3, index: 0 },
        "10": { parent: 11, index: 0 },
        "11": { parent: 10, index: 0 },
      },
    } as unknown as Inspection;
    expect(inspectionPointer(inspection, 4)).toBe("/children/2/children/0");
    expect(inspectionPointer(inspection, 8)).toBe("/children/0/children/5/children/1");
    for (const id of [2, 9, 10]) {
      expect(() => inspectionPointer(inspection, id)).toThrow(RangeError);
    }
  });

  it("refuses a node below the document whose index is missing", () => {
    const inspection = {
      nodes: { "0": {}, "1": { parent: 0 }, "2": { parent: 1, index: 3 } },
    } as unknown as Inspection;
    expect(() => inspectionPointer(inspection, 1)).toThrow(RangeError);
    expect(() => inspectionPointer(inspection, 2)).toThrow(RangeError);
    expect(inspectionPointer(inspection, 0)).toBe("");
  });
});
