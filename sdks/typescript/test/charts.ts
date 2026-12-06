import { chart, document, page, text, type DocumentNode } from "pressjet";

/** Builds `spec/fixtures/charts.document.json` with the builders. */
export function buildCharts(): DocumentNode {
  return document(
    { title: "Charts fixture", lang: "en-US" },
    page(
      {
        size: "LETTER",
        style: {
          padding: 54,
          fontFamily: "Archivo",
          fontSize: 10.5,
          lineHeight: 1.4,
          color: "#0f172a",
          gap: 14,
        },
      },
      text({ role: "heading", level: 1, style: { fontSize: 20, fontWeight: "bold" } }, "Quarterly report"),
      chart({
        kind: "bar",
        alt: "Revenue and costs by quarter in thousands of dollars: revenue grows from 120 to 210, costs from 90 to 130.",
        categories: ["Q1", "Q2", "Q3", "Q4"],
        series: [
          { name: "Revenue", values: [120, 150, 180, 210], color: "#2563eb" },
          { name: "Costs", values: [90, 100, 115, 130] },
        ],
        legend: "top",
        dataTable: true,
        axis: { minimum: 0, title: "USD thousands" },
        style: { width: 460, height: 220 },
        id: "revenue",
      }),
      chart({
        kind: "bar",
        alt: "Orders by region and channel, stacked: the north leads with 70 orders.",
        categories: ["North", "South", "West"],
        series: [
          { name: "Web", values: [40, 25, 30] },
          { name: "Store", values: [20, 30, 15] },
          { name: "Phone", values: [10, 5, 12] },
        ],
        stacked: true,
        horizontal: true,
        legend: "bottom",
        valueLabels: true,
        style: { width: 460, height: 200 },
      }),
      chart({
        kind: "line",
        alt: "Visits per month rise from 12 thousand in January to 31 thousand in June.",
        categories: ["Jan", "Feb", "Mar", "Apr", "May", "Jun"],
        series: [{ name: "Visits", values: [12, 15, 14, 22, 27, 31], color: "#10b981" }],
        valueLabels: true,
        grid: false,
        style: { width: 460, height: 180 },
      }),
      chart({
        kind: "pie",
        alt: "Share of sales by product: hardware 55 percent, software 30 percent, services 15 percent.",
        categories: ["Hardware", "Software", "Services"],
        series: [{ name: "Share", values: [55, 30, 15] }],
        legend: "right",
        valueLabels: true,
        style: { width: 300, height: 180 },
      }),
      chart({
        kind: "scatter",
        alt: "Weight against height for two groups; both rise together.",
        points: [
          {
            name: "Group A",
            values: [
              [150, 52],
              [160, 58],
              [170, 66],
              [180, 77],
            ],
          },
          {
            name: "Group B",
            values: [
              [155, 50],
              [165, 59],
              [175, 64],
              [185, 80],
            ],
          },
        ],
        legend: "bottom",
        axis: { title: "Weight (kg)" },
        style: { width: 360, height: 220 },
      }),
    ),
  );
}
