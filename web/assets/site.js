// Home page: benchmark chart, agent study, and the in-browser render playground.
// Every figure comes from the published data files in this folder.
import { tabGroup } from "./common.js";
import { renderOnDevice, batchHtml, pagesPerSecondFraction } from "./render.js";
import { barRows, engines, fmt, parseCsv, readAsset } from "./bench.js";

const $ = (selector) => document.querySelector(selector);
const svgNS = "http://www.w3.org/2000/svg";

// ---------------------------------------------------------------- Benchmarks
// Scaling chart: median time against invoice size on a log scale. Sized to its container so
// text stays legible on phones; a crosshair tooltip lists every renderer at each size.
function scalingChart(target, rows) {
  const width = Math.max(320, target.clientWidth);
  const narrow = width < 640;
  const height = narrow ? 360 : 440;
  const m = { top: 28, right: narrow ? 112 : 200, bottom: 44, left: narrow ? 46 : 62 };
  const plotW = width - m.left - m.right;
  const plotH = height - m.top - m.bottom;
  const sizes = [1, 100, 500];
  const x = (i) => m.left + (plotW * i) / (sizes.length - 1);
  const [lo, hi] = [Math.log10(2), Math.log10(5000)];
  const y = (v) => m.top + plotH - ((Math.log10(v) - lo) / (hi - lo)) * plotH;
  const ms = (v) => (v >= 1000 ? fmt(v / 1000, 2) + " s" : v >= 100 ? Math.round(v) + " ms" : fmt(v, 1) + " ms");
  const order = ["gotenberg", "browserless", "weasyprint", "react-pdf", "dompdf", "jspdf", "pressjet-html", "pressjet"];
  const series = order.map((id) => ({
    id,
    name: engines[id].name,
    hot: id.startsWith("pressjet"),
    points: sizes.map((size) => rows.find((row) => row.engine === id && row.rows === size).median_latency_ms),
  }));
  const coords = (s) => s.points.map((v, i) => [x(i), y(v)]);
  // Smooth curve through the points (Catmull-Rom as cubic Bézier).
  const curve = (pts) => {
    let d = `M${pts[0][0]},${pts[0][1].toFixed(1)}`;
    for (let i = 0; i < pts.length - 1; i++) {
      const [p0, p1, p2, p3] = [pts[i - 1] ?? pts[i], pts[i], pts[i + 1], pts[i + 2] ?? pts[i + 1]];
      const c1 = [p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6];
      const c2 = [p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6];
      d += ` C${c1[0].toFixed(1)},${c1[1].toFixed(1)} ${c2[0].toFixed(1)},${c2[1].toFixed(1)} ${p2[0]},${p2[1].toFixed(1)}`;
    }
    return d;
  };

  // End labels, spread so they never overlap.
  const gap = narrow ? 20 : 24;
  const labels = series.map((s) => ({ s, y: y(s.points[2]) })).sort((a, b) => a.y - b.y);
  for (let i = 1; i < labels.length; i++) labels[i].y = Math.max(labels[i].y, labels[i - 1].y + gap);
  const overflow = labels.at(-1).y - (m.top + plotH);
  if (overflow > 0) for (const label of labels) label.y -= overflow;
  for (let i = labels.length - 2; i >= 0; i--) labels[i].y = Math.min(labels[i].y, labels[i + 1].y - gap);

  const pj = series.find((s) => s.id === "pressjet");
  const slowest = series.reduce((a, b) => (b.points[2] > a.points[2] ? b : a));
  const factor = (slowest.points[2] / pj.points[2]).toFixed(1);

  let svg = `<svg class="lines-chart" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" role="img" aria-labelledby="lines-title lines-desc"><title id="lines-title">Median time by invoice size</title><desc id="lines-desc">Log scale from 1 to 500 invoice items. ${series
    .map((s) => `${s.name}: ${s.points.map(ms).join(", ")}`)
    .join("; ")}.</desc>
  <defs>
    <linearGradient id="g-pj" x1="0" x2="1"><stop offset="0" stop-color="#ffb199"/><stop offset=".55" stop-color="#ff7a4d"/><stop offset="1" stop-color="#ff4b2b"/></linearGradient>
    <linearGradient id="g-pj-area" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="#ff6038" stop-opacity=".28"/><stop offset="1" stop-color="#ff6038" stop-opacity="0"/></linearGradient>
    <linearGradient id="g-other" x1="0" x2="1"><stop offset="0" stop-color="#8fa39b" stop-opacity=".25"/><stop offset="1" stop-color="#b9c6c0" stop-opacity=".85"/></linearGradient>
    <filter id="f-glow" x="-20%" y="-50%" width="140%" height="200%"><feGaussianBlur stdDeviation="5" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter>
    <clipPath id="c-plot"><rect x="${m.left}" y="${m.top - 8}" width="${plotW + 8}" height="${plotH + 8}"/></clipPath>
  </defs>
`;
  for (const [v, text] of [[10, "10 ms"], [100, "100 ms"], [1000, "1 s"], [5000, "5 s"]]) {
    svg += `<line class="grid" x1="${m.left}" x2="${m.left + plotW}" y1="${y(v)}" y2="${y(v)}"/><text class="axis" x="${m.left - 12}" y="${y(v) + 4}" text-anchor="end">${text}</text>`;
  }
  sizes.forEach((size, i) => {
    svg += `<text class="axis" x="${x(i)}" y="${height - 14}" text-anchor="${i === 0 ? "start" : i === 2 ? "end" : "middle"}">${narrow && i < 2 ? size : size === 1 ? "1 item" : size + " items"}</text>`;
  });
  svg += `<line class="crosshair" x1="0" x2="0" y1="${m.top}" y2="${m.top + plotH}" opacity="0"/>`;
  svg += `<g clip-path="url(#c-plot)">`;
  const area = coords(pj);
  svg += `<path class="area" d="${curve(area)} L${x(2)},${m.top + plotH} L${x(0)},${m.top + plotH} Z" fill="url(#g-pj-area)"/>`;
  for (const s of series) {
    const stroke = s.id === "pressjet" ? "url(#g-pj)" : s.id === "pressjet-html" ? "#ffb199" : "url(#g-other)";
    svg += `<g class="series${s.hot ? " hot" : ""}" data-id="${s.id}"><path class="line" pathLength="1" d="${curve(coords(s))}" stroke="${stroke}" stroke-width="${s.id === "pressjet" ? 4 : s.hot ? 2.5 : 1.6}"${s.id === "pressjet" ? ' filter="url(#f-glow)"' : ""}/>`;
    coords(s).forEach(([cx, cy]) => {
      svg += `<circle cx="${cx}" cy="${cy.toFixed(1)}" r="${s.id === "pressjet" ? 5 : s.hot ? 4 : 3}" class="dot" style="--c:${s.id === "pressjet" ? "#ff6038" : s.id === "pressjet-html" ? "#ffb199" : "#b9c6c0"}"/>`;
    });
    svg += `</g>`;
  }
  svg += `</g>`;
  // Callout: how far apart the fastest and slowest renderers are at 500 items.
  const bx = x(2) - (narrow ? 22 : 34);
  const [y1, y2] = [y(slowest.points[2]), y(pj.points[2])];
  const cw = narrow ? 104 : 132;
  const ch = narrow ? 44 : 52;
  const cy = (y1 + y2) / 2;
  svg += `<g class="callout"><path d="M${bx + 6},${y1} H${bx} V${y2} H${bx + 6}"/><path d="M${bx},${cy} H${bx - 10}"/><rect x="${bx - 10 - cw}" y="${cy - ch / 2}" width="${cw}" height="${ch}" rx="14"/><text x="${bx - 10 - cw / 2}" y="${cy - (narrow ? 2 : 3)}" text-anchor="middle"><tspan class="big">${factor}×</tspan><tspan x="${bx - 10 - cw / 2}" dy="${narrow ? 15 : 18}">faster than ${slowest.name}</tspan></text></g>`;
  for (const { s, y: ly } of labels) {
    const cy = y(s.points[2]);
    const text = narrow ? s.name : `${s.name}  ${ms(s.points[2])}`;
    const w = text.length * (narrow ? 6.4 : 7.1) + 20;
    svg += `<g class="pill${s.id === "pressjet" ? " pj" : s.id === "pressjet-html" ? " pjh" : ""}" data-id="${s.id}"><path class="leader" d="M${x(2) + 6},${cy.toFixed(1)} C${x(2) + 14},${cy.toFixed(1)} ${x(2) + 8},${ly.toFixed(1)} ${x(2) + 16},${ly.toFixed(1)}"/><rect x="${x(2) + 16}" y="${(ly - 10).toFixed(1)}" width="${w.toFixed(0)}" height="20" rx="10"/><text x="${x(2) + 26}" y="${(ly + 4).toFixed(1)}">${narrow ? s.name : `<tspan class="name">${s.name}</tspan><tspan class="value" dx="8">${ms(s.points[2])}</tspan>`}</text></g>`;
  }
  svg += `<rect class="hover-zone" x="${m.left - 20}" y="${m.top}" width="${plotW + 40}" height="${plotH}" fill="transparent"/></svg>`;
  target.innerHTML = svg + `<div class="chart-tip" hidden></div>`;

  // Crosshair tooltip: snap to the nearest invoice size.
  const el = target.querySelector("svg");
  const tip = target.querySelector(".chart-tip");
  const cross = el.querySelector(".crosshair");
  const show = (i) => {
    cross.setAttribute("x1", x(i));
    cross.setAttribute("x2", x(i));
    cross.setAttribute("opacity", "1");
    const sorted = series.slice().sort((a, b) => a.points[i] - b.points[i]);
    tip.innerHTML =
      `<b>${sizes[i] === 1 ? "1 item" : sizes[i] + " items"}</b>` +
      sorted
        .map((s) => `<span class="${s.hot ? (s.id === "pressjet" ? "pj" : "pjh") : ""}"><i></i>${s.name}<em>${ms(s.points[i])}${s.id === "pressjet" ? "" : " · " + (s.points[i] / pj.points[i]).toFixed(1) + "×"}</em></span>`)
        .join("");
    tip.hidden = false;
    const left = Math.min(Math.max(x(i) - tip.offsetWidth / 2, 0), width - tip.offsetWidth);
    tip.style.left = left + "px";
  };
  el.querySelector(".hover-zone").addEventListener("pointermove", (event) => {
    const box = el.getBoundingClientRect();
    const px = event.clientX - box.left;
    show(Math.round(Math.min(2, Math.max(0, ((px - m.left) / plotW) * 2))));
  });
  el.querySelector(".hover-zone").addEventListener("pointerleave", () => {
    tip.hidden = true;
    cross.setAttribute("opacity", "0");
  });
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
  // The browser engine caps a document at 25,000 nodes: 200 HTML copies exceed it, JSON fits.
  const limitBatch = (mode) => {
    const big = document.querySelector('#batch [data-pages="200"]');
    const htmlSource = mode !== "json";
    big.disabled = htmlSource;
    $("#batch-note").hidden = !htmlSource;
    if (htmlSource && big.getAttribute("aria-checked") === "true") document.querySelector('#batch [data-pages="20"]').click();
  };
  const source = tabGroup(document.querySelector('[data-tabs="source"]'), (mode) => limitBatch(mode));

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
      $("#readout").textContent = "0.0";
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
