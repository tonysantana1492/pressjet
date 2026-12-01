import { updateCode } from "./code.js";
import { prepareInvoiceData } from "./invoice-data.js";

async function readAsset(name, type = "json") {
  const response = await fetch(new URL(name, import.meta.url));
  if (!response.ok) throw new Error("Could not load " + name);
  return response[type]();
}
const [examples, invoiceBenchmark, invoice, footprint, csv] = await Promise.all(
  [
    readAsset("examples.json"),
    readAsset("invoice-batch-metrics.json"),
    readAsset("invoices.json"),
    readAsset("image-sizes.json"),
    readAsset("service-benchmark-summary.csv", "text"),
  ],
);
const metrics = invoiceBenchmark.measurements;
const [header, ...records] = csv.trim().split(/\r?\n/);
const columns = header.split(",");
const serviceRows = records.map((line) =>
  Object.fromEntries(
    line
      .split(",")
      .map((v, i) => [columns[i], columns[i] === "engine" ? v : Number(v)]),
  ),
);
function downloadFile(url, filename) {
  const a = document.createElement("a");
  a.download = filename;
  a.href = url;
  document.body.append(a);
  a.click();
  a.remove();
}
const $ = (s) => document.querySelector(s);
let active,
  busy = false;
const make = (tag, text) => {
  const e = document.createElement(tag);
  if (text !== undefined) e.textContent = text;
  return e;
};
function save(blob, name) {
  const u = URL.createObjectURL(blob),
    a = make("a");
  a.href = u;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(u), 10000);
}
const saveJSON = (v, n) =>
  save(new Blob([JSON.stringify(v, null, 2)], { type: "application/json" }), n);
function previewDoc(el, d) {
  el.replaceChildren();
  el.append(make("h3", d.title), make("p", d.intro));
  d.sections.forEach((s) => {
    const row = make("div");
    row.append(make("h4", s.label), make("p", s.example));
    el.append(row);
  });
}
function selectSample(i) {
  if (busy) return;
  active = examples[i];
  $("#brief").value = active.prompt;
  $("#live-data").value = JSON.stringify(active.input ?? active.data, null, 2);
  $("#sheet").className = "sheet";
  const images = active.images ?? [active.image];
  const navigation = $("#preview-pages");
  navigation.replaceChildren();
  const showPage = (index) => {
    const image = make("img");
    image.src = images[index];
    image.alt = active.name + " · Page " + (index + 1);
    const proof = make("a");
    proof.href = images[index];
    proof.target = "_blank";
    proof.rel = "noopener";
    proof.setAttribute("aria-label", "Open full-size preview of " + image.alt);
    proof.append(image);
    $("#sheet").replaceChildren(proof);
    $("#previewLabel").textContent =
      "Native PDF / A4 · " + (index + 1) + " of " + images.length;
    for (const [page, button] of Array.from(navigation.children).entries()) {
      button.setAttribute("aria-pressed", String(page === index));
    }
  };
  if (images.length > 1) {
    for (const [index] of images.entries()) {
      const button = make("button", "Page " + (index + 1));
      button.type = "button";
      button.className = "pill";
      button.onclick = () => showPage(index);
      navigation.append(button);
    }
  }
  showPage(0);
  $("#pdf").textContent = "Download sample PDF ↓";
  updateCode($("#code"), JSON.stringify(active.template, null, 2), "json");
  $("#invoice-data-note").hidden = active.kind !== "invoice";
  $("#status").textContent =
    active.kind === "invoice"
      ? "Edit quantities, prices, tax or deposit. Pressjet recalculates the balance when you render."
      : "Edit the sample data or draft a template with your browser's local model.";
  [...$("#samples").children].forEach((b, j) =>
    b.setAttribute("aria-pressed", String(i === j)),
  );
}
examples.forEach((s, i) => {
  const b = make("button", s.name);
  b.className = "pill";
  b.type = "button";
  b.onclick = () => selectSample(i);
  $("#samples").append(b);
});
selectSample(0);
$("#pdf").onclick = () => {
  if (active.pdf) {
    downloadFile(active.pdf, active.name + ".pdf");
  } else $("#render-live").click();
};
$("#template").onclick = () => saveJSON(active.template, "template.json");
$("#data").onclick = () => saveJSON(active.data, "data.json");
const schema = {
  type: "object",
  properties: {
    title: { type: "string" },
    intro: { type: "string" },
    sections: {
      type: "array",
      items: {
        type: "object",
        properties: { label: { type: "string" }, example: { type: "string" } },
        required: ["label", "example"],
        additionalProperties: false,
      },
    },
  },
  required: ["title", "intro", "sections"],
  additionalProperties: false,
};
const validText = (s, n) =>
  typeof s === "string" && s.trim().length > 0 && s.length <= n;
