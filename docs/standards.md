---
description: "PDF/A-2b, 3b, 4 and 4f, PDF/UA-1 and UA-2, Factur-X and PAdES in PressJet: what is generated and how each profile is validated."
---

# PDF standards and accessibility

PressJet generates archival PDF/A-2b, PDF/A-3b, PDF/A-4 and PDF/A-4f, accessible PDF/UA-1 and
PDF/UA-2 with a full structure tree, both kinds combined, and Factur-X and ZUGFeRD e-invoices. It
signs at PAdES B-B, B-T, B-LT and B-LTA and validates signatures. CI checks the generated fixtures
with veraPDF, Mustang, pyHanko and Poppler, and the table lists each standard with its checks.
[Request a profile](guides/pdf-profiles.md)

| Standard or profile | Implemented scope | Automated project checks | External validation evidence | Formal certification |
| --- | --- | --- | --- | --- |
| ISO 32000 PDF and PDF 2.0 features | Native pages, streams, font embedding, navigation, annotations, incremental signatures, selected security and structure features | Rust engine, Rust facade and server fixture tests | Poppler text/raster checks, MuPDF and PDFium selected reader behavior | None documented |
| PDF/A-2b | Archival output intent, XMP identification, embedded fonts and required date | JSON/HTML fixture generation and compatibility checks | veraPDF on lease/profile outputs | None documented |
| PDF/A-3b | Associated files and Factur-X carrier | Attachment validation, XML intake and combined profile fixture | veraPDF PDF/A-3b in Factur-X check | None documented |
| PDF/A-4 and PDF/A-4f | PDF 2.0 archival variants, including associated files for 4f and combinations with PDF/UA-2 | Native JSON/HTML combined profiles and rejection cases | veraPDF 4 and 4f fixtures | None documented |
| PDF/UA-1 | Tagged structures, language, figures, reading order, semantics for supported links, tables, lists and forms | Layout and tag tests, HTML compilation and accessible form cases | veraPDF 1 and reader fixtures | None documented |
| PDF/UA-2 | PDF 2.0 namespaces, structure destinations, tagged forms and links in supported profiles | JSON/HTML render, structure, form/flatten and rejection cases | veraPDF 2, MuPDF and PDFium navigation checks | None documented |
| Factur-X / ZUGFeRD | Package supplied CrossIndustryInvoice XML in PDF/A-3b with metadata. Recognized profiles include MINIMUM, BASIC WL, BASIC, EN 16931 and EXTENDED | Engine checks shape and guideline identifier, CI renders paired carrier fixture | Mustang checks the selected PDF/XML fixture, veraPDF checks the carrier and its UA-1 profile | None documented |
| CMS and CAdES; ETSI PAdES baseline | B-B, B-T, B-LT and B-LTA, including renewal and DocMDP/FieldMDP in supported revisions | Rust fixture PKI, per-level, algorithm and modification coverage plus mutation tests | pyHanko checks all levels including offline LTA. Poppler verifies covered CMS signatures | None documented |
| RFC 5280, RFC 3161 and RFC 6960 | Bounded X.509 path, TSA, OCSP and CRL validation, with the subset and exclusions in the standards evaluation | Local CA, timestamp and revocation fixtures | pyHanko on selected fixtures integrated into CI | None documented |
| PDF Standard Security Handler V5/R6 | Beta 9 encrypts supported unsigned PDFs using AES-256 | Handler fields and decrypt round-trip with lopdf | No independent fixture suite documented | None documented |

[Profile CI](../.github/workflows/ci.yml) ·
[Native profile checks](../bench/pdf-profiles/check-native.py) ·
[Factur-X checks](../bench/pdf-profiles/check-factur-x.py) ·
[PDF reader check](../scripts/check-pdf-readers.py) ·
[PAdES standards evaluation](../plans/digital-signatures/compliance.md) ·
[Encryption tests](../crates/pressjet-engine/src/encrypt.rs) · [veraPDF validation profiles](https://docs.verapdf.org/validation/)

## Select and verify a profile

Start with the [accessible and archival PDF guide](guides/pdf-profiles.md) and the exact
[HTML profile options](html.md). Supply the title, language, alternative descriptions,
table relationships and reading order in the source. Supply a creation date for archival
requests and test combinations as separate profiles. Archival profiles reject interactive
fields. Merging, flattening, overlaying or signing can change the finished document's validation
outcome. Re-run the required validators over the final bytes. Use actual PDF readers and
assistive technology to check navigation, reading order and meaningful labels.

For invoices, your billing application owns invoice calculations, the XML payload and profile
rules for its recipient. Validate the XML and visible totals together. Packaging XML does not
imply that PressJet implements electronic invoice interchange or a government submission network.
[Factur-X request](html.md#factur-x-and-zugferd-invoices)

For signatures, see [Cryptography and digital signatures](pdf-signatures.md) for trust-anchor
selection and validation outcomes, and [Electronic signing workflows](signing-workflows.md)
for consent and evidence.

## Scope of these checks

The external tools run on selected fixtures in the project's CI. A passing profile applies to a
specific output: validate the PDFs your own templates produce. PressJet has no formal product
certification or independent security assessment, and a valid profile does not by itself establish
legal compliance or guarantee accessibility for every user; review accessibility with the readers
and assistive technology your users have.
