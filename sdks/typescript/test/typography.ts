import { document, page, text, view, type DocumentNode } from "pressjet";

/** Builds `spec/fixtures/typography.document.json` with the builders. */
export function buildTypography(): DocumentNode {
  const justified = {
    width: 262,
    textAlign: "justify",
    textWrap: "pretty",
    hyphens: "auto",
  } as const;
  const row = (label: string, amount: string, style = {}) =>
    view(
      { style: { flexDirection: "row" } },
      text({ style: { flex: 1, ...style } }, label),
      text({ style: { width: 80, textAlign: "right", ...style } }, amount),
    );
  return document(
    { title: "Typography fixture", lang: "en-US", hyphenationExceptions: ["Press-jet"] },
    page(
      {
        size: "LETTER",
        style: { padding: 54, fontFamily: "Archivo", fontSize: 10.5, lineHeight: 1.4, color: "#111827" },
      },
      text(
        { style: { width: 262, fontSize: 16, fontWeight: "bold", textWrap: "balance", marginBottom: 12 } },
        "Typographic composition for long documents and short headings alike",
      ),
      text(
        { role: "paragraph", style: { ...justified, marginBottom: 14 } },
        "Typographic composition decides where every line ends. Pressjet chooses the breaks of a whole paragraph together, so no line is left much looser than the others, and it divides long words at their syllables when the language is known.",
      ),
      text(
        { role: "paragraph", lang: "es", style: { ...justified, marginBottom: 18 } },
        "La composición tipográfica decide dónde termina cada línea. Pressjet elige los cortes de todo el párrafo a la vez, de modo que ninguna línea queda mucho más abierta que las demás, y separa las palabras largas por sílabas cuando conoce el idioma.",
      ),
      view(
        { style: { width: 262, fontVariantNumeric: "tabular-nums", marginBottom: 18 } },
        row("Design work", "$1,111.11"),
        row("Print production", "$8,880.88"),
        row("Total", "$9,991.99", { fontWeight: "bold" }),
      ),
      text(
        { style: { width: 262, fontFeatureSettings: { liga: 0, zero: 1 }, marginBottom: 18 } },
        "Reference 0042-0420, set without ligatures and with a slashed zero.",
      ),
      text(
        { style: { width: 262, maxLines: 2, textOverflow: "ellipsis" } },
        "A long product description that would run to many lines in a card of this width is cut after the second line and ends with an ellipsis, so every card in a grid keeps the same height whatever its text.",
      ),
    ),
  );
}
