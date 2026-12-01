// Home page: benchmark chart, agent study, and the in-browser render playground.
// Every figure comes from the published data files in this folder.
import { tabGroup } from "./common.js";
import { renderOnDevice, batchHtml, pagesPerSecondFraction } from "./render.js";
import { barRows, engines, fmt, parseCsv, readAsset } from "./bench.js";

const $ = (selector) => document.querySelector(selector);
const svgNS = "http://www.w3.org/2000/svg";

// ---------------------------------------------------------------- Benchmarks
// Slope chart of median time against invoice size, log scale, sized to its container so
// text stays legible on phones. Every renderer is labelled at its 500-item value.
function scalingChart(target, rows) {
  const width = Math.max(320, target.clientWidth);
  const narrow = width < 640;
  const height = narrow ? 340 : 420;
  const m = { top: 20, right: narrow ? 118 : 190, bottom: 44, left: narrow ? 50 : 64 };
  const plotW = width - m.left - m.right;
  const plotH = height - m.top - m.bottom;
  const sizes = [1, 100, 500];
  const x = (i) => m.left + (plotW * i) / (sizes.length - 1);
  const [lo, hi] = [Math.log10(2), Math.log10(5000)];
  const y = (v) => m.top + plotH - ((Math.log10(v) - lo) / (hi - lo)) * plotH;
  const order = ["gotenberg", "browserless", "weasyprint", "react-pdf", "dompdf", "jspdf", "pressjet-html", "pressjet"];
  const color = (id) => (id === "pressjet" ? "#ff6038" : id === "pressjet-html" ? "#ffb199" : "#8fa39b");
  const ms = (v) => (v >= 1000 ? fmt(v / 1000, 2) + " s" : v >= 100 ? Math.round(v) + " ms" : fmt(v, 1) + " ms");
  const series = order.map((id) => ({
    id,
    name: engines[id].name,
    points: sizes.map((size) => rows.find((row) => row.engine === id && row.rows === size).median_latency_ms),
  }));

  // Spread the end labels so they never overlap, keeping them as close to their line as possible.
  const gap = narrow ? 15 : 18;
  const labels = series.map((s) => ({ s, y: y(s.points[2]) })).sort((a, b) => a.y - b.y);
  for (let i = 1; i < labels.length; i++) labels[i].y = Math.max(labels[i].y, labels[i - 1].y + gap);
  const overflow = labels.at(-1).y - (m.top + plotH);
  if (overflow > 0) for (const label of labels) label.y -= overflow;
  for (let i = labels.length - 2; i >= 0; i--) labels[i].y = Math.min(labels[i].y, labels[i + 1].y - gap);

  let svg = `<svg class="lines-chart" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" role="img" aria-labelledby="lines-title lines-desc"><title id="lines-title">Median time by invoice size</title><desc id="lines-desc">Log scale from 1 to 500 invoice items. ${series
    .map((s) => `${s.name}: ${s.points.map(ms).join(", ")}`)
    .join("; ")}.</desc>`;
  const ticks = [[2, ""], [10, "10 ms"], [100, "100 ms"], [1000, "1 s"], [5000, "5 s"]];
  for (const [v, text] of ticks) {
    svg += `<line class="grid" x1="${m.left}" x2="${m.left + plotW}" y1="${y(v)}" y2="${y(v)}"/>`;
    if (text) svg += `<text class="axis" x="${m.left - 12}" y="${y(v) + 4}" text-anchor="end">${text}</text>`;
  }
  for (const v of [20, 50, 200, 500, 2000]) svg += `<line class="grid minor" x1="${m.left}" x2="${m.left + plotW}" y1="${y(v)}" y2="${y(v)}"/>`;
  sizes.forEach((size, i) => {
    svg += `<line class="guide" x1="${x(i)}" x2="${x(i)}" y1="${m.top}" y2="${m.top + plotH}"/>`;
    svg += `<text class="axis" x="${x(i)}" y="${height - 16}" text-anchor="${i === 0 ? "start" : i === 2 ? "end" : "middle"}">${narrow && i < 2 ? size : size === 1 ? "1 item" : size + " items"}</text>`;
  });
  for (const s of series) {
    const hot = s.id.startsWith("pressjet");
    const label = labels.find((l) => l.s === s);
    const endX = x(2);
    svg += `<g class="series${hot ? " hot" : ""}" tabindex="0" aria-label="${s.name}">`;
    svg += `<polyline points="${s.points.map((v, i) => x(i) + "," + y(v).toFixed(1)).join(" ")}" stroke="${color(s.id)}" stroke-width="${hot ? 3 : 1.75}"/>`;
    svg += `<polyline class="hit" points="${s.points.map((v, i) => x(i) + "," + y(v).toFixed(1)).join(" ")}"/>`;
    s.points.forEach((v, i) => {
      svg += `<circle cx="${x(i)}" cy="${y(v).toFixed(1)}" r="${hot ? 4.5 : 3.5}" fill="${color(s.id)}"><title>${s.name}, ${sizes[i] === 1 ? "1 item" : sizes[i] + " items"}: ${fmt(v)} ms</title></circle>`;
      svg += `<text class="point-value" x="${x(i)}" y="${(y(v) - 10).toFixed(1)}" text-anchor="${i === 0 ? "start" : i === 2 ? "end" : "middle"}">${ms(v)}</text>`;
    });
    svg += `<path class="leader" d="M${endX + 6},${y(s.points[2]).toFixed(1)} L${endX + 14},${label.y.toFixed(1)}"/>`;
    svg += `<text class="end-label" x="${endX + 18}" y="${(label.y + 4).toFixed(1)}" fill="${hot ? color(s.id) : "#c8d2cd"}"><tspan class="name">${s.name}</tspan>${narrow ? "" : `<tspan class="value" dx="8">${ms(s.points[2])}</tspan>`}</text>`;
    svg += `</g>`;
  }
  target.innerHTML = svg + "</svg>";
}

