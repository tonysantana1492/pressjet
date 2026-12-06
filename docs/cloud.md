# PressJet Cloud

PressJet Cloud is a self-hosted electronic signature platform. It runs on the PressJet Sign server
and adds multi-document envelopes (up to 16 PDFs and 128 recipients), signer, approver, witness,
reader and copy roles, eleven field types placed visually on the page, reminders, deadlines,
delegation, email codes and private access codes, embedded signing, signed webhooks, envelope
templates, CSV bulk send, public forms, conditional workflows, teams with OIDC single sign-on and
MFA, a tamper-evident audit chain, a public verification page, remote and qualified signatures
through CSC and eID Easy, and Stripe billing. You deploy it on your own infrastructure; PressJet
does not offer a hosted service yet.

Start [PressJet Sign](signing.md#start-pressjet-sign), the sealing worker and, for
email delivery, the mail worker. The Cloud API is served by the same server at `/cloud/v1`. On this
service, the project in each configured signing grant scopes the sender's workspace. Recipient
requests use the invitation token rather than a project credential.

The [Cloud API specification](../spec/cloud.openapi.yaml) describes the request bodies, identifiers
and authorization. Template IDs and digests are available from `GET /cloud/v1/templates`.

## Guided self-hosted installation

From a PressJet source checkout with a built or installed PressJet binary, initialize a local
evaluation. The commands use a persistent PostgreSQL volume and bind the database to loopback.

```sh
python3 scripts/setup-signing-cloud.py init "$PWD/pressjet-local"
docker run -d --name pressjet-cloud-db --env-file pressjet-local/postgres.env \
  -p 127.0.0.1:55432:5432 -v pressjet-cloud-db:/var/lib/postgresql/data postgres:17-alpine
docker exec pressjet-cloud-db pg_isready -U pressjet -d pressjet_cloud
python3 scripts/setup-signing-cloud.py start "$PWD/pressjet-local" serve --binary ./pressjet
```

In a second terminal run `python3 scripts/setup-signing-cloud.py start "$PWD/pressjet-local" worker --binary ./pressjet`.
Open `http://127.0.0.1:8091/` and use the bootstrap credential stored in `pressjet-local/owner.key`
to enter the panel. Assign the workspace administrator a browser session, then enroll their
authenticator. Keep the configuration directory outside the checkout for a long-lived deployment.

For an HTTPS installation, set `PRESSJET_SIGNING_P12_PASSPHRASE` through your secret manager and initialize
with `--origin https://your-cloud.example --signing-p12 /private/workspace-seal.p12`. Run the server and workers
under a supervisor. Route the trusted HTTPS reverse proxy to the chosen application port.
Follow [SMTP setup](#deliver-email-with-an-smtp-relay) to configure transactional email and start a separate
`mail` process. Set [company registration](#public-company-registration) before making signup available.
The workspace administration panel can show the installed version and look up the latest published release.
Follow [rollout and recovery](#production-rollout-and-recovery) before upgrading either process.

## Workspace integration keys and agreement policy

In **Workspace administration**, enroll an authenticator and verify a current code. Create a
time-limited **Read** key for agreement metadata, events, documents and reports, or **Read and send**
for document preparation, agreement creation and deadline changes. Copy the bearer token during creation
and store it in your application's secret manager. The panel displays the metadata on later visits.
Revoke a key when retiring an integration. A key also stops working when it expires or its issuing
admin's access changes. Use the workspace browser session for team, billing and security administration.

The same panel lets administrators publish additional consent text and require regulated records for new
agreements. Each new envelope stores the consent shown when it was sent. Its receipts include the text and
its version, even after the workspace changes the text. Changes use a version check to prevent concurrent
administrators from overwriting newer settings. Required regulated records apply to API sends, drafts,
batches and public forms and require email delivery. Legacy sends from that workspace are blocked. Check your intake and templates before turning on the
policy. Use the [deployment validation and evidence pack](cloud-validation.md) to record qualification and
operating evidence.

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

## Deliver email with an SMTP relay

Set `PRESSJET_SIGNING_EMAIL=smtp` on `pressjet signing serve` and `pressjet signing mail`.
Both processes use the same `PRESSJET_SIGNING_ORIGIN` HTTPS origin, PostgreSQL database and
`PRESSJET_SIGNING_LINK_SECRET`. Any custom signer page in the grants also uses HTTPS.
The signing listener still runs on loopback behind the HTTPS reverse proxy.

The mail worker uses the following settings.

| Setting | Value |
| --- | --- |
| `PRESSJET_SIGNING_SMTP_HOST` | Relay hostname |
| `PRESSJET_SIGNING_SMTP_FROM` | Relay-authorized mailbox, optionally with a display name |
| `PRESSJET_SIGNING_SMTP_USERNAME` | SMTP authentication username |
| `PRESSJET_SIGNING_SMTP_PASSWORD_FILE` | Path to the worker's SMTP password file |
| `PRESSJET_SIGNING_SMTP_TLS` | `starttls` by default, or `implicit` for TLS at connection start |
| `PRESSJET_SIGNING_SMTP_PORT` | Optional override, with defaults of 587 for STARTTLS and 465 for implicit TLS |
| `PRESSJET_SIGNING_SMTP_CA_FILE` | Optional PEM trust certificate for a private relay |

The worker checks the relay certificate against its configured hostname before authenticating.
Invitations, verification codes and completion emails use the durable outbox. Temporary failures
are retried. The panel reports when the relay accepts a message.

Each worker claims only deliveries for its configured mode. The envelope keeps the mode it
was sent with, so existing test messages stay with the `local` worker. Use `.test` addresses
in the local test flow. Upgrade both the server and worker before enabling SMTP.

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

### Workspace settings and public verification

Workspace administrators can set a signing name, upload a PNG logo, select the accent color
and edit the allowed origins for embedded signing. App URLs in the operator-managed grant
also apply. The configured signing name appears on signing notification emails.

Public verification is off by default. Enabling it applies to agreements sent while it is
enabled. Turn it off to stop matching documents from the workspace. At `/verify`, the
browser computes the PDF's SHA-256 digest and sends the digest for an exact match.
The response contains a boolean. For trust-chain or evidence verification, use the
independent verification flow below.

Set a signed-file retention period from seven days to ten years, or leave it blank to
keep files indefinitely. The policy is fixed when an agreement is sent and starts when
the signed PDF is published. After the deadline the worker removes signed PDFs,
completion evidence and intermediate certificate revisions. Reports and tracking keep
the delivery status and fingerprints. Download records that need longer retention
before the deadline.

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

The agreement list and `GET /cloud/v1/envelopes/{id}/thumbnail` display a small PNG of the first
page of the first document. The preview has the same workspace access rules as the agreement.
After a recipient clears the configured access checks, their first active review records a
`viewed` event. The signing worker records `expired` once for an overdue open agreement and stops
pending reminders. Both events appear in history, SSE replay and configured webhook deliveries.

Read a sender's events at `/cloud/v1/envelopes/{id}/events?after=0`, using the returned
cursor on the next request. The streaming variant accepts `Last-Event-ID` to replay later
events. Events record sending, recipient decisions, revocation and publication.

The signing service can also POST these events to configured webhooks. Set
`PRESSJET_SIGNING_WEBHOOKS_FILE` to a JSON file keyed by workspace and then destination
ID. Each destination has a `url` and a `secret`, which is a random 32-byte key encoded
as base64url without padding. Use HTTPS for deployed destinations. A local test
destination can use HTTP on a literal loopback address.

```json
{
  "demo-workspace": {
    "crm": {
      "url": "https://crm.example.com/webhooks/pressjet",
      "secret": "REPLACE_WITH_A_BASE64URL_ENCODED_32_BYTE_KEY"
    }
  }
}
```

Run `pressjet signing serve` with the same file on each replica. Restart the service to
load destination changes. Events created after a destination is registered get their own
delivery records. Changing a destination's URL disables delivery of records for the
previous URL. To rotate only the key, update the receiving service to accept both keys
temporarily and restart the sending replicas with the new key.

Each body contains `id`, `type`, `envelopeId`, `occurredAt` and the sender API path
`url`. Use `envelope.viewed` to track the first authorized review and `envelope.expired`
to track a missed deadline. `envelope.published` signals the final PDFs and evidence are ready. The receiving service verifies the
`PressJet-Webhook-Signature` header using
HMAC-SHA-256 over the exact bytes of `<timestamp>.<body>`. The timestamp is UNIX seconds
from `PressJet-Webhook-Timestamp`. Compare the signature to `v1=` followed by the
base64url digest without padding and reject stale timestamps. Each attempt refreshes
the timestamp while preserving the event body. Use the event ID to deduplicate and
the sender API to reconcile current state when deliveries arrive out of order.

For a Python receiver, the following example stores each authenticated event in a
durable inbox before acknowledging the request. Provision the inbox table once and
give each configured subscription a stable `source` value. Pass the raw body and the
configured, decoded keys to `enqueue_event`. Process the committed inbox rows
independently of the HTTP request.

```sql
CREATE TABLE pressjet_inbox (
  source TEXT NOT NULL,
  event_id INTEGER NOT NULL,
  body BLOB NOT NULL,
  PRIMARY KEY (source, event_id)
);
```

```python
import base64
import hmac
import json
import time

def enqueue_event(db, source, active_keys, timestamp, signature, raw_body):
    if (not timestamp or len(timestamp) > 20 or not timestamp.isascii()
            or not timestamp.isdecimal() or abs(time.time() - int(timestamp)) > 300):
        return 401
    if not signature or len(signature) != 46 or not signature.isascii():
        return 401
    signed = timestamp.encode("ascii") + b"." + raw_body
    valid = False
    for key in active_keys:
        digest = hmac.digest(key, signed, "sha256")
        encoded = base64.urlsafe_b64encode(digest).rstrip(b"=").decode("ascii")
        valid |= hmac.compare_digest(signature, "v1=" + encoded)
    if not valid:
        return 401
    with db:
        event = json.loads(raw_body)
        db.execute(
            "INSERT INTO pressjet_inbox (source, event_id, body) VALUES (?, ?, ?) "
            "ON CONFLICT (source, event_id) DO NOTHING",
            (source, event["id"], raw_body),
        )
    return 204
```

Return a 2xx response to acknowledge a delivery. The service retries failed requests
with backoff for up to five attempts. The sender's **Webhook deliveries** panel lists
attempts and lets the sender retry failures for an active destination. In the API, use
`GET /cloud/v1/envelopes/{id}/webhook-deliveries` to inspect status and attempt counts.
Pass the returned `after` cursor to read the next page. To retry a failed delivery
to a matching active destination, send
`POST /cloud/v1/envelopes/{id}/webhook-deliveries/{event}/{target}/retry`.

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

## Embedded signing

Set the exact HTTPS origins in **Workspace settings** or in `embedOrigins` on the signing
project grant. These origins can host the signing UI. Use HTTP with a loopback IP for local development. Your application's backend
should authorize the current user for the recipient role before calling
`POST /cloud/v1/envelopes/{id}/embed-sessions` with `{"role":"cliente","origin":"https://app.example.com"}`.
The response includes a recipient URL, session ID and remaining lifetime of at most 600 seconds.
Pass the URL to that recipient's browser and use it as the iframe's `src`. The fragment carries
the session credential. Keep the URL out of logs and restrict it to the intended recipient.

```javascript
const signingFrame = document.querySelector("#agreement-signing");
window.addEventListener("message", event => {
  if (event.origin !== "https://sign.example.com" ||
      event.source !== signingFrame.contentWindow ||
      event.data?.type !== "pressjet.signing") return;
  if (event.data.status === "signed" || event.data.status === "declined") refreshAgreement();
});
signingFrame.src = session.url;
```

Use an iframe with a descriptive title. The signing page sends `ready`, `signed` and `declined`
messages. Use the authenticated envelope endpoint or webhook for your application's durable
record, including when later signers are still pending. Email verification applies inside the
iframe when the agreement requires it. Revoke an outstanding session with
`DELETE /cloud/v1/embed-sessions/{id}`.

## Exportable agreement reports

Open **Reports** from the workspace and select a date range and, optionally, a primary document
template. Export the displayed figures as CSV or JSON. Organization administrators can export
an aggregate across workspaces or filter it to one workspace. Figures include agreements by
status, documents sent and completed, pending signatures, completion rate and mean completion
time in seconds. The report counts pending signers and witnesses, including later signing stages.

Use `GET /cloud/v1/reports/envelopes` with RFC 3339 `from` and `to` timestamps to filter by send
date. The upper bound is exclusive. Pass `template`, `scope=organization` and `workspace` as
needed, and use `format=csv` to download the CSV response directly.

## Workspace members and permissions

The **Manage team** page adds and updates workspace members. Set `teamAdmin: true` on
a workspace's service credential to enable team administration. An organization admin's
credential can also administer members in its own workspace. Use a stable account ID
from your identity system as the member's `externalId`. Each workspace can assign the
same account a different role. The backend can resolve the account with
`GET /cloud/v1/team/members?externalId=...` before issuing its panel link.

| Role | Permissions |
| --- | --- |
| Administrator | Manage members and review access changes, plus the sender's permissions. |
| Sender | Prepare and send agreements, work on their own drafts and manage sent agreements in the workspace. |
| Viewer | Track sent agreements and download available envelope artifacts. |

Unsent revisions and drafts created in a member session belong to that member. Sending an
envelope shares its PDF revisions with the workspace. The draft itself stays private.
Viewers receive document and status details through sent envelopes. Active signer links
remain available to senders. Organization billing and automation configuration use
service credentials with their existing grants.

Use `POST /cloud/v1/team/members/{id}/panel-links` from a trusted backend after it
authenticates the member in your application. The backend uses its team administrator
service credential and redirects the browser to the returned URL. The link is scoped
to the member and workspace and can be used once within five minutes. The resulting
session expires after eight hours. Changing a member's role or activation status
invalidates the member's existing links and sessions. Display-name corrections appear
in existing sessions.

The team API lists and creates members at `/cloud/v1/team/members`. Update a member
with `PUT /cloud/v1/team/members/{id}` and their current `version`. Read changes to
roles and activation at `/cloud/v1/team/events` with the returned pagination cursor.

### Workspace single sign-on

To enable OpenID Connect, set `PRESSJET_SIGNING_PANEL_ORIGIN` to the panel's public HTTPS
origin and point `PRESSJET_SIGNING_OIDC_FILE` at a JSON file readable only by the signing
service. The JSON keys identify provider connections, and their labels appear on the
sign-in page. A connection uses the workspace of its `projectKeyId`, which must name an
enabled secret key with team administration.

```json
{
  "acme": {
    "label": "Acme Workspace",
    "projectKeyId": "acme-team",
    "issuer": "https://id.example.test/realms/acme",
    "authorizationEndpoint": "https://id.example.test/realms/acme/protocol/openid-connect/auth",
    "tokenEndpoint": "https://id.example.test/realms/acme/protocol/openid-connect/token",
    "jwksUri": "https://id.example.test/realms/acme/protocol/openid-connect/certs",
    "clientId": "pressjet-panel",
    "clientSecret": "replace-with-the-provider-client-secret",
    "tokenAuth": "client_secret_basic"
  }
}
```

Copy the issuer and endpoints from the provider's discovery document. Register a
confidential client for the authorization code flow with PKCE S256, RS256 ID tokens and
the `openid` scope. Register `https://sign.example.test/v1/signing/oidc/acme/callback`
using your panel origin and connection ID. The service also accepts `client_secret_post`
as `tokenAuth`. Loopback HTTP endpoints are available when the panel also runs on loopback.
Configure your proxy to omit callback query strings from access logs.
[OpenID Connect Core](https://openid.net/specs/openid-connect-core-1_0.html) ·
[PKCE](https://www.rfc-editor.org/rfc/rfc7636.html)

In **Manage team**, add or edit a member, choose the provider, and enter the account's
exact `sub` claim for this client. The service matches issuer, client and subject within
that workspace. It uses the existing team's roles without auto-enrolling accounts.
Changing or removing a member's connection invalidates their current panel credentials.
Existing drafts and agreement access stay with the same member record. Signing out ends
the PressJet session. The identity provider controls its own session.

The team API accepts `"oidc": {"provider": "acme", "subject": "provider-subject"}` on
creation or update. Use `"oidc": null` on update to unlink an account, or omit it to keep
the current connection. `externalId` may be omitted when creating a member with OIDC.
`oidcLinked` reports whether a member is linked, and `oidcChanged` identifies changes in
the audit feed. Removing the connection from the service configuration invalidates its
outstanding authorization attempts and OIDC sessions after restart.

## Public company registration

Configure public access in `PRESSJET_SIGNING_OIDC_FILE`. A generic public provider
uses the workspace example above with `publicSignup` in place of `projectKeyId`.
Its RS256 ID token must report a verified email. Register the callback using the
panel origin and the provider's configuration ID.
[OpenID Connect claims](https://openid.net/specs/openid-connect-core-1_0.html#StandardClaims)

### Google and Microsoft sign-in

Register a web OAuth client with each provider. Add them to
`PRESSJET_SIGNING_OIDC_FILE` using the client ID and secret supplied by each portal.
PressJet uses the provider's authorize, token and signing-key endpoints directly.

```json
{
  "google": {
    "publicProvider": "google",
    "publicSignup": true,
    "clientId": "example.apps.googleusercontent.com",
    "clientSecret": "replace-with-the-google-client-secret"
  },
  "microsoft": {
    "publicProvider": "microsoft",
    "publicSignup": true,
    "clientId": "replace-with-the-microsoft-client-id",
    "clientSecret": "replace-with-the-microsoft-client-secret"
  }
}
```

With a panel origin of `https://sign.example.test`, register these web redirect URIs:

- Google uses `https://sign.example.test/v1/signing/oidc/google/callback`.
- Microsoft uses `https://sign.example.test/v1/signing/oidc/microsoft/callback`.
  Select an app registration supporting accounts in any organizational directory and
  personal Microsoft accounts to permit both through the common endpoint.

[Google OpenID Connect](https://developers.google.com/identity/openid-connect/openid-connect) ·
[Microsoft OpenID Connect](https://learn.microsoft.com/en-us/entra/identity-platform/v2-protocols-oidc)

On `/register`, the administrator enters the company name, their name and work email.
After the provider authenticates their account, PressJet delivers a one-time verification
link using its signing mail worker. Opening the link in the same browser creates the
private workspace and administrator. Enable signing email delivery and run
`pressjet signing mail` for direct signups. Returning accounts use their original
provider and its signed issuer and subject to reopen the workspace. Microsoft accounts
are scoped by tenant. Set `publicSignup` to `false` on each connection to pause new
registrations while keeping sign-in available.

### Email sign-in

For passwordless email, set `PRESSJET_CLOUD_EMAIL_ACCESS=signup` in both the signing
server and the `pressjet signing mail` worker. Configure `PRESSJET_SIGNING_PANEL_ORIGIN`
on the server and use the existing SMTP settings and shared signing link secret.
The `signin` setting pauses new email registrations and keeps returning email sign-in
available. Set `off` to disable email access and its sessions. A link expires after
10 minutes and is confirmed once from the browser that requested it. The server limits
delivery to one email per address per minute. Email accounts opened directly in PressJet
use their own verified mailbox identity. Use the original method when returning to an
existing workspace.

### Using a public workspace

The administrator can upload a PDF from **Send for signature**, choose how many people
must sign, assign their signature fields, send the agreement and view organization usage.
Public registration creates the workspace owner. Configure Stripe customers and usage rates separately.

### Invite teammates to a public workspace

With `PRESSJET_CLOUD_EMAIL_ACCESS=signin` or `signup` and the signing mail worker running,
the owner or an administrator opens **Manage team** and enters the teammate's name,
work email and role. The invitation expires after seven days and can be revoked while
pending. The invitee opens it, requests a verification link and confirms that link
in the same browser. PressJet creates the membership once and records the inviter in
**Access history**. Returning teammates use **Sign in with email**.

The same verified mailbox can hold different roles in distinct workspaces. The workspace
picker appears when the email session has access to more than one. Access follows the
selected workspace, and switching preserves the session's expiration. Changing a member's
role or activation invalidates their session. The workspace owner retains administrator
access and controls the public organization's billing settings.

For integrations, use `GET` and `POST /cloud/v1/team/invitations` to list and queue
workspace invitations and `DELETE /cloud/v1/team/invitations/{id}` to revoke one.
The recipient starts browser verification at `POST /cloud/v1/team/invitations/verify`
and confirms the emailed proof at `POST /cloud/v1/email-access/confirm`.

## Organization administration and subscription billing

Set `organization` on the signing grants for workspaces that belong together. An existing
grant without an organization creates a group named after its project. Grants with
`organizationAdmin: true` can read the workspace list, update the group's display name
with a version check, and read its usage ledger through `/cloud/v1/organization`.
Document and envelope routes continue to use the workspace in the caller's grant.

The usage ledger records each sent envelope exactly once, with its workspace and document
count. Use those records to reconcile document usage with a billing system.

### Monthly plan limits

Set `PRESSJET_CLOUD_PLANS_FILE` to an optional JSON file that assigns a configured
organization to a named plan.

```json
{
  "plans": {"starter": {"monthlyDocuments": 100}},
  "organizations": {"acme": "starter"}
}
```

The limit counts Cloud documents sent across the organization's workspaces during the
current UTC calendar month. A successful retry of an existing send uses the same ledger
entry. A new send that exceeds the remaining allowance returns `422 usage_limit_reached`.
The same rule applies to drafts, direct sends and automation. In-flight signing, access
to evidence and cancellation remain available. The organization response includes the
plan, documents sent, remaining allowance and next reset. Plans and customer assignments
stay in the operator's configuration. Assign none to leave limits disabled.

To connect subscription billing, first associate a Stripe Customer by setting
`stripeCustomerId` in an organization grant. In a Stripe sandbox, configure
`PRESSJET_CLOUD_STRIPE_WEBHOOK_SECRET` for `/cloud/v1/billing/stripe/webhook`. Checkout
also uses `PRESSJET_CLOUD_STRIPE_KEY`, `PRESSJET_CLOUD_STRIPE_PRICE_ID`, and the HTTPS
`PRESSJET_CLOUD_STRIPE_RETURN_URL`. The default mode accepts Stripe test events.
The organization admin creates hosted Checkout links through
`POST /cloud/v1/organization/checkout`. Signed webhook events are deduplicated, and a
clearly older event cannot replace a newer subscription state. Simultaneous, conflicting
events mark the subscription for reconciliation.

### Usage invoices

PressJet calculates document usage from its own ledger. Set
`PRESSJET_CLOUD_USAGE_RATES_FILE` to a JSON file that maps organization IDs to
the price of each sent document. `unitAmount` uses the currency's minor unit.
The first rated send of a UTC month fixes the price and currency for that
organization until the following month. Sends recorded before pricing was
enabled remain in the usage ledger.

```json
{
  "acme": {"currency": "usd", "unitAmount": 25}
}
```

An organization administrator can review a month in **Usage invoices** or call
`GET /cloud/v1/organization/usage/months/{month}` with a `YYYY-MM` month. The
preview shows the billable documents, rate and subtotal. Set
`PRESSJET_CLOUD_STRIPE_INVOICING_KEY` to a restricted Stripe key with invoice and
invoice-item access in the configured Stripe mode. The organization needs
its own existing Stripe Customer.

After the UTC month closes, an administrator can export a Stripe draft using
**Create Stripe draft** or `POST` on the same path. The draft contains one item
with the local subtotal. Review and finalize the invoice in Stripe when ready
to collect payment. Set aside the applicable sales tax or VAT configuration
during Stripe invoice review.
[Stripe draft invoices](https://docs.stripe.com/api/invoices/create) ·
[Stripe Tax on invoices](https://docs.stripe.com/tax/invoicing)

The organization, month and Stripe mode identify a single saved invoice. PressJet
records the operation and reuses its Stripe idempotency keys after a timeout or
restart. If one step stays unresolved for 23 hours, look up the operation ID
shown in the panel under the `pressjet_usage` metadata in Stripe before
reconciling it. Use separate Stripe keys and databases for sandbox and production.
[Stripe idempotent requests](https://docs.stripe.com/api/idempotent_requests)

## Individual certificate signatures

For certificate signing, send one PDF with one signature box and a separate stage per
signer. Supports up to 128 RSA signers and one PDF of up to 24 MiB. Each stage keeps its signed revision hash and PressJet stores the latest cumulative PDF. Size the worker response budget and provider capacity for the final signed and archived document.
In the sender panel, open **Individual certificates** and assign each signer the
SHA-256 fingerprint of their public DER certificate. Through the API, set
`certificateSha256` on every recipient. Assign the fingerprints before sending.

After viewing the PDF, a signer supplies their public DER certificate and any public
intermediates, downloads the digest and signs it with their own signing tool. The
private key stays with the signer. Upload the raw RSA PKCS#1 v1.5 signature over the
SHA-256 digest. For a local OpenSSL test identity, the digest can be signed as follows.

```sh
openssl pkeyutl -sign -inkey signer.key -in agreement-sha256.bin \
  -pkeyopt digest:sha256 -pkeyopt rsa_padding_mode:pkcs1 -out agreement.sig
```

API clients call `POST /cloud/v1/invitation/certificate/prepare` with the reviewed envelope digest,
signer name and base64 DER public certificates. Submit the returned request ID and the
base64 raw signature as `certificateSignature` on the normal invitation decision. PressJet
checks the signature on the exact prepared bytes before advancing the envelope. Each new
signature adds a PDF revision, preserving the preceding signatures. The completion
certificate and signed evidence identify the resulting PDF. Validate the individual
signatures with the applicable issuing trust anchors.

### Remote certificates through CSC

Configure `PRESSJET_CLOUD_CSC_PROVIDERS_FILE` with an operator-owned JSON file. Each entry
specifies the exact HTTPS `signHash` endpoint and the workspaces that can use it.

```json
{
  "issuer": {
    "signHashUrl": "https://issuer.example.com/csc/v2/signatures/signHash",
    "workspaces": ["workspace-id"]
  }
}
```

The integrating application obtains the public certificate and completes the provider's
credential authorization for the prepared digest. With the same invitation and any required
email verification proof, send `provider`, `requestId`, `credentialId`, `accessToken` and `sad`
to `POST /cloud/v1/invitation/certificate/csc`. Submit its response as `certificateSignature` on
the invitation decision. The adapter uses synchronous RSA PKCS#1 v1.5 and SHA-256
`signHash`. PressJet verifies the returned signature against the pinned certificate before
finalizing the PDF. An already returned signature can be retrieved with the same authorization
for that request. If the provider result is uncertain, obtain a fresh SAD before retrying.
PressJet saves an authorization digest for idempotency and passes the access token and SAD
to the provider on demand. See the [CSC API specification](https://cloudsignatureconsortium.org/wp-content/uploads/2025/11/csc-api.pdf).

To let the invited signer authorize a CSC signature from the PressJet signing page, add
an `oauth` entry to the provider configuration. It contains `label`, `authorizeUrl`,
`tokenUrl`, `clientId`, optional `clientSecret` for a client using the token request body,
and `credentials` keyed by the signer's public certificate SHA-256 fingerprint. Each
credential contains `credentialId`, the base64 DER `certificate` and an optional DER
`chain`. Register the exact callback `{panelOrigin}/cloud/csc/callback/{provider}`
with the provider.

The signer reviews the PDF, selects the provider, and authorizes one signature in a new
tab. PressJet uses OAuth authorization code with PKCE and the CSC `credential` scope,
bound to the digest of the prepared revision. The callback exchanges the code and uses
the credential-scoped token as the bearer for `signHash`. The invitation session reads
the signature result and submits the decision through the regular signing flow. An
installation can leave this option off and continue to use the service-token and SAD API.

### Hosted recipient identity through eID Easy

Enable the hosted identity check by placing a private JSON file at
`PRESSJET_CLOUD_EIDEASY_IDENTITY_FILE` on every signing HTTP replica. Register
`{panelOrigin}/cloud/eid/callback` with your eID Easy application and enable the national
eID or mobile identity methods you want to accept. Use the method codes returned in
`current_login_method`. Use `https://test.eideasy.com` for sandbox and
`https://id.eideasy.com` for production.

```json
{
  "origin": "https://test.eideasy.com",
  "clientId": "your-client-id",
  "clientSecret": "your-client-secret",
  "workspaces": ["workspace-id"],
  "methods": ["ee-id-login"]
}
```

Choose **Verify signers' legal names with eID Easy** in the sender panel, or send
`auth: "eid_easy"` with the correct `expectedName` for the decision maker. The recipient
uses the hosted identity page and returns to the PressJet invitation. PressJet checks the
provider-reported given and family name against the expected name, allowing case and
whitespace differences. The verified session is bound to the same browser and invitation
for 20 minutes. If the workspace requires verification at the point of decision, the
recipient verifies again against the exact decision digest. Receipts include the
verification method. Identity numbers, dates of birth and provider tokens are transient.
Keep names as they appear on the identity credential. This option is for the first-party
signing page and verifies identity for the agreement; personal certificate signing has its own controls.
See the [eID Easy hosted identity flow](https://docs.eideasy.com/authentication/eideasy-authentication-page-flow).

### Hosted advanced and qualified signatures through eID Easy

Create an eID Easy signing application and authorize the signing return URL
`{panelOrigin}/cloud/eid-sign/callback`. Provision its client credentials and operator-approved
issuer certificates in a private JSON file referenced by `PRESSJET_CLOUD_EIDEASY_SIGNING_FILE`.

```json
{
  "origin": "https://test.eideasy.com",
  "clientId": "",
  "secret": "",
  "workspaces": ["workspace-id"],
  "assuranceAnchorsFile": "/private/eid-easy-issuers.pem"
}
```

Set `PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL=B-LTA`, the timestamp service, the archive trust
bundle and revocation access. Confirm that the signing methods enabled for the provider's app
return detached CAdES signatures compatible with the approved issuers. Choose **eID Easy** and the
advanced or qualified policy in the sender panel, or set `certificateProvider: "eid_easy"` and
`certificatePolicy: "advanced"` or `"qualified"` on an API request. Send one PDF, list certificate
signers in individual sequential stages, and specify their legal names. The provider issues or selects
the certificate as part of the hosted session.

PressJet prepares the PDF and supplies its signing digest and a generic filename to eID Easy.
When the recipient returns to the original browser, PressJet verifies the returned signature and
the certificate's name and chain. The qualified policy also checks the certificate's ETSI qualification
and signing-device statements. The sealing worker verifies the archive before release.
The existing direct certificate, CSC and card workflows remain available.
[eID Easy detached PDF signing](https://docs.eideasy.com/electronic-signatures/api-flow-with-file-hashes-pdf.html)

### ID cards through eID Easy

Set `PRESSJET_CLOUD_EIDEASY_WIDGET_URL` to the configured eID Easy URL for your client and
RSA-compatible method, in the form `https://id.eideasy.com/signatures/integration/{client_id}/{method}`.
A certificate signer can then select **Use an eID card** after reviewing the PDF and consenting.
The widget reads the public certificate and signs the prepared digest using the signer's device.
The recipient submits the decision to PressJet, which verifies the certificate pin and signature.
Use your eID Easy account's domain and method settings and confirm the supported device in its
sandbox before production. See the [embedded ID card documentation](https://docs.eideasy.com/embedded-id-card-signatures/).

The `pressjet signatures prepare` and `complete` commands also support offline signing.
The request file contains the prepared PDF. Keep it under the caller's control between
preparation and completion. Its `signingDigest` field is the base64 digest to sign.

## Timestamped Cloud seals

Set `PRESSJET_CLOUD_SEAL_LEVEL` on the sealing worker for ordinary envelopes to `B-B`
(default), `B-T`, `B-LT` or `B-LTA`. Levels above B-B require
`PRESSJET_TSA_URL` and can use `PRESSJET_TSA_AUTHORIZATION`. B-LT and B-LTA also
require trusted PEM anchors in `PRESSJET_TRUST_ANCHORS` and an explicit
`PRESSJET_REVOCATION_HOSTS` allowlist. Run sealing replicas with the same profile and
trust configuration. The worker publishes the envelope only after it completes the
selected profile for every PDF. The signed evidence records the final fingerprints
and the applied profile. Individual certificate envelopes keep the signatures already
applied by the signers.

## Verify a completed envelope independently

Provide the final PDFs in envelope order and a trusted public PEM certificate. To verify the
exact source revision bytes as well, supply all of the originals in the same order.

```sh
python3 scripts/verify_signing_agreement.py final-1.pdf evidence.p7m \
  --document final-2.pdf --trust-anchor root.pem \
  --original original-1.pdf --original-document original-2.pdf \
  --certificate completion-certificate.pdf
```

The verifier checks the CMS manifest, the final PDF hashes, the review hash and the
receipt references between stages. For the service seal, it checks the sealing certificate
on the final PDFs and proof. For individual certificate signatures, pass each issuing
root with `--signer-trust-anchor`. The verifier checks each recorded signature against
its PDF revision and keeps the service trust anchor for the evidence and completion certificate.

## Validate a deployment

Run the signing API and sealing worker with access to the same persistent PostgreSQL
database. Run the mail worker too when using SMTP. Serve the panel at a fixed HTTPS origin
through the reverse proxy and set `PRESSJET_SIGNING_PANEL_ORIGIN` to that origin. Keep the
signing link key, service certificate and provider credentials in the deployment's secret
configuration. Keep OIDC and Stripe invoicing settings unset until the corresponding
provider accounts are ready.

Use a test workspace to sign in with the configured OIDC client, send an agreement to
two signers, and verify the final PDF and evidence offline. With a rate configured for that
workspace's organization, compare the ledger and local subtotal with the Stripe test draft.
Exercise a quota with concurrent sends and confirm that the completed agreements remain
downloadable. Repeat after restarting the signing and sealing processes against the same database.

## Production rollout and recovery

Run the API, sealing worker and SMTP worker as separate services against the same PostgreSQL
database. Replicas use PostgreSQL claims and durable intent keys for retry and recovery.
Provide a loopback PostgreSQL endpoint or a Unix socket on each signing host. With a remote
database, terminate the secured database connection at a local proxy and manage its
credentials outside the application. Use a single consistent link secret and trusted
HTTPS panel origin across replicas. Treat workers with access to the PKCS#12 key as
signing infrastructure and scope access to that service separately.

| Variable | Default | Effect |
| --- | --- | --- |
| `PRESSJET_SIGNING_DB_CONNECTIONS` | 12 | Maximum connections per API, mail or sealing process |
| `PRESSJET_SIGNING_RUNTIME_THREADS` | 2 | Async runtime threads per process |
| `PRESSJET_CLOUD_COMMAND_SLOTS` | 1 | Concurrent generation and batch jobs per API process, up to the configured render workers and half the connection budget |
| `PRESSJET_WORKERS` | Available processors | Rendering and sealing worker subprocesses per process |

Budget database connections across all replicas. Increase concurrency with a representative
batch and watch oldest pending work, latency and error rate before changing worker capacity.
Keep the application version, environment configuration and externally protected signing
secrets associated with every encrypted database snapshot.

Use PostgreSQL tools that match the installed server version. The helper creates a
consistent database snapshot and restores it into a fresh database. Point
`PRESSJET_SIGNING_DATABASE_URL` at the primary for backup and the empty target for restore.

```sh
scripts/pressjet-cloud-db backup pressjet-cloud.dump
scripts/pressjet-cloud-db restore pressjet-cloud.dump
```

For a restore drill, use a private target with a test SMTP sink. Verify that the restored
workspace can read a completed agreement, download and independently verify each PDF
and evidence file, and finish a previously queued test envelope exactly once. Replace
the running installation only after the drill passes and the former workers have stopped.

## Workspace security and privacy

The enterprise controls are deployed in this order.

1. Apply the signing schema through the normal service startup. Existing Cloud envelopes, memberships and sessions retain their current policies until a workspace opts in or a member enrolls.
2. Enroll the workspace administrator at `/workspace/security`. PressJet accepts authenticator app codes and issues ten one-time recovery codes. Store the recovery codes outside the browser. Keep the signing link secret in the existing deployment secret store and include it in disaster recovery. The authenticator derives its secret from that key and a per-member salt. A link-secret rotation also invalidates existing authenticator setup keys and active private recipient codes. Plan account recovery before rotation.
3. Enable mandatory verification for workspace members if desired. Members enroll after signing in through their existing email or OAuth provider. An enrolled member verifies on each new panel session. Authenticator steps cannot be reused, recovery codes are single-use, and failed attempts are limited per member in PostgreSQL. Admin policy changes and access to recipient privacy data require verification within five minutes. Existing service integration keys still use their configured team administration grants.
4. Enable verification again at the point of signing, approving, witnessing or declining if the workspace needs it. The policy is retained on new Cloud agreements. All participants recording a decision must use an email code or private code. The second challenge is bound to the SHA-256 of the exact submitted decision, and the receipt carries the decision meaning and hash. The signed PDF and CMS evidence remain the records of the agreement.
5. Use `/workspace/privacy` to export recipient records by exact email, place a retention hold, review requests, or schedule cleanup. The scope is structured Cloud recipient data in one workspace. It covers the current recipient record, decision metadata, personal certificate staging data, access sessions and recipient event attributes for eligible envelopes. A request has a seven-day cancellation window. A hold freezes scheduled signed artifact expiry and blocks recipient erasure. A completed agreement stays ineligible until the signed artifacts have expired. Open and finalizing envelopes are protected. Holds applied after files have expired cannot restore them. Source PDFs, draft values, external copies, provider or mail records, backups and records unrelated to Cloud recipients have their own retention. Review request status and use the workspace security audit for administrative actions.

Upgrade the HTTP, mail and signing workers before enabling these policies. Protected invitations carry a version prefix that older signing binaries refuse, and the legacy panel grant view filters MFA-protected members. Endpoint availability can still differ during a rolling restart. Keep the upgraded workers serving any agreements that use the new controls.

### Private codes and shared mailboxes

For a private signing code generate 24 random bytes as 32 base64url characters and deliver it separately to its intended signer. Send its lowercase SHA-256 as `accessCodeSha256` with `auth: "external_code"`. PressJet sends the ordinary invitation independently and never emails the code. Sender-integrations should generate a new code per person and agreement. The panel can generate these codes on the sender's device before submission.

Shared mailboxes using email OTP still require different expected names and sequential stages. With a distinct private code and expected name for each signer, shared-mailbox signers can also sign in parallel. Published templates can select `external_code` for a role and supply its hash and expected name in each recipient assignment. CSV fields use `recipient.<role>`, `recipientName.<role>`, and `recipientCodeSha256.<role>`. The fixed recipients in a public form use secret-free template assignments. A pending external-code recipient's email can be corrected by submitting a new code hash with reassignment. Separately provide the replacement to that person.

### Archiving signatures made with personal certificates

Set `PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL` on signing workers to `B-T`, `B-LT` or `B-LTA` to archive completed agreements with participant certificates. The default is `B-B`. Use a configured RFC 3161 authority and, for the long-term profiles, the trust anchors and allowlisted revocation hosts required by `PRESSJET_CLOUD_SEAL_LEVEL`. Workers append document timestamps and the requested validation material. Each participant's original revision bytes and receipt hashes are preserved. The signed evidence reports the archive profile and the actual final PDF digest. Run the configured level on all signing workers for the deployment. A provider error leaves the agreement queued for retry. A PAdES profile describes the validation material included with a signature. The participants' certificate providers determine the level of identity assurance.

### Scheduled encrypted backups

Install PostgreSQL client tools, `age`, GNU coreutils and `flock` on the backup host. Configure the primary backup directory, a separately mounted secondary directory and an `age` public recipient using `PRESSJET_CLOUD_BACKUP_PRIMARY`, `PRESSJET_CLOUD_BACKUP_SECONDARY` and `PRESSJET_CLOUD_BACKUP_RECIPIENT`. Schedule `scripts/pressjet-cloud-backup daily` from the database host with the same PostgreSQL connection settings. The examples in [deploy/cloud-backup](../deploy/cloud-backup) run daily and catch up after downtime. Install both units, set the script location in the unit, create the dedicated `pressjet-backup` account, and provide the environment file for that deployment before enabling the timer. Give the account read access to PostgreSQL and write access to the backup destinations. Configure the scheduler to alert on a failed job. Keep the age recovery key on the recovery host.

The job publishes one encrypted snapshot per UTC day per pair of destinations. It validates the checksums in both locations and retries a missing replica using the already-published primary. It needs separate filesystems and fails if they resolve to the same device. Give the backup process exclusive write access to its destinations. Apply retention through the storage service, retain multiple dated snapshots, and monitor replica freshness. Take the database connection, signing link secret, signing identity, and provider configuration into account when recovering the deployment.

For a recovery drill, configure `PRESSJET_CLOUD_BACKUP_IDENTITY_FILE` on an isolated host and point `PRESSJET_SIGNING_DATABASE_URL` at a fresh database. Run `scripts/pressjet-cloud-backup restore /path/to/destination/YYYY-MM-DD` and verify agreement counts and document hashes before opening service traffic. Production directories, backup recipient, provider credentials and authority trust material are deployment settings.


## Enterprise records and provider assurance

### Audit chain and SIEM export

The security, team, panel sign-in and Cloud agreement events written after this migration also enter a separate linked log for each workspace. Each row links the preceding digest to its canonical UTF-8 JSON. The log contains actor and target identifiers and event outcomes. Recipient email, names, credentials and field values remain in the operational records outside the audit chain. Pre-migration events are still available through their original feeds.

Create a secret key with an empty `operations` array and `signVerificationCodes` set to `false` for the collector. Set `PRESSJET_CLOUD_AUDIT_READERS` on the HTTP service to a JSON map from that key ID to its workspace ID. Leave the collector key outside `PRESSJET_SIGNING_PROJECTS` so it has access only to the audit feed. Run `scripts/pressjet-cloud-audit.py --origin https://your-panel --workspace WORKSPACE_ID --checkpoint /var/lib/pressjet/audit.json` periodically with `PRESSJET_AUDIT_API_KEY` set. The script emits verified records as newline-delimited JSON, saves a checkpoint after printing, and resumes from that position. Deduplicate by workspace and position when delivering to a SIEM. Keep checkpoints in independent storage to spot missing history or a replaced chain. Collectors must treat database owners and restore operators as trusted until an external checkpoint commits the log prefix.

### Regulated records

1. Have each signer enroll a workspace account and its authenticator. An independent administrator confirms the member's identity and email from Account security using your documented procedure.
2. Choose the regulated record option when sending. Enter each confirmed address and choose the meaning of the signature. The agreement uses the confirmed names. The recipient signs in with the assigned workspace account to review and enters a fresh authenticator code to confirm the exact decision. An approved decision publishes a receipt with its meaning, time, confirmed member and decision fingerprint.
3. The record stays outside time-based signed-copy deletion and recipient erasure. Changing or withdrawing a confirmation blocks continued signing with that identity. Use the audit export and the downloaded PDF and manifest to inspect the record.
4. Qualify the deployed authentication, SMTP, database, backup and signing services before using them for records subject to 21 CFR Part 11. Use the verification matrix below alongside your own identity-proofing, validation, training and operating procedures.

| Control | Verification |
| --- | --- |
| Individual account bound to a confirmed signing identity | Confirm a second person's account. Exercise missing, foreign and revoked access with the invitation before review. |
| Re-authentication for the exact decision | Attempt to record a decision before entering the authenticator code, then change a field after verification. Both requests are refused. Check the accepted digest against the original decision. |
| Signature meaning, identity and record linkage | Compare the signed PDF, completion certificate and manifest. Verify the recorded decision digest, signer name, purpose and time. |
| Record preservation and audit continuity | Attempt erasure for a completed regulated record. Export two audit pages, alter a record and verify the collector detects it. Restore a backup and compare an independently retained audit checkpoint. |

### Advanced and qualified signing policies

For each approved CSC configuration set `assuranceAnchorsFile` to a PEM bundle of the provider issuers that the deployment is authorized to trust. Use the provider's enrolled signer certificates and hosted authorization. Set `PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL` to at least `B-LT` for advanced signing or `B-LTA` for qualified signing on the HTTP service and signing workers. Configure the RFC 3161 authority, signing and time-stamp trust anchors, and the revocation host allowlist. Senders can select the policy and approved provider per agreement. The worker checks the final archive using its embedded trust and revocation evidence before publication.

The qualified policy checks the signed ETSI statements for qualification, a qualified signature creation device, and electronic-signature certificate type. It requires trust from the approved issuer path plus a matching hosted CSC authorization for the invitation's document digest. Review issuer qualification against the applicable trusted list when approving providers and replacing anchors. The deployment operator confirms how the provider identifies signers. The example test uses a local provider, authority and revocation service.
