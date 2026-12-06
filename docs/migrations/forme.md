# Migrate from Forme

Moving from Forme to PressJet keeps a browserless Rust engine and adds e-signature workflows, PAdES B-T to B-LTA, Factur-X, encryption and a versioned template registry. [PressJet vs Forme](../vs/forme.md)

Start by identifying what your app sends today. Forme HTML, Forme JSX, and Forme hosted template slugs carry different inputs.

| If you use | Start here |
| --- | --- |
| HTML and print CSS | [Print the same final HTML](../html.md), then compare CSS and assets |
| JSX components | Map the layout to [native PressJet JSX](../document-format.md#nodes) or use [framework-rendered HTML](../guides/browser.md#render-framework-components) |
| Hosted templates | Keep the template source and data contract, then [deploy and render a PressJet template](../self-hosting.md#render-a-stored-template) |
| Async API and webhooks | Review [durable render jobs](../durable-jobs.md), including idempotency, retention and webhook signatures |

## Port one template

For HTML, save the populated source and run `pressjet check` before rendering. Compare page-margin boxes, repeated headers, and the fonts included in your PDFs. For JSX, check component props and page breaks against the [document reference](../document-format.md). Treat a Forme template slug or serialized Forme template as an application migration. Save the underlying template source and bind the same sample record in PressJet.

If your current workflow includes certification, redaction, or PDFs with a specific conformance profile, validate those operations separately against the [PressJet API](../http-api.md) and [PDF profiles](../guides/pdf-profiles.md).