function compile(d) {
  if (
    !validText(d.title, 64) ||
    !validText(d.intro, 160) ||
    !Array.isArray(d.sections) ||
    !d.sections.length ||
    d.sections.length > 5 ||
    !d.sections.every(
      (s) => s && validText(s.label, 48) && validText(s.example, 140),
    )
  )
    throw Error("shape");
  const data = { intro: d.intro },
    text = (s, style) => ["text", { style }, s];
  const page = [
    "page",
    {
      size: "A4",
      style: { padding: 46, fontFamily: "Helvetica", color: "#202020" },
    },
    text(d.title, { fontSize: 30, fontWeight: "bold", marginBottom: 12 }),
    text(["field", "intro"], { fontSize: 13, marginBottom: 14 }),
  ];
  d.sections.forEach((s, i) => {
    const k = "section" + (i + 1);
    data[k] = s.example;
    page.push([
      "view",
      {
        style: {
          borderTopWidth: 1,
          borderTopColor: "#d0d0d0",
          paddingTop: 8,
          marginBottom: 12,
        },
      },
      text(s.label, { fontSize: 14, fontWeight: "bold" }),
      text(["field", k], { fontSize: 12, marginTop: 4 }),
    ]);
  });
  return {
    template: { v: 1, root: ["document", { title: d.title }, page] },
    data,
  };
}
const opts = {
  expectedInputs: [{ type: "text", languages: ["en"] }],
  expectedOutputs: [{ type: "text", languages: ["en"] }],
};
function offlineBrief(brief) {
  const kinds = [
    /invoice|factura/i,
    /dispatch|shipment|delivery slip|packing|albar[aá]n|env[ií]o/i,
    /project|brief|proyecto/i,
    /meeting|agenda|reuni[oó]n/i,
  ];
  const found = kinds
    .map((k, i) => (k.test(brief) ? i : -1))
    .filter((i) => i >= 0);
  if (found.length !== 1) {
    $("#status").textContent =
      "Offline sample matcher: try an invoice, a dispatch slip, a project brief or a meeting agenda. New layouts require a supported local model.";
    return;
  }
  busy = false;
  selectSample(found[0]);
  $("#brief").value = brief;
  $("#status").textContent =
    "Offline sample match · " +
    active.name +
    ". This is a prepared template. Download its native PDF or reuse its JSON.";
}
$("#form").onsubmit = async (e) => {
  e.preventDefault();
  if (busy) return;
  const status = $("#status"),
    brief = $("#brief").value.trim();
  if (!brief) return;
  const lm = globalThis.LanguageModel;
  if (!lm) {
    offlineBrief(brief);
    return;
  }
  busy = true;
  $("#generate").disabled = true;
  $("#brief").disabled = true;
  [...$("#samples").children].forEach((b) => (b.disabled = true));
  let session;
  try {
    const v = await lm.availability(opts);
    if (v === "unavailable") {
      offlineBrief(brief);
      return;
    }
    status.textContent =
      v === "available"
        ? "Drafting a template on this device…"
        : "Preparing the browser model. The first download can take a few minutes…";
    session = await lm.create({
      ...opts,
      monitor(m) {
        m.addEventListener("downloadprogress", (e) => {
          if (e.total)
            status.textContent =
              "Downloading the local model · " +
              Math.round((100 * e.loaded) / e.total) +
              "%";
        });
      },
    });
    status.textContent = "Drafting a template on this device…";
    const reply = await session.prompt(
      "Design a reusable English document for this brief. Give a title of at most 60 characters, an intro of at most 150 characters, and 2 to 4 sections. Each section has a concise label and short fictional sample text under 120 characters. Brief: " +
        brief,
      { responseConstraint: schema },
    );
    const d = JSON.parse(reply),
      modelDoc = compile(d);
    active = modelDoc;
    $("#live-data").value = JSON.stringify(
      active.input ?? active.data,
      null,
      2,
    );
    $("#sheet").className = "sheet custom";
    $("#preview-pages").replaceChildren();
    $("#invoice-data-note").hidden = true;
    previewDoc($("#sheet"), d);
    previewDoc($("#printout"), d);
    $("#previewLabel").textContent = "Browser layout preview / A4";
    $("#pdf").textContent = "Render draft PDF ↓";
    updateCode($("#code"), JSON.stringify(active.template, null, 2), "json");
    [...$("#samples").children].forEach((b) =>
      b.setAttribute("aria-pressed", "false"),
    );
    status.textContent =
      "Drafted on this device. Export the PDF with the Pressjet engine or download the template and data.";
  } catch (err) {
    status.textContent =
      "The local model could not complete this brief. Try a shorter request or choose a sample.";
  } finally {
    session?.destroy();
    busy = false;
    $("#generate").disabled = false;
    $("#brief").disabled = false;
    [...$("#samples").children].forEach((b) => (b.disabled = false));
  }
};
const agents = {
  Codex: [
    2178.05,
    1027.85,
    "52.8%",
    "Total input fell 37.5% and session time 45.0%. All 20 Pressjet PDFs passed.",
  ],
  "Claude Code": [
    2440.95,
    1496.75,
    "38.7%",
    "Total input fell 11.7% and session time 29.0%. All 20 Pressjet PDFs passed.",
  ],
};
function agentChart() {
  const [a, b, s, n] = agents[$("#agent").value];
  $("#saving").textContent = s;
  $("#agentNote").textContent = n;
  const bars = $("#bars");
  bars.replaceChildren();
  [a, b].forEach((v, i) => {
    const label = make("div");
    label.className = "barlabel";
    label.append(
      make("span", i ? "Pressjet" : "Default"),
      make(
        "b",
        v.toLocaleString("en-US", { maximumFractionDigits: 1 }) + " tokens",
      ),
    );
    const bar = make("div");
    bar.className = "bar" + (i ? " ac" : "");
    const fill = make("i");
    fill.style.width = (v / Math.max(a, b)) * 100 + "%";
    bar.append(fill);
    bars.append(label, bar);
  });
}
$("#agent").onchange = agentChart;
agentChart();
function perf() {
  const idx = Number($("#pages").value),
    r = metrics[idx],
    k = $("#metric").value,
    unit = k === "ms" ? "ms" : "MiB";
  $("#reading").textContent =
    r[k].toLocaleString("en-US", {
      minimumFractionDigits: 1,
      maximumFractionDigits: 1,
    }) +
    " " +
    unit;
  $("#renderLabel").textContent =
    (k === "ms" ? "Median wall time" : "Median peak RSS") +
    " · " +
    r.pages +
    (r.pages === 1 ? " physical page" : " physical pages");
  $("#pages").setAttribute("aria-valuetext", r.pages + " pages");
  const p = metrics.map((d, j) => [
    9 + j * 83,
    70 - (55 * d[k]) / Math.max(...metrics.map((m) => m[k])),
  ]);
  const svg = $("#trace");
  svg.replaceChildren();
  function add(tag, attrs) {
    const n = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [key, value] of Object.entries(attrs))
      n.setAttribute(key, value);
    svg.append(n);
    return n;
  }
  for (const y of [15, 42, 70])
    add("line", { x1: 8, x2: 343, y1: y, y2: y, stroke: "#ccd3c5" });
  add("polyline", {
    points: p.map((pt) => pt.join(",")).join(" "),
    fill: "none",
    stroke: "#455f50",
    "stroke-width": 2,
  });
  p.forEach(([x, y], j) => {
    const n = add("circle", {
      cx: x,
      cy: y,
      r: j === idx ? 5.8 : 3.5,
      fill: j === idx ? "#b73919" : "#526957",
    });
    n.style.cursor = "pointer";
    n.onclick = () => {
      $("#pages").value = j;
      perf();
    };
    const t = document.createElementNS(n.namespaceURI, "title");
    t.textContent = metrics[j].pages + " pages, " + metrics[j][k] + " " + unit;
    n.append(t);
  });
  svg.setAttribute(
    "aria-label",
    "Median " +
      (k === "ms" ? "elapsed time" : "peak memory") +
      " at 1, 10, 50, 100 and 200 pages: " +
      metrics.map((m) => m[k] + " " + unit).join(", "),
  );
}
const selectedPages = Number(new URLSearchParams(location.search).get("pages"));
const selectedSize = metrics.findIndex(
  (entry) => entry.pages === selectedPages,
);
if (selectedSize !== -1) $("#pages").value = selectedSize;
$("#pages").oninput = perf;
$("#metric").onchange = perf;
perf();
$("#raw").onclick = () =>
  downloadFile(
    "assets/invoice-batch-metrics.json",
    "invoice-batch-metrics.json",
  );
