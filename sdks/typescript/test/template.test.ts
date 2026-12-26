import { readFileSync } from "node:fs";
import { barcode, document, image, page as nativePage, text, view, type PressjetNode } from "pressjet";
import { renderLocal } from "pressjet/local";
import { expandTemplate } from "pressjet/template";
import { describe, expect, it } from "vitest";
import { INVOICE_PNG, INVOICE_PNG_BASE64, readFixtureJson } from "./fixtures.js";
import { buildInvoice } from "./invoice.js";

const page = (...children: unknown[]) => ({ v: 1, root: ["document", ["page", ...children]] });
const repeated = (child: unknown) => page(["each", "rows", child]);
const field = (key: string) => ["field", key];

describe("document templates", () => {
  it("expands every node and property of the native conformance invoice", () => {
    function compact(node: PressjetNode | string): unknown {
      if (typeof node === "string") return node;
      return [node.type, node.properties, ...node.children.map(compact)];
    }
    expect(expandTemplate({ v: 1, root: compact(buildInvoice()) })).toStrictEqual(
      readFixtureJson("invoice.document.json"),
    );
  });

  it("keeps the native grouping flag on views and text in builders and templates", () => {
    const properties = { keepTogether: true };
    expect(view(properties).properties).toEqual(properties);
    expect(expandTemplate(page(["view", properties]))).toEqual(
      document({}, nativePage({}, view(properties))),
    );
    expect(expandTemplate(page(["text", properties, "x"]))).toEqual(
      document({}, nativePage({}, text(properties, "x"))),
    );
    expect(() => expandTemplate(page(["view", { keepTogether: "yes" }]))).toThrow();
  });

  it("expands the lease fixture, which uses the structure and conformance properties", () => {
    function compact(node: unknown): unknown {
      if (
        typeof node !== "object" ||
        node === null ||
        !("type" in node) ||
        !("properties" in node) ||
        !("children" in node) ||
        !Array.isArray(node.children)
      ) {
        return node;
      }
      return [node.type, node.properties, ...node.children.map(compact)];
    }
    const lease = readFixtureJson("lease.document.json");
    expect(expandTemplate({ v: 1, root: compact(lease) })).toStrictEqual(lease);
    const verified = readFixtureJson("verified.document.json");
    expect(expandTemplate({ v: 1, root: compact(verified) })).toStrictEqual(verified);
  });

  it("accepts the native properties supported by v1 templates", () => {
    const schema = JSON.parse(
      readFileSync(new URL("../../../spec/document.schema.json", import.meta.url), "utf8"),
    );
    const samples: Record<string, unknown> = {
      style: {},
      src: INVOICE_PNG_BASE64,
      size: "A4 landscape",
      floatExclusion: { side: "left", width: 20, height: 40 },
      pageReset: 2,
      pageGeometry: [{ mask: 1, width: 400, height: 600, padding: [20, 20, 20, 20] }],
      pageMask: 1,
      namedStrings: [["chapter", "Installation"]],
      runningContent: ["chapter", "first"],
      runningName: "chapter",
      runningAlign: "left",
      marginContent: [
        "Page ",
        { counter: "page", style: "lower-roman" },
        { string: "chapter", select: "first" },
      ],
      targetStyle: "decimal",
      leader: ".",
      pageTarget: "terms.title",
      textTarget: "terms.title",
      footnoteCall: "1",
      columnSpan: 2,
      sharedColumn: 1,
      columnWidth: 72.5,
      columnShare: 25,
      firstLine: { fontWeight: "bold" },
      rowSpan: 1,
      tableColumns: [1, "30%", "25pt"],
      tableHeaderId: "date",
      headers: ["total", "period"],
      conformance: ["pdf-a-2b", "pdf-ua-1"],
      id: "terms.title",
      level: 2,
      verification: {
        id: "OH-2026-0417",
        url: "https://verify.example/check",
        format: "pdf417",
        position: "left-edge",
        size: 48,
        inset: 12,
        caption: false,
      },
      value: "OH-2026-0417",
      errorCorrection: 3,
      columns: 6,
    };
    // A view's columns are an object and a block's columnSpan may be "all"; a barcode's columns
    // and a cell's columnSpan are numbers.
    const viewSamples: Record<string, unknown> = {
      columns: { count: 3, width: 120.5, gap: 12, rule: "1pt solid #999999", fill: "auto" },
      columnSpan: "all",
      break: "page",
    };
    const nodes = Object.fromEntries(
      ["document", "page", "view", "text", "image", "barcode"].map((kind) => {
        const rules: Record<string, { type?: string; enum?: unknown[] }> =
          schema.$defs[kind].properties.properties.properties;
        const properties = Object.fromEntries(
          Object.entries(rules)
            .filter(([key]) => key !== "associatedFiles")
            .map(([key, rule]) => [
              key,
              kind === "view" && key in viewSamples
                ? viewSamples[key]
                : key in samples
                  ? samples[key]
                  : (rule.enum?.[0] ?? (rule.type === "boolean" ? true : "x")),
            ]),
        );
        return [kind, properties];
      }),
    );
    const t = {
      v: 1,
      root: [
        "document",
        nodes.document,
        [
          "page",
          nodes.page,
          ["view", nodes.view],
          ["text", nodes.text, "x"],
          ["image", nodes.image],
          ["barcode", nodes.barcode],
        ],
      ],
    };
    const expanded = expandTemplate(t);
    expect(expanded.properties).toEqual(nodes.document);
    expect(expanded.children[0]?.properties).toEqual(nodes.page);
    expect(expanded.children[0]?.children.map((child) => child.properties)).toEqual([
      nodes.view,
      nodes.text,
      nodes.image,
      nodes.barcode,
    ]);
  });

  it("binds barcode values from the current row and checks barcode and verification shapes", () => {
    const t = repeated(["barcode", { format: "code128", value: field("code"), style: { width: 180 } }]);
    expect(expandTemplate(t, { rows: [{ code: "OH-1" }, { code: 42 }] })).toStrictEqual(
      document(
        {},
        nativePage(
          {},
          barcode({ format: "code128", value: "OH-1", style: { width: 180 } }),
          barcode({ format: "code128", value: "42", style: { width: 180 } }),
        ),
      ),
    );
    for (const code of [null, true, {}, [], Infinity, "", "x".repeat(4001)]) {
      expect(() => expandTemplate(t, { rows: [{ code }] })).toThrow("/1/value");
    }
    for (const properties of [
      { value: "x" },
      { format: "qr" },
      { format: "qr", value: "" },
      { format: "qr", value: "x", errorCorrection: 9 },
      { format: "qr", value: "x", errorCorrection: 1.5 },
      { format: "pdf417", value: "x", columns: 0 },
      { format: "pdf417", value: "x", columns: "6" },
      { format: "qr", value: ["field", "code", "extra"] },
    ]) {
      expect(() => expandTemplate(page(["barcode", properties]), { code: "x" })).toThrow(/Pressjet template/);
    }
    expect(() => expandTemplate(page(["barcode", { format: "qr", value: "x" }, ["text"]]))).toThrow(
      "unexpected text node",
    );
    expect(() =>
      expandTemplate(page(["barcode", { format: "qr", value: "x" }, ["each", "rows", ["text"]]]), {
        rows: [],
      }),
    ).toThrow("each belongs inside a container or text");
    expect(() => expandTemplate(page(["text", ["barcode", { format: "qr", value: "x" }]]))).toThrow(
      "unexpected barcode node",
    );
    for (const verification of [
      "OH-1",
      { id: 1 },
      { id: "OH-1", size: "72" },
      { id: "OH-1", size: Infinity },
      { id: "OH-1", caption: "yes" },
      { id: "OH-1", colour: "red" },
    ]) {
      expect(() => expandTemplate({ v: 1, root: ["document", { verification }, ["page"]] })).toThrow(
        "verification",
      );
    }
  });

  it("checks the shape of page sizes, heading levels and conformance", () => {
    for (const size of ["A4", "LETTER portrait", " A5 landscape ", "210mm 297mm", "612 792"]) {
      expect(
        expandTemplate({ v: 1, root: ["document", ["page", { size }]] }).children[0]?.properties,
      ).toEqual({
        size,
      });
    }
    for (const size of ["A9", "A4 sideways", "210mm", "wide tall"]) {
      expect(() => expandTemplate({ v: 1, root: ["document", ["page", { size }]] })).toThrow("page size");
    }
    for (const level of [0, 7, 1.5, "1"]) {
      expect(() => expandTemplate(page(["text", { level }]))).toThrow("level");
    }
    expect(() => expandTemplate(page(["image", { src: INVOICE_PNG_BASE64, level: 1 }]))).toThrow(
      "unknown image property level",
    );
    expect(() => expandTemplate(page(["text", { keepWithNext: "yes" }]))).toThrow("must be a boolean");
    for (const conformance of [[1], ["pdf-a-2b", "pdf-ua-1", "pdf-a-2b"], {}]) {
      expect(() => expandTemplate({ v: 1, root: ["document", { conformance }, ["page"]] })).toThrow(
        "conformance",
      );
    }
  });

  it("binds embedded images from the current row without interpolating arbitrary properties", () => {
    const t = repeated(["image", { src: field("logo") }]);
    for (const logo of [INVOICE_PNG_BASE64, `data:image/png;base64,${INVOICE_PNG_BASE64}`]) {
      expect(expandTemplate(t, { rows: [{ logo }] })).toStrictEqual(
        document({}, nativePage({}, image({ src: logo }))),
      );
    }
    for (const logo of [
      null,
      true,
      0,
      [],
      "bad===",
      "https://example.org/image.png",
      "logo.png",
      "/etc/hosts",
      "data:text/html;base64,PHAgLz4=",
    ]) {
      expect(() => expandTemplate(t, { rows: [{ logo }] })).toThrow("/1/src");
    }
    expect(() => expandTemplate(t, { rows: [{}] })).toThrow('expected own JSON field "logo"');
    expect(() => expandTemplate(t, { rows: [{ logo: "/9j/".repeat(4_200_000) }] })).toThrow("size limit");
    for (const input of [
      repeated(["image", { src: ["field", "logo", "extra"] }]),
      repeated(["image", { src: ["each", "logo", ["text"]] }]),
      repeated(["image", { src: ["field", 33] }]),
      repeated(["image", { src: field("logo"), style: field("style") }]),
    ]) {
      expect(() => expandTemplate(input, { rows: [] })).toThrow(/Pressjet template/);
    }
  });

  it.skipIf(!process.env.PRESSJET_TEST_BINARY)(
    "renders the bound image byte-identically to the native image builder",
    async () => {
      const options = { binaryPath: process.env.PRESSJET_TEST_BINARY! };
      const t = page(["image", { src: field("logo") }]);
      const [actual, native] = await Promise.all([
        renderLocal(expandTemplate(t, { logo: INVOICE_PNG_BASE64 }), options),
        renderLocal(document({}, nativePage({}, image({ src: INVOICE_PNG }))), options),
      ]);
      expect(Buffer.compare(actual, native)).toBe(0);
      expect(Buffer.from(actual.subarray(0, 5)).toString()).toBe("%PDF-");
    },
  );

  it("accepts all native style keys", () => {
    const schema = JSON.parse(
      readFileSync(new URL("../../../spec/document.schema.json", import.meta.url), "utf8"),
    );
    const style = Object.fromEntries(
      Object.keys(schema.$defs.style.properties).map((key) => {
        const rule = schema.$defs.style.properties[key];
        const value =
          rule.enum?.[0] ??
          (rule.$ref === "#/$defs/color"
            ? "#123456"
            : rule.type === "string"
              ? "center"
              : rule.type === "array"
                ? ["120pt", "minmax(0, 1fr)", "auto"]
                : 1);
        return [key, value];
      }),
    );
    expect(expandTemplate(page(["text", { style }, "x"])).children[0]?.children[0]?.properties.style).toEqual(
      style,
    );
  });

  it("keeps text verbatim and scopes nested repetitions to the current row", () => {
    const template = repeated([
      "text",
      { style: { fontSize: 12 } },
      field("__proto__"),
      " ",
      ["each", "parts", field("a.b")],
    ]);
    const row = { ["__proto__"]: '{"node":true}', parts: [{ "a.b": 0 }, { "a.b": "{{ignore}}" }] };
    const result = expandTemplate(template, { rows: [row, row] });
    const blocks = result.children[0]!.children;
    expect(blocks[0]!.children).toEqual(['{"node":true}', " ", "0", "{{ignore}}"]);
    expect(blocks[0]).toEqual(blocks[1]);
    expect(blocks[0]!.properties.style).not.toBe(blocks[1]!.properties.style);
  });

  it("refuses missing values, implicit conversions and inherited fields", () => {
    const t = page(["text", field("value")]);
    for (const data of [
      {},
      { value: null },
      { value: true },
      { value: {} },
      { value: [1] },
      { value: Infinity },
    ]) {
      expect(() => expandTemplate(t, data)).toThrow(/field "value"/);
    }
    expect(() => expandTemplate(page(["text", field("constructor")]))).toThrow(
      'expected own JSON field "constructor"',
    );
    expect(() =>
      expandTemplate(
        t,
        Object.defineProperty({}, "value", {
          enumerable: true,
          get: () => {
            throw new Error("called getter");
          },
        }),
      ),
    ).toThrow("expected own JSON field");
    expect(() => expandTemplate(repeated(["text"]), { rows: [1] })).toThrow("must be an object");
  });

  it("validates the body of empty repetitions and preserves a valid empty section", () => {
    expect(expandTemplate(repeated(["text", field("value")]), { rows: [] })).toEqual(expandTemplate(page()));
    expect(() => expandTemplate(repeated(["unknown"]), { rows: [] })).toThrow("/root/1/1/2");
    expect(() =>
      expandTemplate({ v: 1, root: ["document", ["each", "rows", ["page"]]] }, { rows: [] }),
    ).toThrow("at least one page");
  });

  it("rejects malformed descriptors, illegal children and filesystem image references", () => {
    for (const template of [
      { v: 2, root: ["document"] },
      { v: 1, root: ["document"], typo: 1 },
      { v: 1, root: ["each", "rows", ["document"]] },
      page("plain text"),
      page(["field", "name"]),
      page(["each", "rows"]),
      page(["text", ["view"]]),
      page(["image", { src: "/tmp/logo.png" }]),
      page(["image", { src: "AB==" }, "x"]),
      page(["text", { margin: 2 }]),
      page(["text", { style: { colour: "#222" } }]),
    ]) {
      expect(() => expandTemplate(template, { rows: [] })).toThrow(/Pressjet template at/);
    }
  });

  it("bounds deep, oversized and repeatedly expanded inputs", () => {
    let nested: unknown = ["text", "x"];
    for (let i = 0; i < 40; i++) nested = ["view", nested];
    expect(() => expandTemplate(page(nested))).toThrow("nesting");
    const t = repeated(["text", field("body")]);
    expect(() => expandTemplate(t, { rows: Array(500_001) })).toThrow("work limit");
    expect(() => expandTemplate(t, { rows: [{ body: "x".repeat(100_001) }] })).toThrow("one text child");
    expect(() => expandTemplate(t, { rows: Array(200).fill({ body: "x".repeat(100_000) }) })).toThrow(
      "size limit",
    );
  });

  it("binds a chart's categories and series values to fields", () => {
    const template = page([
      "chart",
      {
        kind: "bar",
        categories: field("months"),
        series: [
          { name: "Fixed", values: [1, 2] },
          { name: "Sales", values: field("monthly"), color: "#2563eb" },
        ],
        axis: { minimum: 0, title: "USD" },
        dataTable: true,
      },
    ]);
    const data = { months: ["Jan", "Feb", "Mar"], monthly: [1, 2.5, 3] };
    const expanded = expandTemplate(template, data);
    expect(expanded.children[0]?.children[0]).toStrictEqual({
      type: "chart",
      properties: {
        kind: "bar",
        categories: ["Jan", "Feb", "Mar"],
        series: [
          { name: "Fixed", values: [1, 2] },
          { name: "Sales", values: [1, 2.5, 3], color: "#2563eb" },
        ],
        axis: { minimum: 0, title: "USD" },
        dataTable: true,
      },
      children: [],
    });
    // Expanding again with other data leaves the first result and the template alone.
    expandTemplate(template, { months: ["a"], monthly: [9] });
    expect(JSON.stringify(expanded)).toContain('"values":[1,2.5,3]');
    const scatter = page(["chart", { kind: "scatter", points: [{ values: field("xy") }] }]);
    expect(
      expandTemplate(scatter, {
        xy: [
          [1, 2],
          [3.5, 4],
        ],
      }).children[0]?.children[0]?.properties,
    ).toStrictEqual({
      kind: "scatter",
      points: [
        {
          values: [
            [1, 2],
            [3.5, 4],
          ],
        },
      ],
    });
  });

  it("names the field path when a bound chart value has the wrong shape", () => {
    const template = page([
      "chart",
      { kind: "line", categories: field("months"), series: [{ values: field("monthly") }] },
    ]);
    const values = "/root/1/1/1/series/0/values";
    for (const [data, path] of [
      [{ months: ["a"] }, values],
      [{ months: ["a"], monthly: 5 }, values],
      [{ months: ["a"], monthly: [1, "2"] }, values],
      [{ months: ["a"], monthly: [1, null] }, values],
      [{ months: "abc", monthly: [1] }, "/root/1/1/1/categories"],
      [{ months: ["a", 1], monthly: [1] }, "/root/1/1/1/categories"],
      [{ months: ["x".repeat(201)], monthly: [1] }, "/root/1/1/1/categories"],
    ] as const) {
      expect(() => expandTemplate(template, data)).toThrow(path);
    }
    const scatter = page(["chart", { kind: "scatter", points: [{ values: field("xy") }] }]);
    expect(() => expandTemplate(scatter, { xy: [[1, 2, 3]] })).toThrow("/points/0/values");
  });

  it("checks a chart in a template before expanding", () => {
    for (const child of [
      ["chart", {}],
      ["chart", { kind: "bar", series: [{ values: [1, "2"] }] }],
      ["chart", { kind: "bar", series: [{ values: [1], extra: 1 }] }],
      ["chart", { kind: "scatter", points: [{ values: [[1]] }] }],
      ["chart", { kind: "bar", categories: [1] }],
      ["chart", { kind: "bar", axis: { unknown: 1 } }],
      ["chart", { kind: "bar", stacked: "yes" }],
      ["chart", { kind: "bar", extra: 1 }],
      ["chart", { kind: "bar" }, "child"],
    ]) {
      expect(() => expandTemplate(page(child))).toThrow(/Pressjet template at/);
    }
    expect(() => expandTemplate(page(["text", ["chart", { kind: "bar" }]]))).toThrow(/Pressjet template at/);
    expect(expandTemplate(page(["chart", { kind: "pie" }])).children[0]?.children[0]?.type).toBe("chart");
  });
});
