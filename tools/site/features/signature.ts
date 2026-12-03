import { document, page, text, view } from "pressjet";

export default document(
  { title: "Lease approval" },
  page(
    {
      size: "420pt 220pt",
      style: { padding: 28, fontFamily: "Archivo", fontSize: 10 },
    },
    text(
      { style: { fontSize: 18, fontWeight: 700, marginBottom: 8 } },
      "Lease approval",
    ),
    text(
      { style: { color: "#6b7280" } },
      "By signing, the Landlord approves lease KY-2026-0001 " +
        "and its two addenda.",
    ),
    view(
      { style: { width: 220, marginTop: 34 } },
      // The id reports where the line landed, to place the signature.
      view({
        id: "sig:landlord",
        style: { height: 46, borderBottomWidth: 0.75 },
      }),
      text(
        { style: { marginTop: 5, fontSize: 9 } },
        "Northwind Properties, Landlord",
      ),
    ),
  ),
);

// pressjet.sign(pdf, signer) signs it with the server's certificate.
export const signer = {
  name: "Northwind Properties",
  reason: "Lease approval",
  signingTime: new Date(),
};
