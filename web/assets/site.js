// Home page: benchmark chart, agent study, and the in-browser render playground.
// Every figure comes from the published data files in this folder.
import { singleSelection, tabGroup } from "./common.js";
import { renderOnDevice, batchHtml, pagesPerSecondFraction } from "./render.js";
import { createEditor } from "./editor.js";
import { barRows, fmt, parseCsv, readAsset } from "./bench.js";

const $ = (selector) => document.querySelector(selector);
const svgNS = "http://www.w3.org/2000/svg";

// ---------------------------------------------------------------- Benchmarks
async function benchmarks() {
  const tabs = $("#metric-tabs");
  if (!tabs) return;
  const rows = parseCsv(await readAsset("service-benchmark-summary.csv", "text"));
  const at = (size) => rows.filter((row) => row.rows === size);
  const metrics = {
    time: ["median_latency_ms", "ms", "Median time per invoice", "500-item invoice · HTTP round trip with PDF download · lower is better"],
    cpu: ["median_cpu_ms", "ms", "CPU time per invoice", "500-item invoice · processor time per request · lower is better"],
    ram: ["median_peak_sampled_mib", "MiB", "Peak memory while rendering", "500-item invoice · highest sampled RAM · lower is better"],
    scale: ["median_latency_ms", "ms", "Time as the invoice grows", "Pick an invoice size · every size uses the same scale · lower is better"],
  };
  // One scale for every size, so the bars visibly grow with the invoice.
  const longest = Math.max(...rows.map((row) => row.median_latency_ms));
  let metric = "time";
  let size = 1;
  const ms = (v) => (v >= 1000 ? fmt(v / 1000, 2) + " s" : fmt(v) + " ms");
  const show = () => {
    const [key, unit, title, sub] = metrics[metric];
    const scale = metric === "scale";
    $("#chart-title").textContent = title;
    $("#chart-sub").textContent = sub;
    $("#scale-controls").hidden = !scale;
    if (!scale) return barRows($("#bars"), at(500), key, unit, metric === "ram");
    const data = at(size);
    barRows($("#bars"), data, key, unit, false, longest);
    const of = (id) => data.find((row) => row.engine === id).median_latency_ms;
    const items = size === 1 ? "1 item" : size + " items";
    $("#scale-insight").innerHTML = `With ${items}, PressJet JSON takes <b>${ms(of("pressjet"))}</b>. ${size === 1 ? `Gotenberg already takes ${ms(of("gotenberg"))} for a one-line invoice.` : `Gotenberg takes ${ms(of("gotenberg"))}, about the same as for a single item.`}`;
  };
  tabs.hidden = false;
  singleSelection(tabs, (button) => {
    metric = button.dataset.metric;
    show();
  }, { initialize: false });
  singleSelection($("#scale-sizes"), (button) => {
    size = Number(button.dataset.size);
    show();
  }, { initialize: false });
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

function playAgentRace(race) {
  if (!window.IntersectionObserver || !Element.prototype.animate) return;

  const controls = $("#race-controls");
  const pause = $("#race-pause");
  const motion = matchMedia("(prefers-reduced-motion: reduce)");
  const sessions = new Map([...race.querySelectorAll(".term")].map((terminal) => [terminal, {
    visible: false,
    animations: [],
  }]));
  const lineDelay = 240;
  const lineInterval = 840;
  const lastLine = (count) => lineDelay + (count - 1) * lineInterval;
  const longest = Math.max(...[...sessions.keys()].map((terminal) => terminal.querySelectorAll("li").length));
  const duration = lastLine(longest) + 4000;
  let paused = false;

  const syncPlayback = () => {
    for (const { visible, animations } of sessions.values()) {
      const playing = visible && !paused && !document.hidden;
      for (const animation of animations) {
        if (playing && animation.playState !== "running") animation.play();
        if (!playing && animation.playState === "running") animation.pause();
      }
    }
    pause.textContent = paused ? "Resume animation" : "Pause animation";
  };
  const restart = () => {
    if (paused) return;
    for (const { animations } of sessions.values()) {
      for (const animation of animations) animation.currentTime = 0;
    }
    syncPlayback();
  };
  const syncMotion = () => {
    for (const [terminal, session] of sessions) {
      for (const animation of session.animations) animation.cancel();
      session.animations = [];
      if (motion.matches) continue;
      const animate = (node, frames) => {
        const animation = node.animate(frames, { duration, iterations: Infinity });
        animation.pause();
        animation.currentTime = 0;
        session.animations.push(animation);
      };
      const lines = [...terminal.querySelectorAll("li")];
      lines.forEach((line, index) => animate(line, [
        { opacity: 0, easing: "steps(1, end)" },
        { opacity: 1, offset: (lineDelay + index * lineInterval) / duration },
        { opacity: 1 },
      ]));
      for (const meter of terminal.querySelectorAll(".rail i")) {
        animate(meter, [
          { transform: "scaleX(0)" },
          { transform: "scaleX(1)", offset: lastLine(lines.length) / duration },
          { transform: "scaleX(1)" },
        ]);
      }
    }
    controls.hidden = motion.matches;
    syncPlayback();
  };
  const threshold = 0.3;
  const observer = new IntersectionObserver((entries) => {
    for (const { target, intersectionRatio } of entries) {
      sessions.get(target).visible = intersectionRatio >= threshold;
    }
    syncPlayback();
  }, { threshold });
  for (const terminal of sessions.keys()) observer.observe(terminal);
  pause.addEventListener("click", () => {
    paused = !paused;
    syncPlayback();
  });
  $("#replay").addEventListener("click", () => {
    paused = false;
    restart();
  });
  motion.addEventListener("change", syncMotion);
  document.addEventListener("visibilitychange", syncPlayback);
  syncMotion();
  return restart;
}

function agents() {
  const tabs = $("#agent-tabs");
  if (!tabs) return;
  let agent = "claude";
  let measure = "out";
  const restart = playAgentRace($("#race"));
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
    restart?.();
  };
  singleSelection(tabs, (button) => {
    agent = button.dataset.agent;
    renderAgent();
  }, { initialize: false });
  singleSelection($("#task-tabs"), (button) => {
    measure = button.dataset.task;
    renderTasks();
  }, { initialize: false });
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
  for (const [id, language] of [["#html-source", "html"], ["#json-source", "json"]]) {
    createEditor($(id), { language }).catch((error) => console.warn(error));
  }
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
  singleSelection($("#batch"), (button) => {
    pages = Number(button.dataset.pages);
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
    const renderPages = pages;
    renderButton.disabled = true;
    label.textContent = "Rendering…";
    $("#clock-state").textContent = "RENDERING";
    $("#vs").hidden = true;
    $("#result-actions").hidden = true;
    $("#progress").hidden = false;
    const bar = $("#progress i");
    bar.style.width = "0";
    $("#caption").textContent = `Rendering ${renderPages} pages in your browser…`;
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
        request = { invoiceBatch: { pages: renderPages, sample: { ...invoice, input }, logo: await readAsset("invoice-batch-mark.json") } };
      } else {
        const html = mode === "upload" ? uploaded?.html ?? invoices.html.body.html : $("#html-source").value;
        request = { html: batchHtml(html, renderPages) };
      }
      const { pdf, elapsed } = await renderOnDevice(request);
      clearInterval(timer);
      const fraction = pagesPerSecondFraction(renderPages, elapsed);
      setGauge(fraction);
      bar.style.width = "100%";
      $("#readout").textContent = elapsed.toFixed(1);
      $("#clock-state").textContent = "DONE";
      const server = http.pages[String(renderPages)];
      const ours = server["Pressjet JSON"].median_ms;
      const theirs = server["Gotenberg HTML"].median_ms;
      $("#caption").textContent = `${renderPages} pages rendered in your browser in ${fmt(elapsed, 1)} ms of engine time.`;
      const max = Math.max(elapsed, ours, theirs);
      $("#vs-you").style.width = Math.max(3, (elapsed / max) * 100) + "%";
      $("#vs-pj").style.width = Math.max(3, (ours / max) * 100) + "%";
      $("#vs-you-ms").textContent = fmt(elapsed, 1) + " ms";
      $("#vs-pj-ms").textContent = fmt(ours, 1) + " ms";
      $("#vs-them-ms").textContent = fmt(theirs, 1) + " ms";
      $("#vs").hidden = false;
      if (lastUrl) URL.revokeObjectURL(lastUrl);
      lastUrl = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
      $("#open-pdf").href = $("#download").href = lastUrl;
      $("#download").download = "pressjet-batch-" + renderPages + ".pdf";
      $("#result-actions").hidden = false;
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
            ? `This HTML repeated ${renderPages} times has more elements than the browser build accepts. Try the 20-page batch, or JSON for 200 pages.`
            : error.message;
      label.textContent = "Render PDF";
    } finally {
      $("#progress").hidden = true;
      renderButton.disabled = false;
    }
  });

}

if ($("#metric-tabs")) {
  for (const task of [benchmarks, demoGauge, agents, playground]) {
    Promise.resolve()
      .then(task)
      .catch((error) => console.error(error));
  }
}
