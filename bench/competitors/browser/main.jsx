import React from "react";
import { createRoot } from "react-dom/client";

const loaders = {
  pressjet: () => import("./pressjet.jsx"),
  reactpdf: () => import("./reactpdf.jsx"),
  pdflib: () => import("./pdflib.js"),
  jspdf: () => import("./jspdf.js"),
  pdfmake: () => import("./pdfmake.js"),
};

const cases = {
  invoice: ["Factura 2026-042", 1, 9],
  report: ["Informe de operaciones", 3, 16],
  table: ["Inventario por almacén", 5, 28],
  long: ["Registro de movimientos", 12, 28],
};
function documentData([title, pages, rows]) {
  return Array.from({length: pages}, (_, i) => {
    let total = 0;
    const lines = Array.from({length: rows}, (_, j) => {
      const id = rows * i + j + 1;
      const qty = 1 + id % 17;
      const cost = 100 + (id * 29) % 501;
      total += qty * cost;
      return ["REF-" + (1000 + id), ["Revisión técnica", "Gestión de envíos", "Material de oficina", "Soporte mensual"][id % 4],
        String(qty), cost.toFixed(2), (qty * cost).toFixed(2)];
    });
    return { title, subtitle: "Administración central / Diciembre 2026",
      rows: [["Código", "Descripción", "Unidades", "Precio", "Importe"], ...lines],
      total: "Subtotal de página: " + total.toFixed(2) + " EUR",
      footer: "Página " + (i + 1) + " de " + pages };
  });
}
window.docs = Object.fromEntries(Object.entries(cases).map(([k,v]) => [k,documentData(v)]));
window.run = async (id, key) => {
  const start = performance.now();
  const { render } = await loaders[id]();
  const pdf = await render(window.docs[key]);
  const ms = performance.now() - start;
  if (!(pdf instanceof Uint8Array) || pdf.length < 500) throw Error("Invalid PDF");
  window.lastPdf = pdf;
  return {ms, size:pdf.length};
};
const root = createRoot(document.getElementById("root"));
root.render(<button>Export PDF</button>);
window.reference = async key => {
  const { Sheet, css } = await import("./sheet.jsx");
  const face = new FontFace("Liberation Sans", "url(/regular.ttf)");
  document.fonts.add(await face.load());
  root.render(<><style>{css}</style><Sheet pages={window.docs[key]} /></>);
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  await document.fonts.ready;
};