const engineNames = {
  pressjet: "Pressjet JSON",
  "pressjet-html": "Pressjet HTML",
  gotenberg: "Gotenberg",
  browserless: "Browserless",
  weasyprint: "WeasyPrint",
  "react-pdf": "react-pdf",
  dompdf: "dompdf",
  jspdf: "jsPDF",
};
const measures = {
  median_latency_ms: ["Median HTTP time", "ms", "time"],
  p95_latency_ms: ["p95 HTTP time", "ms", "time"],
  median_cpu_ms: ["CPU time per request", "ms", "CPU time"],
  median_peak_sampled_mib: ["Median sampled peak RAM", "MiB", "peak RAM"],
  median_pdf_kib: ["Median output file size", "KiB", "PDF size"],
};
const pretty = (n, places = 2) =>
  Number(n).toLocaleString("en-US", { maximumFractionDigits: places });
function barRow(label, value, maximum, formatted, classes) {
  const row = make("div");
  row.className = "raceRow " + classes;
  const track = make("span"),
    fill = make("i");
  track.className = "track";
  fill.style.width = (value / maximum) * 100 + "%";
  track.append(fill);
  row.append(make("span", label), track, make("b", formatted));
  return row;
}
const peers = [...new Set(serviceRows.map((row) => row.engine))].filter(
  (engine) => engine !== "pressjet" && engine !== "pressjet-html",
);
function comparisonNote(value, other) {
  const percent = (100 * (value - other)) / other;
  const rounded = pretty(Math.abs(percent), 1);
  if (Math.abs(percent) < 0.05) return "Even (to 0.1%)";
  return rounded + "% " + (percent < 0 ? "lower" : "higher");
}
function compareRow(
  id,
  value,
  maximum,
  unit,
  focus,
  baseline,
  places,
  name = engineNames[id] ?? id,
) {
  const row = barRow(
    name,
    value,
    maximum,
    pretty(value, places) + " " + unit,
    id === focus ? "pj hot" : "",
  );
  const note = make(
    "span",
    id === focus ? "Reference" : comparisonNote(baseline, value),
  );
  note.className =
    "versus" + (id === focus ? " neutral" : baseline > value ? " higher" : "");
  row.append(note);
  row.dataset.engine = id;
  if (new URLSearchParams(location.search).get("peer") === id)
    row.classList.add("selected");
  return row;
}
function serviceChart() {
  const k = $("#measure").value,
    id = $("#focus").value,
    size = Number($("#workload").value);
  const rows = serviceRows
    .filter(
      (r) => r.rows === size && (r.engine === id || peers.includes(r.engine)),
    )
    .sort((a, b) => a[k] - b[k]);
  const a = rows.find((r) => r.engine === id)[k],
    unit = measures[k][1],
    pages = { 1: 1, 100: 4, 500: 17 }[size];
  $("#focusName").textContent = engineNames[id];
  $("#readingService").textContent = pretty(a) + " " + unit;
  $("#metricName").textContent = measures[k][0];
  $("#contextService").textContent =
    size +
    " invoice " +
    (size === 1 ? "item" : "items") +
    " · " +
    pages +
    " printed " +
    (pages === 1 ? "page" : "pages");
  $("#formatNote").textContent =
    "Gotenberg, Browserless and WeasyPrint render the invoice HTML. dompdf uses an HTML table, jsPDF builds the invoice with AutoTable, and react-pdf builds React components. " +
    (id === "pressjet"
      ? "Pressjet renders the equivalent native JSON tree."
      : "Pressjet compiles the same HTML in its API.");
  $("#chartTitle").textContent = measures[k][0];
  $("#vsLegend").textContent =
    "Percentages show how much lower or higher " +
    engineNames[id] +
    " measured relative to each competitor.";
  $("#rank").replaceChildren(
    ...rows.map((r) =>
      compareRow(r.engine, r[k], rows.at(-1)[k], unit, id, a, 2),
    ),
  );
}
const params = new URLSearchParams(location.search);
const selectors = { input: "focus", items: "workload", metric: "measure" };
for (const [key, id] of Object.entries(selectors)) {
  const control = document.getElementById(id),
    value = params.get(key);
  if ([...control.options].some((option) => option.value === value))
    control.value = value;
  control.addEventListener("change", () => {
    params.set(key, control.value);
    history.replaceState(null, "", "?" + params.toString() + "#benchmarks");
    serviceChart();
  });
}
serviceChart();
$("#share").addEventListener("click", async () => {
  const link = new URL(location.href);
  link.hash = "benchmarks";
  for (const [key, id] of Object.entries(selectors))
    link.searchParams.set(key, document.getElementById(id).value);
  try {
    await navigator.clipboard.writeText(link.href);
    $("#share").textContent = "Link copied ✓";
  } catch {
    location.href = link.href;
    $("#share").textContent = "Copy the address in your browser";
  }
});
function imageChart() {
  const k = $("#sizeMode").value,
    id = "pressjet";
  const entries = [id, ...peers]
    .filter((engine) => Number.isFinite(footprint[engine]?.[k]))
    .map((engine) => [engine, footprint[engine][k] / 1048576])
    .sort((a, b) => a[1] - b[1]);
  const a = entries.find((r) => r[0] === id)[1];
  $("#imageCompareKey").textContent =
    "Pressjet image (JSON and HTML) relative to each competitor";
  $("#imagechart").replaceChildren(
    ...entries.map(([engine, v]) =>
      compareRow(
        engine,
        v,
        entries.at(-1)[1],
        "MiB",
        id,
        a,
        1,
        engine === id ? "Pressjet" : engineNames[engine],
      ),
    ),
  );
}
$("#sizeMode").onchange = imageChart;
imageChart();
$("#imagesRaw").onclick = () =>
  saveJSON(
    {
      date: "2026-11-29",
      platform: "linux/amd64",
      units: "bytes",
      method:
        "Docker Engine GET /images/{name}/json?manifests=1. Select the available linux/amd64 image manifest. Content = Size.Content. Unpacked = ImageData.Size.Unpacked. The Pressjet image serves both JSON and HTML.",
      images: footprint,
    },
    "container-image-sizes.json",
  );

