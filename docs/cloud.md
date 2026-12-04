# PressJet Cloud development API

Start the [PostgreSQL signing service](signing.md#start-the-pilot), the sealing worker and, for
test email, the SMTP worker. The Cloud API is served alongside the pilot at `/cloud/v1`. On this
service, the project in each configured signing grant scopes the sender's workspace. Recipient
requests use the invitation token rather than a project credential.

The [Cloud API specification](../spec/cloud.openapi.yaml) describes the request bodies, identifiers
and authorization. Template IDs and digests are available from `GET /cloud/v1/templates`.

## Prepare the documents and send

1. Generate a primary PDF with `POST /cloud/v1/documents:render` or upload a PDF with
   `POST /cloud/v1/documents`. Uploads take base64 PDF bytes and a `fields` array. An empty
   array makes the PDF an attachment for review. Use `POST /cloud/v1/documents/{revisionId}/fields`
   to create a new revision of the same bytes with revised signature or initials fields.
2. Create a draft at `POST /cloud/v1/drafts` or send immediately with
   `POST /cloud/v1/envelopes`. Each document is identified by its revision ID and SHA-256.
   Document order is the order in the request. Use version checks when editing or sending a
   draft. Duplicate an envelope to a new draft using `POST /cloud/v1/envelopes/{id}/duplicate`.
3. Choose a unique role and email for every recipient. Each signer needs a signature field on
   at least one document. Approvers review the envelope and record a decision without a field.
   For an approval followed by two parallel signatures, assign stage 1 to the approver and
   stage 2 to both signers. A declined approval requires a reason.
4. In manual delivery, share the active links from the envelope status. In mail mode, the
   worker queues links when each stage opens. Read the invitation's review identifier,
   review hash and prior receipt, then send these values back with the recipient's decision.
   The sender can download the final evidence, completion certificate and each separately
   certified PDF.

A sender can reassign an undecided recipient on an open envelope by providing the current
and replacement email addresses. This rotates the invitation. With test email enabled,
the sender can also request a reminder for an active recipient.

For a verification code by email, set `auth: "email_otp"` for a recipient in an envelope
or template role. After opening the link, request a code at
`POST /cloud/v1/invitation/challenge` and exchange the code at
`POST /cloud/v1/invitation/challenge/verify`. Use the returned `accessToken` as
`X-PressJet-Access` alongside the invitation bearer token. The code is single-use,
and reassigning the recipient invalidates the verification. The hosted recipient page
handles this exchange when the sender enables email verification.

In the sender panel, **Add an approver or attachments** enables these options for a native
agreement. **Edit signature fields** shows the PDF as a page image with its signature and
initials fields. It supports adding and dragging fields, entering positions with the keyboard,
removing fields, and undoing or redoing edits before saving a new revision.

Envelopes support up to 16 PDFs, 16 MiB of source PDF bytes in total, 32 recipients and 256
signature or initials fields. Positions and PDF pages start at 1. Field coordinates are in
points from the upper-left of the displayed page. PDFs must be supported by the signing
engine's page and stamping checks.

## Generate and send in one call

Send an idempotency key with `POST /cloud/v1/envelopes:generate-and-send`. The command
accepts a registered template ID and digest, template data, optional prepared attachments
and the recipients. The response has status 202 and a location under `/cloud/v1/operations`.
The server stores the frozen render request and resumes work from PostgreSQL after restart.
An available operation references the envelope. A failed operation reports its error and
creates no invitations. Reuse the same key and request bytes to retrieve the same operation.
Provide optional `sendAt` as an RFC 3339 instant to hold a command until its scheduled time.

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

## Events and reporting

Read a sender's events at `/cloud/v1/envelopes/{id}/events?after=0`, using the returned
cursor on the next request. The streaming variant accepts `Last-Event-ID` to replay later
events. Events record sending, recipient decisions, revocation and publication.

`GET /cloud/v1/reports/envelopes` summarizes a workspace's delivery and completion counts,
mean completion time, number of documents sent and completion rate. Filters `from` and `to`
bound the send cohort in RFC 3339, with the upper bound excluded. Use `template` to filter
by the primary document's template. The same metrics are available with `format=csv`.

## Organization administration and subscription billing

Set `organization` on the signing grants for workspaces that belong together. An existing
grant without an organization creates a group named after its project. Grants with
`organizationAdmin: true` can read the workspace list, update the group's display name
with a version check, and read its usage ledger through `/cloud/v1/organization`.
Document and envelope routes continue to use the workspace in the caller's grant.

The usage ledger records each sent envelope exactly once, with its workspace and document
count. Use those records to reconcile document usage with a billing system.

To connect subscription billing, first associate a Stripe Customer by setting
`stripeCustomerId` in an organization grant. In a Stripe sandbox, configure
`PRESSJET_CLOUD_STRIPE_WEBHOOK_SECRET` for `/cloud/v1/billing/stripe/webhook`. Checkout
also uses `PRESSJET_CLOUD_STRIPE_KEY`, `PRESSJET_CLOUD_STRIPE_PRICE_ID`, and the HTTPS
`PRESSJET_CLOUD_STRIPE_RETURN_URL`. The default mode accepts Stripe test events.
The organization admin creates hosted Checkout links through
`POST /cloud/v1/organization/checkout`. Signed webhook events are deduplicated, and a
clearly older event cannot replace a newer subscription state. Simultaneous, conflicting
events mark the subscription for reconciliation.

## Verify a completed envelope independently

Provide the final PDFs in envelope order and a trusted public PEM certificate. To verify the
exact source revision bytes as well, supply all of the originals in the same order.

```sh
python3 scripts/verify_signing_agreement.py final-1.pdf evidence.p7m \
  --document final-2.pdf --trust-anchor root.pem \
  --original original-1.pdf --original-document original-2.pdf \
  --certificate completion-certificate.pdf
```

The verifier checks the CMS manifest, the certification on every final PDF, the review
hash and the receipt references between stages. The proof includes approvals as well as
the acceptances that produced visible marks. The final PDFs and proof use the service's
configured sealing certificate.
