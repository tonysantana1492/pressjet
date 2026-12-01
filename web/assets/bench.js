// Shared helpers for the benchmark charts on the home and benchmarks pages.
// Data: service-benchmark-summary.csv, the published 7-renderer comparison.
export const asset = (name) => new URL(name, import.meta.url);
export const fmt = (value, digits = 2) =>
  value.toLocaleString("en-US", {
    maximumFractionDigits: digits,
    minimumFractionDigits: value < 100 ? digits : 0,
  });
export async function readAsset(name, type = "json") {
  const response = await fetch(asset(name));
  if (!response.ok) throw new Error("Could not load " + name);
  return response[type]();
}
export const engines = {
  pressjet: { name: "PressJet JSON", logo: "../pressjet-icon.svg", kind: "pj" },
  "pressjet-html": { name: "PressJet HTML", logo: "../pressjet-icon.svg", kind: "pjh" },
  jspdf: { name: "jsPDF", logo: "logos/jspdf.svg" },
  gotenberg: { name: "Gotenberg", logo: "logos/gotenberg.png" },
  browserless: { name: "Browserless", logo: "logos/browserless.png" },
  dompdf: { name: "dompdf", logo: "logos/dompdf.png" },
  weasyprint: { name: "WeasyPrint", logo: "logos/weasyprint.svg" },
  "react-pdf": { name: "react-pdf", logo: "logos/react-pdf.png" },
};

export function parseCsv(text) {
  const [head, ...lines] = text.trim().split(/\r?\n/);
  const columns = head.split(",");
  return lines.map((line) =>
    Object.fromEntries(line.split(",").map((v, i) => [columns[i], columns[i] === "engine" ? v : Number(v)])),
  );
}

export function barRows(list, rows, key, unit, dashed, fixedMax) {
  const sorted = rows.slice().sort((a, b) => a[key] - b[key]);
  const max = fixedMax ?? sorted.at(-1)[key];
  const base = rows.find((row) => row.engine === "pressjet")[key];
  list.replaceChildren(
    ...sorted.map((row, index) => {
      const engine = engines[row.engine];
      const li = document.createElement("li");
      const value = fmt(row[key]) + " " + unit;
      li.title =
        engine.name + ": " + value + (row.engine === "pressjet" ? "" : " · " + (row[key] / base).toFixed(1) + "× PressJet JSON");
      const logoClass = engine.kind ? "logo pj" : "logo";
      const name = engine.kind ? `<b>${engine.name}</b>` : engine.name;
      li.innerHTML = `<span class="who"><span class="${logoClass}"><img src="${asset(engine.logo)}" alt=""></span>${name}</span><span class="track"><i class="fill ${engine.kind ?? ""}${dashed ? " dashed" : ""}"></i></span><span class="val">${value}</span>`;
      const fill = li.querySelector(".fill");
      fill.style.width = Math.max(1.5, (row[key] / max) * 100) + "%";
      fill.style.animationDelay = index * 0.06 + "s";
      return li;
    }),
  );
}