let format = "json";
function showFormat(f) {
  format = f;
  const a = invoice[f],
    html = f === "html";
  $("#jsonTab").setAttribute("aria-pressed", String(!html));
  $("#htmlTab").setAttribute("aria-pressed", String(html));
  $("#endpoint").textContent = "POST " + a.path;
  $("#fmtDesc").textContent = html
    ? "Populated markup and print CSS, compiled by the Pressjet API."
    : "The invoice uses native text and views for the line-item table, billing details and totals.";
  updateCode(
    $("#sourcecode"),
    html ? a.body.html : JSON.stringify(a.body, null, 2),
    html ? "xml" : "json",
  );
  $("#proof").src = a.image;
  $("#open-proof").href = a.image;
  $("#proof").alt =
    "Invoice 1042 rendered from " + (html ? "HTML" : "native JSON");
  $("#bytecount").textContent = pretty(a.bytes / 1024, 1) + " KiB · PDF";
}
$("#jsonTab").onclick = () => showFormat("json");
$("#htmlTab").onclick = () => showFormat("html");
showFormat("json");
$("#examplePDF").onclick = () =>
  downloadFile(invoice[format].pdf, "invoice-1042-" + format + ".pdf");
$("#signed").onclick = () =>
  downloadFile(invoice.signed, "invoice-1042-test-signed.pdf");
