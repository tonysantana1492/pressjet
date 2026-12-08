// Home page: benchmark chart, agent study, and the in-browser render playground.
// Every figure comes from the published data files in this folder.
import { singleSelection, tabGroup } from "./common.js";
import { renderOnDevice } from "./render.js";
import { createEditor } from "./editor.js";
import { openPagePreview, pdfViewer } from "./playground-preview.js";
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
    if (!scale) {
      barRows($("#bars"), at(500), key, unit, metric === "ram");
      return annotate(at(500), key);
    }
    const data = at(size);
    barRows($("#bars"), data, key, unit, false, longest);
    const of = (id) => data.find((row) => row.engine === id).median_latency_ms;
    const items = size === 1 ? "1 item" : size + " items";
    $("#scale-insight").innerHTML = `With ${items}, PressJet JSON takes <b>${ms(of("pressjet"))}</b>. ${size === 1 ? `Gotenberg already takes ${ms(of("gotenberg"))} for a one-line invoice.` : `Gotenberg takes ${ms(of("gotenberg"))}, about the same as for a single item.`}`;
  };
  // A dimension line from PressJet's bar to Gotenberg's, and a hand-written "that's us".
  const annotate = (data, key) => {
    const list = $("#bars");
    const max = Math.max(...data.map((row) => row[key]));
    const ours = data.find((row) => row.engine === "pressjet")[key];
    const theirs = data.find((row) => row.engine === "gotenberg")[key];
    const row = document.createElement("li");
    row.className = "dim-row";
    row.setAttribute("aria-hidden", "true");
    row.innerHTML = `<span></span><span><i class="pj-dim" style="left:${(ours / max) * 100}%;width:${((theirs - ours) / max) * 100}%">${fmt(theirs / ours, 1)}×</i></span><span></span>`;
    list.prepend(row);
    const track = list.querySelector(".fill.pj")?.parentElement;
    if (track) {
      const note = document.createElement("span");
      note.className = "pj-ink us";
      note.setAttribute("aria-hidden", "true");
      note.style.setProperty("--w", Math.max(1.5, (ours / max) * 100) + "%");
      note.textContent = "← that's us";
      track.append(note);
    }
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
  show();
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
  drawTicks(g, 0.93, !matchMedia("(max-width: 759px), (prefers-reduced-motion: reduce)").matches);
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
  const sessions = new Map([...race.querySelectorAll(".race-term")].map((terminal) => [terminal, {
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
  const restart = playAgentRace($("#race"));
  const renderAgent = () => {
    const study = agentStudy[agent];
    const set = (key, value) => {
      const node = document.querySelector(`[data-k="${key}"]`);
      if (node) node.textContent = value;
    };
    set("base-tokens", study.base[0].toLocaleString("en-US"));
    set("base-time", study.base[1] + " s");
    set("pj-tokens", study.pj[0].toLocaleString("en-US"));
    set("pj-time", study.pj[1] + " s");
    set("pj-tokens-d", study.stats[0][1]);
    set("pj-time-d", study.stats[1][1]);
    const [, passed, note] = study.stats[3];
    const alone = note.match(/^Default workflow: (.+)$/);
    set("passing", `Every PressJet PDF passed its checks (${passed}).` + (alone ? ` The agent alone passed ${alone[1]}.` : ""));
    $("#task-bars").innerHTML = study.tasks
      .map((task) => `<b>${task[0]}</b><span class="rail"><i style="width:${100 - task[2]}%"></i></span><span class="d">−${task[2]}%</span>`)
      .join("");
    restart?.();
  };
  singleSelection(tabs, (button) => {
    agent = button.dataset.agent;
    renderAgent();
  }, { initialize: false });
}

// ---------------------------------------------------------------- Playground
// Pull a proof: render the visitor's invoice once, show the PDF and the engine's notes.
const proofFileLimitMiB = 3;
const proofFileLimitBytes = proofFileLimitMiB * 1024 * 1024;
const countPages = (pdf) => {
  const text = new TextDecoder("latin1").decode(pdf);
  return (text.match(/\/Type\s*\/Page(?![s\w])/g) ?? []).length || 1;
};
const escapeHtml = (text) =>
  String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

async function playground() {
  const renderButton = $("#render");
  if (!renderButton) return;
  const [examples, invoices] = await Promise.all([readAsset("examples.json"), readAsset("invoices.json")]);
  const invoice = examples.find((example) => example.kind === "invoice");
  $("#html-source").value = invoices.html.body.html;
  $("#json-source").value = JSON.stringify(invoice.input, null, 2);

  let uploaded = null;
  let fileState = "empty";
  let selection = 0;
  let rendering = false;
  const file = $("#file");
  const drop = $("#drop");
  const fileReady = $("#file-ready");
  const fileEmpty = $("#file-empty");
  const fileChange = $("#file-change");
  const fileStatus = $("#file-status");
  const useSample = $("#use-sample");
  const status = $("#caption");
  const label = renderButton.querySelector("span");
  $("#file-limit").textContent += ` · up to ${proofFileLimitMiB} MiB`;
  const sourceEditors = new Set();
  const source = tabGroup(document.querySelector('[data-tabs="source"]'), (language) => {
    updateControls(language);
    if (language === "upload" || matchMedia("(max-width: 759px), (pointer: coarse)").matches ||
        sourceEditors.has(language)) return;
    sourceEditors.add(language);
    createEditor($(`#${language}-source`), { language }).catch((error) => console.warn(error));
  });

  function updateControls(mode) {
    renderButton.disabled = rendering || (mode === "upload" && (fileState === "reading" || fileState === "error"));
    file.disabled = fileChange.disabled = useSample.disabled = rendering;
  }

  function setFileState(state, message = "") {
    fileState = state;
    fileReady.hidden = state !== "ready";
    fileEmpty.hidden = state === "ready";
    fileStatus.textContent = message;
    drop.classList.toggle("file-error", state === "error");
    fileStatus.classList.toggle("file-error", state === "error");
    updateControls(source.value);
  }

  const accept = async (picked) => {
    if (!picked || rendering) return;
    const id = ++selection;
    uploaded = null;
    clearPreview();
    status.textContent = "";
    label.textContent = "Pull the proof";
    if (!/\.html?$/i.test(picked.name) && picked.type !== "text/html") {
      setFileState("error", `“${picked.name}” isn't an HTML file. Choose an .html or .htm file.`);
      return;
    }
    if (picked.size > proofFileLimitBytes) {
      setFileState("error", `“${picked.name}” is over the ${proofFileLimitMiB} MiB limit. Choose a smaller HTML file.`);
      return;
    }
    setFileState("reading", `Reading “${picked.name}”…`);
    try {
      const html = await picked.text();
      if (id !== selection) return;
      if (!html.trim()) {
        setFileState("error", `“${picked.name}” is empty. Choose an HTML file with content.`);
        return;
      }
      uploaded = { name: picked.name, html };
      $("#file-name").textContent = picked.name;
      $("#file-size").textContent = picked.size >= 1024 * 1024
        ? (picked.size / (1024 * 1024)).toFixed(2) + " MiB"
        : (picked.size / 1024).toFixed(1) + " KiB";
      setFileState("ready", `“${picked.name}” is ready to render.`);
    } catch {
      if (id === selection) {
        setFileState("error", `Could not read “${picked.name}”. Choose the file again.`);
      }
    }
  };
  file.addEventListener("change", () => {
    const picked = file.files[0];
    file.value = "";
    void accept(picked);
  });
  drop.addEventListener("dragover", (event) => {
    event.preventDefault();
    if (!rendering) drop.classList.add("over");
  });
  drop.addEventListener("dragleave", () => drop.classList.remove("over"));
  drop.addEventListener("drop", (event) => {
    event.preventDefault();
    drop.classList.remove("over");
    accept(event.dataTransfer.files[0]);
  });
  fileChange.addEventListener("click", () => file.click());
  useSample.addEventListener("click", () => {
    if (rendering) return;
    selection += 1;
    uploaded = null;
    file.value = "";
    setFileState("empty");
    pull("sample");
  });

  const notes = $("#proof-notes");
  const initialNotes = notes.innerHTML;
  const arrow = '<svg width="48" height="34" viewBox="0 0 48 34" fill="none" stroke="#1f4fc9" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="flex:none"><path d="M46 26C32 28 16 22 6 9"/><path d="M4 20L5 8l12 0"/></svg>';
  const showNotes = (diagnostics) => {
    const list = (diagnostics ?? []).filter((item) => item && (item.message || item.code));
    if (!list.length) {
      notes.innerHTML = `<div class="note">${arrow}<div><span class="pj-ink clean" style="color:#1f7a4d">all clear ✓</span><span>PressJet read every part of this file.</span></div></div>`;
      return 0;
    }
    notes.innerHTML = list
      .slice(0, 4)
      .map((item) => {
        const title = String(item.code ?? "note").replace(/_/g, " ") + "?";
        const sentence = (text) => {
          const trimmed = String(text ?? "").trim();
          if (!trimmed) return "";
          const capital = trimmed[0].toUpperCase() + trimmed.slice(1);
          return /[.!?]$/.test(capital) ? capital : capital + ".";
        };
        const text = [sentence(item.message), sentence(item.fix)].filter(Boolean).join(" ");
        return `<div class="note">${arrow}<div><span class="pj-ink">${escapeHtml(title)}</span><span>${escapeHtml(text)}</span></div></div>`;
      })
      .join("");
    return list.length;
  };

  const previewSheet = $("#proof-preview");
  const wait = $("#proof-wait");
  const sample = $("#proof-sample");
  const actions = $("#result-actions");
  const pageControls = $("#proof-pages");
  const previous = $("#proof-prev");
  const next = $("#proof-next");
  let proofs = 0;
  let lastUrl;
  let preview;
  let pageCount = 0;
  let currentPage = 1;

  function showFacts(pages, marks) {
    const pageLabel = pages ? `<b>${pages}</b> page${pages === 1 ? "" : "s"}` : "<b>0</b> pages";
    $("#proof-facts").innerHTML = `<span>${pageLabel}</span><span><b>${marks}</b> mark${marks === 1 ? "" : "s"}</span><span><b>0</b> bytes uploaded</span>`;
  }

  function clearPreview(message = "Your proof lands here") {
    preview?.close();
    preview = undefined;
    if (lastUrl) URL.revokeObjectURL(lastUrl);
    lastUrl = undefined;
    actions.hidden = pageControls.hidden = true;
    $("#proof-stamp").hidden = true;
    wait.hidden = false;
    wait.textContent = message;
    sample.hidden = false;
    notes.innerHTML = initialNotes;
    showFacts(0, 0);
    pageCount = 0;
    currentPage = 1;
  }

  async function showPage(number) {
    const active = preview;
    if (!active) return false;
    previous.disabled = next.disabled = true;
    try {
      if (!await active.show(number) || active !== preview) return false;
      currentPage = number;
      previewSheet.hidden = false;
      wait.hidden = true;
      return true;
    } catch {
      if (active === preview && currentPage !== number) {
        status.textContent = "Could not preview that page. Open or download the PDF to see it.";
      }
      return false;
    } finally {
      if (active === preview) {
        $("#proof-page-number").textContent = `Page ${currentPage} of ${pageCount}`;
        previous.disabled = currentPage <= 1;
        next.disabled = currentPage >= pageCount;
        pageControls.hidden = pageCount < 2 || previewSheet.hidden;
      }
    }
  }

  previous.addEventListener("click", () => showPage(currentPage - 1));
  next.addEventListener("click", () => showPage(currentPage + 1));

  const pull = async (mode = source.value) => {
    if (renderButton.disabled) return;
    rendering = true;
    updateControls(source.value);
    clearPreview("Rendering your proof…");
    label.textContent = "Pulling…";
    status.textContent = "Rendering in your browser…";
    try {
      let request;
      if (mode === "json") request = { invoiceBatch: { pages: 1, sample: { ...invoice, input: JSON.parse($("#json-source").value) }, logo: await readAsset("invoice-batch-mark.json") } };
      else if (mode === "html") request = { html: $("#html-source").value };
      else if (mode === "upload" && uploaded) request = { html: uploaded.html };
      else request = { html: invoices.html.body.html };
      // Load the preview code while the worker renders. A failed preview leaves the PDF available.
      void pdfViewer().catch(() => {});
      const { pdf, elapsed, diagnostics } = await renderOnDevice(request);
      lastUrl = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
      sample.hidden = true;
      wait.textContent = "Preparing the PDF preview…";
      const marks = showNotes(diagnostics);
      $("#open-pdf").href = $("#download").href = lastUrl;
      $("#download").download = (mode === "upload" && uploaded?.name?.replace(/\.html?$/i, "") || "invoice") + ".pdf";
      actions.hidden = false;
      const elapsedLabel = fmt(elapsed, 1) + " ms";
      status.textContent = `Made in ${elapsedLabel} on your device.`;
      preview = openPagePreview(previewSheet, lastUrl, (pages) => {
        pageCount = pages;
        showFacts(pages, marks);
      }, { width: 1040, height: 1480 });
      if (await showPage(1)) {
        proofs += 1;
        $("#proof-stamp-no").textContent = "PROOF NO. " + proofs;
        $("#proof-stamp-ms").textContent = elapsedLabel;
        $("#proof-stamp").hidden = false;
      } else {
        preview.close();
        preview = undefined;
        showFacts(pageCount || countPages(pdf), marks);
        wait.textContent = "Preview unavailable. Open or download the PDF below.";
      }
      label.textContent = "Pull another proof";
    } catch (error) {
      // A render the engine refuses comes back as its diagnostics: show them as marks.
      let refused;
      try {
        refused = JSON.parse(error.message);
      } catch {}
      if (Array.isArray(refused) && refused.length) {
        const marks = showNotes(refused);
        showFacts(0, marks);
        status.textContent = `No proof yet: PressJet stopped on ${marks} problem${marks === 1 ? "" : "s"}. Fix ${marks === 1 ? "it" : "them"} and pull again.`;
      } else if (/^Render input exceeds \d+ bytes$/.test(error.message) && mode !== "json") {
        status.textContent = "This HTML is too large to render in the browser. Reduce embedded content or split the document and try again.";
      } else {
        status.textContent = error instanceof SyntaxError ? "The JSON is not valid: " + error.message : error.message;
      }
      wait.textContent = "Your proof lands here";
      label.textContent = "Pull the proof";
    } finally {
      rendering = false;
      updateControls(source.value);
    }
  };
  renderButton.addEventListener("click", () => pull());
}

if ($("#metric-tabs")) {
  for (const task of [benchmarks, demoGauge, agents, playground]) {
    Promise.resolve()
      .then(task)
      .catch((error) => console.error(error));
  }
}
