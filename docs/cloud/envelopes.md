# Envelopes: prepare, send and track

Prepare an envelope of up to 16 PDFs for up to 128 recipients, place fields on the pages, choose the signing order and send it; then find, follow and download agreements. Part of [PressJet Cloud](../cloud.md).

## Prepare the documents and send

1. Generate a primary PDF with `POST /cloud/v1/documents:render` or upload a PDF with
   `POST /cloud/v1/documents`. Uploads take base64 PDF bytes and a `fields` array. An empty
   array makes the PDF an attachment for review. Use `POST /cloud/v1/documents/{revisionId}/fields`
   to create a new revision of the same bytes with a revised field layout.
2. Create a draft at `POST /cloud/v1/drafts` or send immediately with
   `POST /cloud/v1/envelopes`. Each document is identified by its revision ID and SHA-256.
   Document order is the order in the request. Use version checks when editing or sending a
   draft. Duplicate an envelope to a new draft using `POST /cloud/v1/envelopes/{id}/duplicate`.
3. Choose a unique role and email for every recipient. For an approval followed by two
   parallel signatures, assign stage 1 to the approver and stage 2 to both signers. To
   attest to their recorded signing steps, add a witness with a signature field at stage 3.
   A declined approval requires a reason.
4. In manual delivery, share the active links from the envelope status. In mail mode, the
   worker queues links when each stage opens. Read the invitation's review identifier,
   review hash and prior receipt, then send these values back with the recipient's decision.
   The sender can download the final evidence, completion certificate and each separately
   certified PDF.

A sender can reassign an undecided recipient on an open envelope by providing the current
and replacement email addresses. This rotates the invitation. With email enabled,
the sender can also request a reminder for an active recipient.

With email delivery enabled, set `reminderAfterMinutes` on a send request or published
template to schedule a first reminder 1 to 10,080 minutes after each decision maker's
stage opens. Set `reminderEveryMinutes` to 60 through 10,080 minutes to repeat after a
reminder is accepted by the relay. The worker waits for the initial invitation's delivery,
continues only while the recipient is due to respond, and stops at the signing deadline or
on completion, decline or revocation. A manual reminder postpones the next recurring delivery
by one interval. With a single reminder it replaces the scheduled delivery. Each accepted
automatic delivery records `reminded` with its reminder number.

Use `expiresInDays` to set the initial signing deadline to 1 through 90 days. The default is
seven days. Find the current `expiresAt` and `deadlineVersion` on the envelope details.
On an open agreement, send `PATCH /cloud/v1/envelopes/{id}/deadline` with an RFC 3339
`expiresAt` value in the next 90 days and `expectedVersion` set to the last read version.
This returns the new deadline and version. It preserves active invitation links, records
`deadline_changed` in history and the audit chain, and refuses stale edits and closed agreements.

For a verification code by email, set `auth: "email_otp"` for a recipient in an envelope
or template role. After opening the link, request a code at
`POST /cloud/v1/invitation/challenge` and exchange the code at
`POST /cloud/v1/invitation/challenge/verify`. Use the returned `accessToken` as
`X-PressJet-Access` alongside the invitation bearer token. The code is single-use,
and reassigning the recipient invalidates the verification. The hosted recipient page
handles this exchange when the sender enables email verification.

A sender can also enable `delegationAllowed` for a signer, approver or witness using
`email_otp`. The recipient verifies their email and delegates the open step from the
review menu, or by posting the replacement `email` to `/cloud/v1/invitation/delegate`
with both invitation and access tokens. The service records a `delegated` event in
the workspace history, revokes the previous link and verification session, and emails
the new recipient. The replacement completes the same stage and verifies their own email.

In the sender panel, **Add recipients or attachments** enables these options for a native
agreement. **Edit document fields** shows the PDF as a page image. Add or move fields and
edit their labels, assignments, widths, required settings and choices before saving a new
revision. The keyboard controls can also place a field by coordinates. The panel uses
Cloud envelopes for both single-document and multi-document sends.

| Recipient kind | Access and routing |
| --- | --- |
| `signer` | Reviews the source PDFs and completes assigned fields. At least one signature field is required. |
| `approver` | Reviews the PDFs and records a decision without assigned fields. |
| `witness` | Signs with a separate attestation after all signer stages. At least one signature field is required. The certificate and manifest record the witness's decision. |
| `reader` | Opens the source PDFs starting at the assigned decision stage and can download the final PDFs after publication. |
| `cc` | Can download final PDFs after publication. Omit `stage` or use `0`. |

Readers and CC recipients have read-only PDF access. Only signers, approvers and witnesses
can record decisions and download the completion certificate and signing evidence. A reader
or CC recipient does not block the closing worker. By default the sender panel places a
reader at stage 1 and a witness after the last signer. The API and saved templates also
support multiple recipients in these roles and let the sender place reader and witness stages.
Upgrade the signing server, sealing worker and mail worker before sending envelopes with
these roles, delegation or automatic reminders.

Cloud documents support signatures, initials, signer names, signing dates, dates, text,
numbers, email addresses, checkboxes, dropdowns and radio choices. The signer supplies the
editable fields in the signing dialog. The service fills the signer name and UTC signing
date from the recorded acceptance. Signatures, initials, names, text and choice labels
support Unicode. Greek and Cyrillic use the embedded fonts. For CJK or other scripts
that need an additional font, install an embeddable `.ttf` or `.otf` in
`PRESSJET_FONTS_DIR`. Use the same fonts on `pressjet signing serve` and
`pressjet signing worker`, including while previously accepted envelopes are waiting
to be sealed. The service checks glyph coverage and fit before accepting a value. For
dropdowns and radio fields, every choice label must fit. The final PDFs embed the fonts
needed to display and extract the stamped text without the deployment fonts installed.

In the API, submit each editable value as `{document, anchorId, value}` within `fieldValues`
on the acceptance. `document` is the PDF's one-based position. Use strings for text, choices
and decimal numbers, ISO `YYYY-MM-DD` strings for dates, and booleans for checkboxes. A
required checkbox must be checked. An optional unchecked checkbox can be omitted or sent
as `false`. Leave automatic name and signing date fields out of the request. The receipt and
signed manifest record the values associated with each recipient.

Ordinary Cloud envelopes support up to 16 PDFs, 24 MiB per PDF, 32 MiB of source PDF bytes in total, 128 recipients and 256
fields. Positions and PDF pages start at 1. Field coordinates are in
points from the upper-left of the displayed page. PDFs must be supported by the signing
engine's page and stamping checks.
## Find sent agreements

Open **Find another agreement** in the signing panel to search by envelope ID or by the
start of a recipient's email address. Filter by status and open a result to see the
signing progress, invitations and downloads. The original lookup by envelope ID also
opens agreements created through the PressJet Sign API.

`GET /cloud/v1/envelopes` accepts the same filters as `q` and `status`. Results are
scoped to the caller's workspace and ordered newest first. Continue with `before` using
the cursor returned by the previous page and the same filters.
## Generate and send in one call

Send an idempotency key with `POST /cloud/v1/envelopes:generate-and-send`. The command
accepts a registered template ID and digest, template data, optional prepared attachments
and the recipients. The response has status 202 and a location under `/cloud/v1/operations`.
The server stores the frozen render request and resumes work from PostgreSQL after restart.
An available operation references the envelope. A failed operation reports its error and
creates no invitations. Reuse the same key and request bytes to retrieve the same operation.
Provide optional `sendAt` as an RFC 3339 instant to hold a command until its scheduled time.
