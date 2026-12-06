# Migrate from react-pdf

PressJet can render your existing react-pdf components with the `@pressjet/wasm/react-pdf` adapter, or the same documents as JSX or HTML, and adds an HTTP server, PDF/A, PDF/UA, Factur-X and signatures. [PressJet vs react-pdf](../vs/react-pdf.md)

Keep your data interfaces and component boundaries. Decide whether you want to stay with JSX or move to semantic HTML for print CSS and table pagination.

| Current component | Native PressJet JSX | React HTML adapter |
| --- | --- | --- |
| `Document` and `Page` | `Document` and `Page` from `pressjet` | HTML document and `@page` |
| `View` | `View` with supported flexbox styles | Use semantic HTML or a `div` with print CSS |
| `Text` and `Image` | `Text` and `Image` | A heading, paragraph, or `img` |
| Fixed block and page numbers | `fixed` and `pageNumberText` | Running elements and page counters |

## Choose an adapter

The drop-in `@pressjet/wasm/react-pdf` adapter renders react-pdf components directly. You can also render semantic React HTML with the [React HTML adapter](../guides/browser.md#render-framework-components).

For native JSX, set `jsxImportSource` to `pressjet` and review [the supported node and style properties](../document-format.md#coming-from-react-pdf). For semantic HTML, keep your React data props and use [the WASM React adapter](../guides/browser.md#render-framework-components). With either route, check font family and weight mapping before comparing page breaks.

With `jsxImportSource` set, a small native component looks like this:

```tsx
import { Document, Page, Text } from "pressjet";

export function Receipt({ total }: { total: string }) {
  return (
    <Document title="Receipt">
      <Page size="A4" style={{ padding: 36 }}>
        <Text style={{ fontSize: 18 }}>Receipt</Text>
        <Text>Total paid {total}</Text>
      </Page>
    </Document>
  );
}
```

Pass the result to the [local Node.js renderer](../../sdks/typescript/README.md#export-a-pdf-locally-in-nodejs) or the HTTP client.

## Verify the longest variant

Start with a fixture that spans at least two pages. Compare repeated headers, text flow, and element positioning using the [paired-render sample](../migrate-to-pressjet.md#run-both-comparisons). Review font warnings and test long values before switching production traffic.