async function benchmarks() {
  const tabs = $("#metric-tabs");
  if (!tabs) return;
  const rows = parseCsv(await readAsset("service-benchmark-summary.csv", "text"));
  const at500 = rows.filter((row) => row.rows === 500);
  const metrics = {
    time: ["median_latency_ms", "ms", "Median time per invoice", "HTTP round trip with PDF download · lower is better"],
    cpu: ["median_cpu_ms", "ms", "CPU time per invoice", "Processor time spent per request · lower is better"],
    ram: ["median_peak_sampled_mib", "MiB", "Peak memory while rendering", "Highest sampled RAM per engine · lower is better"],
    scale: [null, "ms", "Time as the invoice grows", "1, 100 and 500 items · log scale · lower is better"],
  };
  const show = (metric) => {
    const [key, unit, title, sub] = metrics[metric];
    $("#chart-title").textContent = title;
    $("#chart-sub").textContent = sub;
    $("#bars").hidden = !key;
    $("#lines").hidden = !!key;
    if (key) barRows($("#bars"), at500, key, unit, metric === "ram");
    else scalingChart($("#lines"), rows);
  };
  new ResizeObserver(() => {
    if (!$("#lines").hidden) scalingChart($("#lines"), rows);
  }).observe($("#lines").parentElement);
  tabs.hidden = false;
  const buttons = [...tabs.querySelectorAll("button")];
  for (const button of buttons) {
    button.addEventListener("click", () => {
      for (const other of buttons) other.setAttribute("aria-selected", String(other === button));
      show(button.dataset.metric);
    });
  }
}

