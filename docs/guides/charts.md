# Charts

A `chart` node draws a bar, line, area, pie, donut or scatter chart from numbers in your document. The chart is vectors and selectable text, so it stays sharp at any zoom and its numbers can be searched. It sits in the flow like an image: it never splits across pages, and it moves whole to the next page when it does not fit.

Build the chart from data you already hold. Pressjet does not read files or fetch URLs for it.

## A first chart

```json
{
  "type": "chart",
  "properties": {
    "kind": "bar",
    "alt": "Revenue and costs by quarter: revenue grows from 120 to 210 thousand dollars.",
    "categories": ["Q1", "Q2", "Q3", "Q4"],
    "series": [
      { "name": "Revenue", "values": [120, 150, 180, 210], "color": "#2563eb" },
      { "name": "Costs", "values": [90, 100, 115, 130] }
    ],
    "legend": "top",
    "dataTable": true,
    "axis": { "minimum": 0, "title": "USD thousands" },
    "style": { "width": 460, "height": 220 }
  },
  "children": []
}
```

Put it wherever a `view` may go: in a `page` or a `view`. A chart has no children. The same chart in the TypeScript SDK:

```ts
import { chart, document, page } from "pressjet";

const report = document(
  {},
  page(
    {},
    chart({
      kind: "bar",
      alt: "Revenue and costs by quarter: revenue grows from 120 to 210 thousand dollars.",
      categories: ["Q1", "Q2", "Q3", "Q4"],
      series: [
        { name: "Revenue", values: [120, 150, 180, 210], color: "#2563eb" },
        { name: "Costs", values: [90, 100, 115, 130] },
      ],
      legend: "top",
      dataTable: true,
      axis: { minimum: 0, title: "USD thousands" },
      style: { width: 460, height: 220 },
    }),
  ),
);
```

Every SDK has the same builder: `<Chart kind="bar" …/>` in JSX, `Chart(ChartProps{…})` in Go, `chart([...])` in PHP and `chart(kind=…, …)` in Python. A complete document that uses all five main kinds is in [`spec/fixtures/charts.document.json`](https://github.com/tonysantana1492/pressjet/blob/main/spec/fixtures/charts.document.json).

## Properties

| Property | Meaning |
| --- | --- |
| `kind` (required) | `bar`, `line`, `area`, `pie`, `donut` or `scatter`. |
| `alt` | What the chart shows, up to 2,000 characters. Assistive technology reads it. Required under `pdf-ua-1` and `pdf-ua-2`. |
| `categories` | The category of each value, up to 366, each up to 200 characters. For a pie or donut, each slice's name. Long labels are kept to two lines with an ellipsis, and a crowded axis labels one category in two or three, starting with the first. |
| `series` | For every kind but `scatter`: 1 to 12 series. Each has `values` (numbers, one per category), and optionally `name` (shown in the legend and the data table) and `color` (`#rgb` or `#rrggbb`). A pie or donut takes exactly one series, with values that are not negative and add up to more than zero; its slices take their colors from the palette. |
| `points` | For `scatter`: 1 to 12 series. Each has `values`, a list of `[x, y]` pairs, and optionally `name` and `color`. |
| `stacked` | Bar, line and area: each series sits on the ones before it. |
| `horizontal` | Bar: bars grow from the left and categories run down the side. |
| `legend` | `none`, `top`, `bottom` or `right`. By default the right of a pie or donut, the bottom of a chart with several series, and none otherwise. |
| `valueLabels` | Write each value at its bar, point or slice where the room allows. A line or area chart shows them only with one series. Not for scatter. |
| `grid` | Grid lines at the axis ticks. On by default. Not for pie and donut. |
| `dataTable` | Add an invisible table beside the plot. See [Accessibility](#accessibility). |
| `axis` | The value axis (the vertical one of a scatter chart): `minimum`, `maximum` and `title`. Values outside the limits are drawn at the end of the axis. Bars and areas grow from zero, or from the axis' minimum when that is above zero. Not for pie and donut. |
| `style` | `width` and `height` in points (360 by 200 by default, 36 to 1440) and `fontSize` for the labels (8 by default, 4 to 72). |
| `keepWithNext`, `break`, `id` | As on any block: keep the chart with the next node, start it on a new page, and name it for the layout report. |

Series colors default to `#2563eb`, `#f59e0b`, `#10b981`, `#ef4444`, `#8b5cf6`, `#06b6d4`, `#f97316`, `#84cc16`, `#ec4899`, `#64748b`, `#14b8a6` and `#a855f7`, in that order. Tick and value labels are written with a fixed number of decimals and grouped thousands, the same on every platform, so a chart looks the same wherever it is rendered.

## Limits

- At most 12 series.
- At most 2,000 values across all series.
- At most 366 categories.
- Every value is a finite number.

A chart that breaks a limit, or a property that does not belong to its kind, is refused with a message that names the property.

## Accessibility

A chart is one figure with the `alt` you give it. Write `alt` as the conclusion a sighted reader draws: "Revenue grows every quarter, from 120 to 210 thousand dollars", not "Bar chart". Under `pdf-ua-1` and `pdf-ua-2` a chart without `alt` is refused.

Alternative text states the point; it does not carry the numbers. Set `"dataTable": true` to carry them. The chart then holds an invisible table: the categories are header cells and each series is a row. Tagged output exposes every number to a screen reader, and text extraction and search inside the chart's box find them too. The table is set across the chart's box in the largest font size up to 2 pt (down to 0.1 pt) at which it fits, so it takes no room on the page.

Do not rely on color alone: name the series and show a legend, or turn on `valueLabels`.

## Charts in templates

In an [authoring template](../templates.md), `chart` is a node like `barcode`, and its `categories` and the `values` of each series (or scatter `points` series) may be a field of the current record:

```json
["chart", {
  "kind": "line",
  "alt": "Monthly sales",
  "categories": ["field", "months"],
  "series": [{ "name": "Sales", "values": ["field", "monthly"] }]
}]
```

With `{"months": ["Jan", "Feb", "Mar"], "monthly": [1, 2, 3]}` the template expands to the literal chart. The field must hold an array of strings (categories) or of numbers (values, or `[x, y]` pairs for scatter points). Any other value fails the expansion with an error that names the field's place in the template. The expanded values count toward the same size budget as every other binding. Everything else in a chart is written literally.
