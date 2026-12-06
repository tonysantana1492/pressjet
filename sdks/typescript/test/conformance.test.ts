import { describe, expect, it } from "vitest";
import { readFixtureJson } from "./fixtures.js";
import { buildInvoice } from "./invoice.js";
import { buildCharts } from "./charts.js";
import { buildPaint } from "./paint.js";
import { buildTypography } from "./typography.js";
import { buildVerified } from "./verified.js";

describe("conformance", () => {
  const fixture = readFixtureJson("invoice.document.json");

  it("builds the invoice fixture with the builders", () => {
    expect(buildInvoice()).toStrictEqual(fixture);
  });

  it("serializes to the same JSON text as the fixture", () => {
    expect(JSON.stringify(buildInvoice())).toBe(JSON.stringify(fixture));
  });

  it("builds the verified fixture, with barcodes and a verification code, with the builders", () => {
    const verified = readFixtureJson("verified.document.json");
    expect(buildVerified()).toStrictEqual(verified);
    expect(JSON.stringify(buildVerified())).toBe(JSON.stringify(verified));
  });

  it("builds the typography fixture, with line breaking, numeric and clamp properties, with the builders", () => {
    const typography = readFixtureJson("typography.document.json");
    expect(buildTypography()).toStrictEqual(typography);
    expect(JSON.stringify(buildTypography())).toBe(JSON.stringify(typography));
  });

  it("builds the paint fixture, with gradients, a blurred shadow and SVG artwork, with the builders", () => {
    const paint = readFixtureJson("paint.document.json");
    expect(buildPaint()).toStrictEqual(paint);
    expect(JSON.stringify(buildPaint())).toBe(JSON.stringify(paint));
  });

  it("builds the charts fixture, with a bar, a stacked bar, a line, a pie and a scatter chart, with the builders", () => {
    const charts = readFixtureJson("charts.document.json");
    expect(buildCharts()).toStrictEqual(charts);
    expect(JSON.stringify(buildCharts())).toBe(JSON.stringify(charts));
  });
});
