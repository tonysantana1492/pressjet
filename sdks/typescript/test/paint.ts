import { document, page, svg, text, view, type DocumentNode } from "pressjet";

/** The SVG logo of `spec/fixtures/paint.document.json`: a rounded square with a gradient fill. */
export const PAINT_LOGO =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">' +
  '<defs><linearGradient id="mark" x1="0" y1="0" x2="1" y2="1">' +
  '<stop offset="0" stop-color="#f59e0b"/><stop offset="1" stop-color="#ef4444"/>' +
  "</linearGradient></defs>" +
  '<rect width="48" height="48" rx="12" fill="url(#mark)"/>' +
  '<path d="M16 36V12h10a8 8 0 0 1 0 16h-4v8z" fill="#ffffff"/>' +
  "</svg>";

/** Builds `spec/fixtures/paint.document.json` with the builders. */
export function buildPaint(): DocumentNode {
  return document(
    { title: "Paint fixture", lang: "en-US" },
    page(
      {
        size: "LETTER",
        style: {
          padding: 54,
          fontFamily: "Archivo",
          fontSize: 10.5,
          lineHeight: 1.4,
          color: "#0f172a",
          backgroundColor: "#f1f5f9",
        },
      },
      view(
        {
          style: {
            width: 300,
            borderRadius: 12,
            backgroundColor: "#ffffff",
            boxShadow: "0 6pt 18pt rgba(15, 23, 42, 0.18), 0 1pt 2pt #0f172a1f",
          },
        },
        view(
          {
            style: {
              flexDirection: "row",
              alignItems: "center",
              gap: 12,
              padding: 18,
              borderTopLeftRadius: 12,
              borderTopRightRadius: 12,
              backgroundImage: "linear-gradient(135deg, #0ea5e9, #6366f1)",
            },
          },
          svg({ src: PAINT_LOGO, alt: "Pressjet logo", style: { width: 36, height: 36 } }),
          text(
            { role: "heading", level: 1, style: { fontSize: 16, fontWeight: "bold", color: "#ffffff" } },
            "Paint and vector",
          ),
        ),
        view(
          { style: { padding: 18, gap: 10 } },
          text(
            { role: "paragraph" },
            "The header is a linear gradient, the card casts a blurred shadow that follows its rounded corners, and the logo is SVG artwork with a gradient fill, kept as vectors.",
          ),
          view({
            style: {
              height: 48,
              borderRadius: 8,
              backgroundColor: "#e2e8f0",
              backgroundImage: "radial-gradient(circle at 25% 75%, #ffffff, rgba(99, 102, 241, 0.35))",
            },
          }),
        ),
      ),
    ),
  );
}
