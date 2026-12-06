import {
  Barcode,
  Chart,
  Document,
  Image,
  Page,
  Text,
  View,
  type JsxChildren,
  type PageNode,
  type PressjetElement,
} from "pressjet";
import { describe, expect, it } from "vitest";
import { readFixtureJson } from "./fixtures.js";
import { InvoiceJsx } from "./invoice-jsx.js";
import { VerifiedJsx } from "./verified-jsx.js";

function Row(props: { label: string; amount: number }): PressjetElement {
  return (
    <View style={{ flexDirection: "row" }}>
      <Text style={{ flex: 1 }}>{props.label}</Text>
      <Text>{props.amount}</Text>
    </View>
  );
}

function Section(props: { children?: JsxChildren }): PressjetElement {
  return <View style={{ marginTop: 8 }}>{props.children}</View>;
}

/** Never called: the compiler checks that wrong props are refused. */
export function propsAreTypeChecked(): PressjetElement[] {
  return [
    // @ts-expect-error a page size is a string.
    <Page size={9} />,
    // @ts-expect-error heading levels go from 1 to 6.
    <Text level={7} />,
    // @ts-expect-error images have no heading level.
    <Image src="AQID" level={1} />,
    // @ts-expect-error role is a structure role.
    <View role="banner" />,
    // @ts-expect-error ean13 is not a barcode format.
    <Barcode format="ean13" value="4006381333931" />,
    // @ts-expect-error a barcode needs a value.
    <Barcode format="qr" />,
    // @ts-expect-error QR error correction is L, M, Q or H.
    <Barcode format="qr" value="x" errorCorrection="X" />,
    // @ts-expect-error a verification code needs an id.
    <Document verification={{ format: "qr" }} />,
    // @ts-expect-error code128 cannot be a verification format.
    <Document verification={{ id: "OH-1", format: "code128" }} />,
    // @ts-expect-error fontWeight takes known names or numbers.
    <Text style={{ fontWeight: "fat" }} />,
    // @ts-expect-error unknown style keys are refused.
    <View style={{ colour: "red" }} />,
    // @ts-expect-error there are no intrinsic elements.
    <div />,
    // @ts-expect-error Row needs its props.
    <Row label="x" />,
  ];
}

describe("jsx", () => {
  it("builds the invoice fixture", () => {
    const fixture = readFixtureJson("invoice.document.json");
    expect(InvoiceJsx()).toStrictEqual(fixture);
    expect(JSON.stringify(InvoiceJsx())).toBe(JSON.stringify(fixture));
  });

  it("builds the verified fixture, with barcodes and a verification code", () => {
    const fixture = readFixtureJson("verified.document.json");
    expect(VerifiedJsx()).toStrictEqual(fixture);
    expect(JSON.stringify(VerifiedJsx())).toBe(JSON.stringify(fixture));
  });

  it("supports function components, fragments, arrays and conditional children", () => {
    const items = [
      { label: "Design", amount: 1200 },
      { label: "Hosting", amount: 30 },
    ];
    const showNote = false;
    const name = "Ada";
    const element = (
      <Document>
        <Page>
          <>
            <Text>Hello {name}</Text>
            {showNote && <Text>Hidden</Text>}
            {null}
            {undefined}
          </>
          <Section>
            {items.map((item) => (
              <Row key={item.label} label={item.label} amount={item.amount} />
            ))}
          </Section>
        </Page>
      </Document>
    );
    expect(element).toStrictEqual({
      type: "document",
      properties: {},
      children: [
        {
          type: "page",
          properties: {},
          children: [
            { type: "text", properties: {}, children: ["Hello ", "Ada"] },
            {
              type: "view",
              properties: { style: { marginTop: 8 } },
              children: items.map((item) => ({
                type: "view",
                properties: { style: { flexDirection: "row" } },
                children: [
                  { type: "text", properties: { style: { flex: 1 } }, children: [item.label] },
                  { type: "text", properties: {}, children: [String(item.amount)] },
                ],
              })),
            },
          ],
        },
      ],
    });
  });

  it("passes structure properties through as props", () => {
    expect(
      <Text role="heading" level={1} keepWithNext keepTogether id="title">
        Pet Addendum
      </Text>,
    ).toStrictEqual({
      type: "text",
      properties: { keepWithNext: true, role: "heading", id: "title", keepTogether: true, level: 1 },
      children: ["Pet Addendum"],
    });
  });

  it("refuses children that cannot sit where they are placed", () => {
    expect(() => (
      <Document>
        <Text>Not a page</Text>
      </Document>
    )).toThrow(/<Document> children must be <Page> elements, found <text>/);
    expect(() => <Page>loose text</Page>).toThrow(/<Page> children must be/);
    expect(() => (
      <Text>
        <View />
      </Text>
    )).toThrow(/<Text> children must be text/);
    expect(() => (
      <Text>
        <Barcode format="qr" value="x" />
      </Text>
    )).toThrow(/<Text> children must be text, <Text> or <Image>, found <barcode>/);
  });

  it("places a chart wherever a view may go, and nowhere inside text", () => {
    const node = (
      <Page>
        <View>
          <Chart kind="bar" categories={["A"]} series={[{ values: [1] }]} />
        </View>
        <Chart kind="pie" series={[{ values: [1, 2] }]} />
      </Page>
    ) as PageNode;
    expect(node.children.map((child) => child.type)).toEqual(["view", "chart"]);
    expect(node.children[1]).toEqual({
      type: "chart",
      properties: { kind: "pie", series: [{ values: [1, 2] }] },
      children: [],
    });
    expect(() => (
      <Text>
        <Chart kind="pie" />
      </Text>
    )).toThrow(/<Text> children must be text, <Text> or <Image>, found <chart>/);
  });
});