// ---------------------------------------------------------------- Gauge
function drawTicks(group, fraction, animate) {
  const n = 41;
  group.replaceChildren();
  for (let i = 0; i < n; i++) {
    const f = i / (n - 1);
    const a = Math.PI - f * Math.PI;
    const major = i % 5 === 0;
    const r1 = major ? 112 : 118;
    const line = document.createElementNS(svgNS, "line");
    line.setAttribute("x1", (160 + r1 * Math.cos(a)).toFixed(1));
    line.setAttribute("y1", (160 - r1 * Math.sin(a)).toFixed(1));
    line.setAttribute("x2", (160 + 132 * Math.cos(a)).toFixed(1));
    line.setAttribute("y2", (160 - 132 * Math.sin(a)).toFixed(1));
    line.setAttribute("stroke", f <= fraction ? (f > 0.8 ? "#ffb199" : "#ff6038") : "#22372f");
    line.setAttribute("stroke-width", major ? 3 : 2);
    line.setAttribute("stroke-linecap", "round");
    if (animate) line.style.animation = `pj-tick 3.2s ease-out ${(f * 1.4).toFixed(2)}s infinite both`;
    group.append(line);
  }
}

async function demoGauge() {
  const svg = $(".demo-gauge");
  if (!svg) return;
  const http = await readAsset("invoice-batch-http.json");
  const ours = http.pages["200"]["Pressjet JSON"].median_ms;
  const g = document.createElementNS(svgNS, "g");
  drawTicks(g, 0.93, true);
  for (const line of g.children) line.setAttribute("stroke", "#ff6038");
  svg.append(g);
  svg.insertAdjacentHTML(
    "beforeend",
    `<path d="M 52 160 A 108 108 0 0 1 268 160" fill="none" stroke="#2f4a41"/><text x="160" y="132" text-anchor="middle" fill="#f2efe6" font-size="34" font-weight="600" font-family="Geist Mono, monospace">${ours.toFixed(1)}</text><text x="160" y="152" text-anchor="middle" fill="#9fb0a9" font-size="11" font-family="Geist Mono, monospace" letter-spacing="2">MS · 200 PAGES</text>`,
  );
}

// ---------------------------------------------------------------- Agents
// bench/agents/results/2026-11-29-phase2/README.md: means over 20 sessions per side.
const agentStudy = {
  claude: {
    base: [2441, 19.9],
    pj: [1497, 14.1],
    stats: [
      ["Output tokens", "−38.7%", "2,441 → 1,497 per export"],
      ["Session time", "−29.0%", "19.9 s → 14.1 s"],
      ["Total input", "−11.7%", "120,178 → 106,155 tokens"],
      ["PDFs passing", "20/20", "Every PressJet PDF passed its checks"],
    ],
    tasks: [["Invoice", 15, 39, 28], ["Report", 1, 47, 38], ["Data sheet", 22, 47, 36], ["Contract", 9, 20, 13]],
  },
  codex: {
    base: [2178, 51.9],
    pj: [1028, 28.5],
    stats: [
      ["Output tokens", "−52.8%", "2,178 → 1,028 per export"],
      ["Session time", "−45.0%", "51.9 s → 28.5 s"],
      ["Total input", "−37.5%", "139,288 → 86,998 tokens"],
      ["PDFs passing", "20/20", "Default workflow: 19/20"],
    ],
    tasks: [["Invoice", 45, 62, 54], ["Report", 44, 55, 47], ["Data sheet", 21, 46, 38], ["Contract", 34, 43, 36]],
  },
};

