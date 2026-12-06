# Glossary

Terms used across the PressJet documentation.

| Term | Meaning |
| --- | --- |
| Document | A PDF described as a JSON tree of nodes (`document`, `page`, `view`, `text`, `image`, `table`, `barcode`, `chart`, `field` and others). [Document format](document-format.md) |
| Template | A document layout with `field` and `each` directives that PressJet fills with JSON data. [Templates](templates.md) |
| Template registry | Templates stored on the server, from a directory or as versioned revisions. [Template registry](guides/template-registry.md) |
| Revision | One stored version of a template; one revision is active at a time. |
| Layout report | The findings `check` returns, each located by a JSON Pointer. [Layout diagnostics](layout-report.md) |
| Inspection | A JSON description of how a document was laid out: boxes, fonts, page breaks and timings. |
| Profile | A PDF standard requested for the output, such as `pdf-a-2b` or `pdf-ua-2`. [Standards](standards.md) |
| Verification code | A signed code stamped on each page that identifies the document. [Verification](verification.md) |
| Render ticket | A short-lived, single-use token that lets a web page render one PDF without an API key. [Render tickets](guides/render-tickets.md) |
| Job, batch | A render that runs in the background; a batch renders one template for many records. [Durable jobs](durable-jobs.md) |
| Saved document | A rendered PDF kept on the server and fetched by ID. |
| Project, organization | In multi-tenancy mode, a project owns keys, templates, jobs and usage; an organization owns projects and a plan. [Tenancy](guides/tenancy.md) |
| PAdES B-B, B-T, B-LT, B-LTA | Levels of PDF signature: basic, with a timestamp, with long-term validation data, and with an archive timestamp. [PDF signatures](pdf-signatures.md) |
| Certification (DocMDP) | A signature that also states which later changes are allowed. |
| Electronic signature workflow | Sending a document to people who review, consent and sign, ending in a sealed PDF and evidence. [Electronic signing](signing-workflows.md) |
| PressJet Sign | The signing server with sender and signer pages (`pressjet signing serve`). [PressJet Sign](signing.md) |
| PressJet Cloud | The e-signature platform on the same server: envelopes, roles, templates, teams and billing. [PressJet Cloud](cloud.md) |
| Signing API | Stateless signing calls that keep agreements in your own database. [Signing API](signing-library.md) |
| Envelope | One agreement: its documents, recipients, order and state. |
| Recipient roles | Signer, approver, witness, reader and copy, in PressJet Cloud. |
| Signing stage | A step in the signing order; everyone in a stage can sign at the same time. |
| Effects | What the Signing API asks your application to do after a step, such as sending an invitation. |
| Seal | The organization's certificate signature over the final PDF. |
| Evidence | A CMS-signed record of who reviewed, consented and decided, verifiable offline. |
| Envelope template | In PressJet Cloud, a reusable set of documents, recipients and fields. Different from a document template. |