$("#getrequest").onclick = () =>
  saveJSON(invoice[format].body, "invoice-1042-" + format + "-request.json");
let idleRenderWorker;
function renderOnDevice(request) {
  return new Promise((resolve, reject) => {
    const worker = idleRenderWorker ?? new Worker(new URL("./render-worker.js", import.meta.url), {
      type: "module",
    });
    idleRenderWorker = undefined;
    const finish = (reuse = false) => {
      clearTimeout(timer);
      worker.onmessage = null;
      worker.onerror = null;
      if (reuse && !idleRenderWorker) idleRenderWorker = worker;
      else worker.terminate();
    };
    const timer = setTimeout(() => {
      finish();
      reject(Error("The local render timed out. Try fewer records."));
    }, 60000);
    worker.onerror = () => {
      finish();
      reject(
        Error("Could not start the browser renderer. Reload and try again."),
      );
    };
    worker.onmessage = ({ data: result }) => {
      finish(!result.error);
      if (result.error) reject(Error(result.error));
      else resolve(result);
    };
    worker.postMessage(request);
  });
}
async function exportOnDevice(button, status, values, filename) {
  button.disabled = true;
  status.textContent = "Loading the local engine and rendering…";
  try {
    const { pdf, elapsed, diagnostics } = await renderOnDevice(await values());
    save(new Blob([pdf], { type: "application/pdf" }), filename);
    status.textContent =
      "Rendered on your device in " +
      elapsed.toFixed(1) +
      " ms · " +
      (pdf.byteLength / 1024).toFixed(1) +
      " KiB. Time excludes engine download and compilation." +
      (diagnostics?.length ? " " + diagnostics[0].message : "");
  } catch (error) {
    status.textContent = error.message;
  } finally {
    button.disabled = false;
  }
}
$("#html-form").onsubmit = (event) => {
  event.preventDefault();
  const html = $("#live-html").value;
  if (!html.trim()) {
    $("#html-status").textContent = "Enter some HTML to render.";
    return;
  }
  exportOnDevice(
    $("#render-html"),
    $("#html-status"),
    () => ({ html }),
    "pressjet-html.pdf",
  );
};
$("#render-live").onclick = () =>
  exportOnDevice(
    $("#render-live"),
    $("#status"),
    () => {
      const data = JSON.parse($("#live-data").value);
      return {
        template: active.template,
        data: active.kind === "invoice" ? prepareInvoiceData(data) : data,
      };
    },
    "pressjet-export.pdf",
  );
