# Envelope templates, bulk send, forms and workflows

Reuse documents, recipients and fields as envelope templates, send one agreement per CSV row, publish public forms anyone can sign, and chain agreements with conditional workflows. Part of [PressJet Cloud](../cloud.md).

## Workspace templates, forms and bulk sends

A workspace administrator can open **Templates and forms** immediately after registration.
Write the agreement text, put a variable such as `{{customer}}` where a value should appear,
and select each recipient's role, stage and email verification policy. Publishing keeps a
versioned copy. You can preview a generated PDF with sample values before sending. Publish
a new version for later agreements.

To reuse an existing PDF, upload it from the signing panel, place its signing fields and
select **Save this PDF as a template**. Publishing copies a private revision into a
workspace-owned snapshot. Any draft that points to the private revision keeps that revision.
PDF templates reuse their file and field positions. Text templates insert submitted variables
into the generated document. Public forms need a signer role that verifies email.

Administrators can publish and close forms in the same panel. Send one agreement from a
published version, or run a CSV preview and queue valid rows. The workflow panel lets an
administrator publish a conditional workflow, reopen a saved version and run it with inputs
for the selected branch. The API continues to accept service credentials for automated
integrations. The browser uses a scoped workspace session.

### Uploaded forms and signing appearance

Cloud upload preserves the saved appearances in an unsigned AcroForm when it converts the
fields to static page content. Review the uploaded revision before sending. Documents with
unsupported form structures or unsigned widgets that lack a saved appearance require an
updated PDF. Authoritative signatures stay protected from this transformation.

An ordinary signer can select a typed or drawn signature while keeping their name on the
receipt. The signed PDF contains the drawing as vector strokes. The receipt records its
fingerprint. The app discards the separate drawing after publication, cancellation or decline.

For people who share a mailbox, assign each signer a distinct name and stage and require
email verification. This is available for ordinary signing with delegation disabled. Each
named signer has their own invitation and receipt. Email verification establishes access to
the inbox shared by the two signers.
## Templates, batches and workflows

Publish an envelope template at `POST /cloud/v1/envelope-templates/{id}/versions`. A version
captures the registered document template, additional revisions and the recipient roles,
kinds and signing stages. To generate from a published version, send an `envelopeTemplate`
reference with `id` and `version`, `variables`, and recipient assignments with `role` and `email`.

Preview up to 200 rows at `POST /cloud/v1/batches:preview`. A JSON batch provides a `rows`
array of generate-and-send requests. A CSV batch provides an `envelopeTemplate` reference
and a `csv` string. Use headers such as `data.clausulas` for text, `json.amount` for typed
JSON values, and `recipient.cliente` for recipient emails. Send the same batch to
`POST /cloud/v1/batches` with an idempotency key. Status and retries are scoped to a row.

The workspace's **Design a workflow** page publishes a condition with two branches.
Each branch can send an envelope from a pinned template version or finish. The workflow
API accepts a bounded graph of condition, send and finish steps. Each run records the path
it took and the generation operation, if it sent an envelope.
## Public agreement forms

Use **Templates and forms**, or call `POST /cloud/v1/forms` with a workspace administrator
session or integration key, to publish a specific envelope template version. The form defines which variables a visitor can supply. The email field
must be required and assigned to a signer using `email_otp`. Set the other recipients when
publishing. The server keeps fixed recipients and defaults private.

```json
{
  "title": "Request a service agreement",
  "templateId": "service-agreement",
  "templateVersion": 1,
  "fields": [
    {"key": "email", "label": "Your work email", "kind": "email", "required": true},
    {"key": "clausulas", "label": "Service details", "kind": "text", "required": true}
  ],
  "visitorRole": "cliente",
  "emailField": "email",
  "recipients": [{"role": "empresa", "email": "agreements@example.com"}],
  "expiresInHours": 168,
  "maxSubmissions": 100
}
```

Share the returned `url`. The hosted form queues an agreement for each accepted submission and
shows its progress. The normal signing sequence sends the invitation when the visitor's stage is
active. Set up the existing signing mail transport and run the agreement and mail workers.
`GET /cloud/v1/forms` lists the current workspace's forms. `DELETE /cloud/v1/forms/{id}` closes
the form to new submissions. Earlier submissions continue through the normal signing workflow.

The hosted page reads `GET /cloud/v1/public-forms/{id}` and posts `{"values": {...}}` to the same
path with the panel origin and an `Idempotency-Key`. Reusing the same key and body returns the
same receipt. Poll the returned `location` for `queued`, `running`, `available`, or `failed`
according to the command's progress. Keep the receipt URL private. A visitor gets the signing
link by email.