function agents() {
  const tabs = $("#agent-tabs");
  if (!tabs) return;
  let agent = "claude";
  let measure = "out";
  const restart = () => {
    const race = $("#race");
    race.replaceWith(race.cloneNode(true));
  };
  const renderTasks = () => {
    const column = { in: 1, out: 2, time: 3 }[measure];
    $("#task-bars").innerHTML = agentStudy[agent].tasks
      .map((task) => `<div class="task"><b>${task[0]}</b><span class="alone"></span><span class="lbl">alone</span><span class="with" style="width:${100 - task[column]}%"></span><span class="delta">−${task[column]}%</span></div>`)
      .join("");
  };
  const renderAgent = () => {
    const study = agentStudy[agent];
    const set = (key, value) => (document.querySelector(`[data-k="${key}"]`).textContent = value);
    set("base-tokens", study.base[0].toLocaleString("en-US"));
    set("base-time", study.base[1] + " s");
    set("pj-tokens", study.pj[0].toLocaleString("en-US"));
    set("pj-time", study.pj[1] + " s");
    document.querySelector('[data-k="pj-tokens-bar"]').style.width = Math.round((study.pj[0] / study.base[0]) * 100) + "%";
    document.querySelector('[data-k="pj-time-bar"]').style.width = Math.round((study.pj[1] / study.base[1]) * 100) + "%";
    $("#agent-stats").innerHTML = study.stats
      .map(([label, big, detail]) => `<div class="stat"><span class="label">${label}</span><span class="big">${big}</span><span class="detail">${detail}</span></div>`)
      .join("");
    renderTasks();
    restart();
  };
  const wire = (list, attribute, apply) => {
    const buttons = [...list.querySelectorAll("button")];
    for (const button of buttons)
      button.addEventListener("click", () => {
        for (const other of buttons) other.setAttribute("aria-selected", String(other === button));
        apply(button.dataset[attribute]);
      });
  };
  wire(tabs, "agent", (value) => {
    agent = value;
    renderAgent();
  });
  wire($("#task-tabs"), "task", (value) => {
    measure = value;
    renderTasks();
  });
  $("#replay").addEventListener("click", restart);
}

