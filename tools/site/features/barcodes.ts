import { barcode, document, page, text, view } from "pressjet";

const labelled = (code: ReturnType<typeof barcode>, label: string) =>
  view(
    { style: { alignItems: "center" } },
    code,
    text(
      { style: { marginTop: 6, fontSize: 8, color: "#6b7280" } },
      label,
    ),
  );

export default document(
  { title: "Barcodes" },
  page(
    {
      size: "420pt 170pt",
      style: {
        padding: 28,
        fontFamily: "Archivo",
        justifyContent: "center",
      },
    },
    view(
      {
        style: {
          flexDirection: "row",
          justifyContent: "space-between",
          alignItems: "flex-end",
        },
      },
      labelled(
        barcode({
          format: "qr",
          value: "https://pressjet.dev/features/#barcodes",
          style: { width: 78 },
        }),
        "QR",
      ),
      labelled(
        barcode({
          format: "pdf417",
          value: "NWH|1042|DAL-TUL",
          style: { width: 120, height: 44 },
        }),
        "PDF417",
      ),
      labelled(
        barcode({
          format: "datamatrix",
          value: "NWH-1042",
          style: { width: 52 },
        }),
        "DATA MATRIX",
      ),
      labelled(
        barcode({
          format: "code128",
          value: "NWH-1042",
          style: { width: 110, height: 44 },
        }),
        "CODE 128",
      ),
    ),
  ),
);
