import { barcode, chart, document, image, page, pageNumber, table, text, view } from "pressjet";
import { describe, expect, it } from "vitest";

describe("builders", () => {
  it("drops nothing values and flattens nested lists", () => {
    const rows = ["a", "b"];
    const node = view(
      {},
      null,
      undefined,
      false,
      [rows.map((row) => text({}, row)), [[text({}, "c")]]],
      true && text({}, "d"),
    );
    expect(node.children.map((child) => (child.type === "text" ? child.children[0] : child.type))).toEqual([
      "a",
      "b",
      "c",
      "d",
    ]);
  });

  it("turns numbers inside text into strings", () => {
    expect(text({}, "Total: ", 42, " items").children).toEqual(["Total: ", "42", " items"]);
  });

  it("omits unset properties instead of sending null", () => {
    const node = page({ size: undefined, style: { padding: 4 } }, view({ fixed: undefined }));
    expect(JSON.stringify(node)).toBe(
      '{"type":"page","properties":{"style":{"padding":4}},"children":[{"type":"view","properties":{},"children":[]}]}',
    );
    expect(document({}).properties).toEqual({});
  });

  it("passes string image sources through and encodes bytes", () => {
    expect(image({ src: "data:image/png;base64,AAAA" }).properties.src).toBe("data:image/png;base64,AAAA");
    expect(image({ src: new Uint8Array([1, 2, 3]) }).properties.src).toBe("AQID");
    expect(image({ src: new Uint8Array([1, 2, 3]).buffer }).properties.src).toBe("AQID");
  });

  it("sets document metadata and sends a creation Date as UTC RFC 3339", () => {
    expect(
      document({
        lang: "es-MX",
        created: new Date(Date.UTC(2026, 10, 1, 9, 0, 0)),
        conformance: ["pdf-a-2b", "pdf-ua-1"],
      }).properties,
    ).toEqual({ lang: "es-MX", created: "2026-11-01T09:00:00.000Z", conformance: ["pdf-a-2b", "pdf-ua-1"] });
    expect(document({ created: "2026-11-01T09:00:00Z", conformance: "pdf-a-2b" }).properties).toEqual({
      created: "2026-11-01T09:00:00Z",
      conformance: "pdf-a-2b",
    });
  });

  it("sets pagination and structure properties on views, text and images", () => {
    const structure = { keepWithNext: true, role: "heading", alt: "Title", id: "terms.title" } as const;
    expect(view({ ...structure, keepTogether: true, level: 2 }).properties).toEqual({
      ...structure,
      keepTogether: true,
      level: 2,
    });
    expect(text({ ...structure, keepTogether: true, level: 1 }, "Terms").properties).toEqual({
      ...structure,
      keepTogether: true,
      level: 1,
    });
    expect(
      image({ src: "AQID", keepWithNext: true, role: "figure", alt: "Logo", id: "logo" }).properties,
    ).toEqual({ src: "AQID", keepWithNext: true, role: "figure", alt: "Logo", id: "logo" });
    expect(
      text({ keepTogether: undefined, level: undefined, role: undefined, id: undefined }, "x").properties,
    ).toEqual({});
  });

  it("accepts open page sizes, font lists and the new style keys", () => {
    const style = {
      display: "block",
      fontFamily: "Brand, Archivo, sans-serif",
      fontStyle: "italic",
      textDecoration: "underline line-through",
      orphans: 3,
      widows: 3,
      marginVertical: "8 16",
      borderLeft: "1 solid #ddd",
      borderTopStyle: "hidden",
      transform: "rotate(-30deg) scale(1.2)",
    } as const;
    for (const size of ["A4 landscape", "LETTER portrait", "210mm 297mm"]) {
      expect(page({ size, style }).properties).toEqual({ size, style });
    }
  });

  it("builds barcodes as leaves with their symbology first and unset options left out", () => {
    expect(barcode({ format: "code128", value: "OH-2026-0417" })).toEqual({
      type: "barcode",
      properties: { format: "code128", value: "OH-2026-0417" },
      children: [],
    });
    const qr = barcode({
      format: "qr",
      value: "https://verify.example/lease/OH-2026-0417",
      errorCorrection: "H",
      style: { width: 90, color: "#1F2937" },
      fixed: true,
      keepWithNext: true,
      role: "figure",
      alt: "Link to the lease",
      id: "lease.link",
    });
    expect(JSON.stringify(qr.properties)).toBe(
      '{"format":"qr","value":"https://verify.example/lease/OH-2026-0417","errorCorrection":"H",' +
        '"fixed":true,"style":{"width":90,"color":"#1F2937"},"keepWithNext":true,"role":"figure",' +
        '"alt":"Link to the lease","id":"lease.link"}',
    );
    expect(
      barcode({ format: "pdf417", value: "{pageNumber}/{totalPages}", errorCorrection: 3, columns: 6 })
        .properties,
    ).toEqual({ format: "pdf417", value: "{pageNumber}/{totalPages}", errorCorrection: 3, columns: 6 });
    expect(
      barcode({
        format: "datamatrix",
        value: "x",
        errorCorrection: undefined,
        columns: undefined,
        id: undefined,
      }).properties,
    ).toEqual({ format: "datamatrix", value: "x" });
    expect(view({}, barcode({ format: "qr", value: "x" })).children[0]?.type).toBe("barcode");
  });

  it("sets the document's verification code", () => {
    const verification = { id: "OH-2026-0417", position: "left-edge", size: 48, caption: false } as const;
    expect(document({ title: "Lease", verification }).properties).toEqual({ title: "Lease", verification });
    expect(document({ verification: undefined }).properties).toEqual({});
  });

  it("makes page numbers fixed by default with the default template", () => {
    expect(pageNumber()).toEqual({
      type: "text",
      properties: { fixed: true, pageNumberText: "{pageNumber} / {totalPages}" },
      children: [],
    });
    expect(pageNumber("{pageNumber}", { fixed: false }).properties.fixed).toBe(false);
  });

  it("builds tables with columns, rows and node cells, leaving unset options out", () => {
    expect(table({ columns: ["Item"] })).toEqual({
      type: "table",
      properties: { columns: ["Item"] },
      children: [],
    });
    const node = table({
      columns: ["Item", { header: "Qty", width: 60, align: "right", style: { color: "#333333" } }],
      rows: [
        ["Widget", 2.5],
        [null, text({}, "n/a")],
      ],
      headerStyle: { fontSize: 9 },
      rowStyle: undefined,
      repeatHeader: false,
      keepWithNext: true,
      break: true,
      id: "items",
    });
    expect(JSON.stringify(node)).toBe(
      '{"type":"table","properties":{"columns":["Item",{"header":"Qty","width":60,"align":"right",' +
        '"style":{"color":"#333333"}}],"rows":[["Widget",2.5],[null,{"type":"text","properties":{},' +
        '"children":["n/a"]}]],"headerStyle":{"fontSize":9},"repeatHeader":false,"keepWithNext":true,' +
        '"break":true,"id":"items"},"children":[]}',
    );
    expect(page({}, node).children[0]?.type).toBe("table");
  });

  it("builds charts from a kind and data, leaving unset options out", () => {
    expect(chart({ kind: "pie" })).toEqual({ type: "chart", properties: { kind: "pie" }, children: [] });
    const node = chart({
      kind: "bar",
      alt: "Sales",
      categories: ["A", "B"],
      series: [{ name: "Units", values: [1, 2], color: "#2563eb" }],
      points: undefined,
      stacked: true,
      legend: "top",
      axis: { minimum: 0 },
      style: { width: 300 },
      id: "sales",
    });
    expect(JSON.stringify(node)).toBe(
      '{"type":"chart","properties":{"kind":"bar","alt":"Sales","categories":["A","B"],' +
        '"series":[{"name":"Units","values":[1,2],"color":"#2563eb"}],"stacked":true,"legend":"top",' +
        '"axis":{"minimum":0},"style":{"width":300},"id":"sales"},"children":[]}',
    );
    expect(page({}, node).children[0]?.type).toBe("chart");
    expect(view({}, node).children[0]?.type).toBe("chart");
  });

  it("sets hideOnFirstPage on fixed nodes and page numbers", () => {
    expect(view({ fixed: true, hideOnFirstPage: true }).properties).toEqual({
      fixed: true,
      hideOnFirstPage: true,
    });
    expect(text({ hideOnFirstPage: undefined }).properties).toEqual({});
    expect(pageNumber(undefined, { hideOnFirstPage: true }).properties).toEqual({
      fixed: true,
      pageNumberText: "{pageNumber} / {totalPages}",
      hideOnFirstPage: true,
    });
  });

  it("sends a break of the page", () => {
    expect(text({ break: "page" }).properties).toEqual({ break: "page" });
    expect(view({ break: "page" }).properties).toEqual({ break: "page" });
  });
});