// ---------------------------------------------------------------- Playground
async function playground() {
  const renderButton = $("#render");
  if (!renderButton) return;
  const [examples, invoices, http] = await Promise.all([
    readAsset("examples.json"),
    readAsset("invoices.json"),
    readAsset("invoice-batch-http.json"),
  ]);
  const invoice = examples.find((example) => example.kind === "invoice");
  $("#html-source").value = invoices.html.body.html;
  $("#json-source").value = JSON.stringify(invoice.input, null, 2);
  const source = tabGroup(document.querySelector('[data-tabs="source"]'));

  let uploaded = null;
  const file = $("#file");
  const drop = $("#drop");
  const accept = async (picked) => {
    if (!picked) return;
    if (picked.size > 2 * 1024 * 1024) {
      $("#caption").textContent = "That file is over 2 MB. Try a smaller invoice.";
      return;
    }
    uploaded = { name: picked.name, html: await picked.text() };
    $("#file-name").textContent = picked.name;
    $("#file-size").textContent = (picked.size / 1024).toFixed(1) + " KB · HTML";
    drop.hidden = true;
    $("#file-ready").hidden = false;
  };
  file.addEventListener("change", () => accept(file.files[0]));
  drop.addEventListener("dragover", (event) => {
    event.preventDefault();
    drop.classList.add("over");
  });
  drop.addEventListener("dragleave", () => drop.classList.remove("over"));
  drop.addEventListener("drop", (event) => {
    event.preventDefault();
    drop.classList.remove("over");
    accept(event.dataTransfer.files[0]);
  });
  $("#file-change").addEventListener("click", () => {
    uploaded = null;
    file.value = "";
    drop.hidden = false;
    $("#file-ready").hidden = true;
    file.click();
  });

  let pages = 20;
  const radios = [...document.querySelectorAll("#batch button")];
  for (const radio of radios)
    radio.addEventListener("click", () => {
      for (const other of radios) other.setAttribute("aria-checked", String(other === radio));
      pages = Number(radio.dataset.pages);
    });

  const ticks = $("#ticks");
  const needle = $("#needle");
  const setGauge = (fraction) => {
    drawTicks(ticks, fraction, false);
    needle.style.transform = `rotate(${-90 + fraction * 180}deg)`;
  };
  setGauge(0);

  let lastUrl;
  renderButton.addEventListener("click", async () => {
    const label = renderButton.querySelector("span");
    renderButton.disabled = true;
    label.textContent = "Rendering…";
    $("#clock-state").textContent = "RENDERING";
    $("#vs").hidden = true;
    $("#result-actions").hidden = true;
    $("#progress").hidden = false;
    const bar = $("#progress i");
    bar.style.width = "0";
    $("#caption").textContent = `Rendering ${pages} pages in your browser…`;
    const started = performance.now();
    let sweep = 0;
    const timer = setInterval(() => {
      sweep = Math.min(0.9, sweep + 0.04);
      setGauge(sweep);
      bar.style.width = sweep * 100 + "%";
      $("#readout").textContent = (performance.now() - started).toFixed(1);
    }, 60);
    try {
      let request;
      const mode = source.value;
      if (mode === "json") {
        const input = JSON.parse($("#json-source").value);
        request = { invoiceBatch: { pages, sample: { ...invoice, input }, logo: await readAsset("invoice-batch-mark.json") } };
      } else {
        const html = mode === "upload" ? uploaded?.html ?? invoices.html.body.html : $("#html-source").value;
        request = { html: batchHtml(html, pages) };
      }
      const { pdf, elapsed } = await renderOnDevice(request);
      clearInterval(timer);
      const fraction = pagesPerSecondFraction(pages, elapsed);
      setGauge(fraction);
      bar.style.width = "100%";
      $("#readout").textContent = elapsed.toFixed(1);
      $("#clock-state").textContent = "DONE";
      const server = http.pages[String(pages)];
      const ours = server["Pressjet JSON"].median_ms;
      const theirs = server["Gotenberg HTML"].median_ms;
      $("#caption").textContent = `${pages} pages rendered in your browser in ${fmt(elapsed, 1)} ms of engine time.`;
      const max = Math.max(elapsed, ours, theirs);
      $("#vs-you").style.width = Math.max(3, (elapsed / max) * 100) + "%";
      $("#vs-pj").style.width = Math.max(3, (ours / max) * 100) + "%";
      $("#vs-you-ms").textContent = fmt(elapsed, 1) + " ms";
      $("#vs-pj-ms").textContent = fmt(ours, 1) + " ms";
      $("#vs-them-ms").textContent = fmt(theirs, 1) + " ms";
      $("#vs").hidden = false;
      if (lastUrl) URL.revokeObjectURL(lastUrl);
      lastUrl = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
      $("#open-pdf").href = lastUrl;
      $("#result-actions").hidden = false;
      $("#sample-kicker").textContent = `Your PDF · ${pages} pages in ${fmt(elapsed, 1)} ms`;
      $("#sample-badge").textContent = `${pages} pages · ${fmt(elapsed, 1)} ms`;
      label.textContent = "Render again";
    } catch (error) {
      clearInterval(timer);
      setGauge(0);
      $("#clock-state").textContent = "ERROR";
      $("#caption").textContent =
        error instanceof SyntaxError
          ? "The JSON is not valid: " + error.message
          : /node budget/.test(error.message)
            ? `This HTML repeated ${pages} times has more elements than the browser build accepts. Try the 20-page batch, or JSON for 200 pages.`
            : error.message;
      label.textContent = "Render PDF";
    } finally {
      $("#progress").hidden = true;
      renderButton.disabled = false;
    }
  });
  $("#download").addEventListener("click", () => {
    const a = document.createElement("a");
    a.href = lastUrl;
    a.download = `pressjet-batch-${pages}.pdf`;
    document.body.append(a);
    a.click();
    a.remove();
  });
}

if ($("#metric-tabs")) {
  for (const task of [benchmarks, demoGauge, agents, playground]) {
    Promise.resolve()
      .then(task)
      .catch((error) => console.error(error));
  }
}