$("#run-size").onclick = () => {
  const count = metrics[Number($("#pages").value)].pages;
  exportOnDevice(
    $("#run-size"),
    $("#run-result"),
    async () => ({
      invoiceBatch: {
        pages: count,
        sample: examples.find((example) => example.kind === "invoice"),
        logo: await readAsset("invoice-batch-mark.json"),
      },
    }),
    `invoice-batch-${count}.pdf`,
  );
};

// Feature showcase: one panel at a time, chosen by its tab or the arrow keys. Without
// JavaScript every panel stays visible.
{
  const tabs = [...document.querySelectorAll('.feature-tabs [role="tab"]')];
  // Bring a tab into view inside its own strip only. scrollIntoView would also scroll the
  // page, and on page load that pulled visitors away from the header.
  const reveal = (tab) => {
    const strip = tab.parentElement;
    const offset =
      tab.getBoundingClientRect().left - strip.getBoundingClientRect().left;
    strip.scrollTo({
      left:
        strip.scrollLeft + offset - (strip.clientWidth - tab.offsetWidth) / 2,
      behavior: "smooth",
    });
  };
  const select = (chosen, focus) => {
    for (const tab of tabs) {
      const selected = tab === chosen;
      tab.setAttribute("aria-selected", String(selected));
      tab.tabIndex = selected ? 0 : -1;
      document.getElementById(tab.getAttribute("aria-controls")).hidden =
        !selected;
    }
    if (focus) chosen.focus({ preventScroll: true });
  };
  for (const tab of tabs) {
    tab.addEventListener("click", () => {
      select(tab, false);
      reveal(tab);
    });
    tab.addEventListener("keydown", (event) => {
      const index = tabs.indexOf(tab);
      const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[
        event.key
      ];
      const target =
        event.key === "Home"
          ? tabs[0]
          : event.key === "End"
            ? tabs.at(-1)
            : step
              ? tabs[(index + step + tabs.length) % tabs.length]
              : null;
      if (!target) return;
      event.preventDefault();
      select(target, true);
      reveal(target);
    });
  }
  if (tabs.length) select(tabs[0], false);
}

// Collapsing the feature panels changes the position of the FAQ on initial load.
if (location.hash === "#faq") {
  $("#faq").scrollIntoView({ behavior: "instant" });
}
