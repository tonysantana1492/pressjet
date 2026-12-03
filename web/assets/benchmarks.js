// Benchmarks page: pick an invoice size and a metric; tiles, bars and the table follow.
import { asset, barRows, engines, fmt, parseCsv, readAsset } from "./bench.js";

const $ = (selector) => document.querySelector(selector);
const rows = parseCsv(await readAsset("service-benchmark-summary.csv", "text"));
const metrics = {
  median: ["median_latency_ms", "ms", "Median time per invoice", "HTTP round trip with PDF download · lower is better"],
  p95: ["p95_latency_ms", "ms", "Slowest 5% of requests", "95th percentile time · lower is better"],
  cpu: ["median_cpu_ms", "ms", "CPU time per invoice", "Processor time per request · lower is better"],
  ram: ["median_peak_sampled_mib", "MiB", "Peak memory while rendering", "Highest sampled RAM · lower is better"],
  pdf: ["median_pdf_kib", "KiB", "Output file size", "Median PDF size · smaller is lighter to store and send"],
};
let size = 500;
let metric = "median";

function render() {
  const data = rows.filter((row) => row.rows === size);
  const [key, unit, title, sub] = metrics[metric];
  const items = size === 1 ? "1 item" : size + " items";
  $("#chart-title").textContent = title + " · " + items;
  $("#chart-sub").textContent = sub;
  barRows($("#bars"), data, key, unit, metric === "ram");

  const of = (engine) => data.find((row) => row.engine === engine);
  const [pj, gotenberg, browserless] = [of("pressjet"), of("gotenberg"), of("browserless")];
  const tile = (label, value, word, detail) =>
    `<div class="stat"><span class="label">${label}</span><span class="big">${value}<small> ${word}</small></span><span class="detail">${detail}</span></div>`;
  $("#tiles").innerHTML = [
    tile("Time vs Gotenberg", (gotenberg.median_latency_ms / pj.median_latency_ms).toFixed(1) + "×", "faster", `${fmt(pj.median_latency_ms)} ms vs ${fmt(gotenberg.median_latency_ms)} ms`),
    tile("CPU vs Gotenberg", (gotenberg.median_cpu_ms / pj.median_cpu_ms).toFixed(1) + "×", "less CPU", `${fmt(pj.median_cpu_ms)} ms vs ${fmt(gotenberg.median_cpu_ms)} ms of CPU`),
    tile("Memory vs Browserless", Math.round(browserless.median_peak_sampled_mib / pj.median_peak_sampled_mib) + "×", "less RAM", `${fmt(pj.median_peak_sampled_mib)} MiB vs ${fmt(browserless.median_peak_sampled_mib)} MiB peak`),
  ].join("");

  const fixed = (value) => value.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  $("#table-caption").textContent = `${size === 1 ? "1-item" : size + "-item"} invoice, medians of 21 requests per engine, sorted by median time.`;
  $("#table-body").innerHTML = data
    .slice()
    .sort((a, b) => a.median_latency_ms - b.median_latency_ms)
    .map((row) => {
      const engine = engines[row.engine];
      return `<tr${engine.kind ? ' class="pj"' : ""}><th scope="row"><span class="who-cell"><img src="${asset(engine.logo)}" alt="">${engine.name}</span></th><td class="num">${fixed(row.median_latency_ms)} ms</td><td class="num">${fixed(row.p95_latency_ms)} ms</td><td class="num">${fixed(row.median_cpu_ms)} ms</td><td class="num">${fixed(row.median_peak_sampled_mib)} MiB</td><td class="num">${fixed(row.median_pdf_kib)} KiB</td></tr>`;
    })
    .join("");
}

function wire(list, attribute, apply) {
  const buttons = [...list.querySelectorAll("button")];
  const state = list.getAttribute("role") === "radiogroup" ? "aria-checked" : "aria-selected";
  list.hidden = false;
  for (const button of buttons)
    button.addEventListener("click", () => {
      for (const other of buttons) other.setAttribute(state, String(other === button));
      apply(button.dataset[attribute]);
      render();
    });
}
wire($("#sizes"), "size", (value) => (size = Number(value)));
wire($("#metrics"), "metric", (value) => (metric = value));
render();
