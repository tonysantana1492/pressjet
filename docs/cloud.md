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
Follow [SMTP setup](cloud/email.md#deliver-email-with-an-smtp-relay) to configure transactional email and start a separate
`mail` process. Set [company registration](cloud/team-and-sign-in.md#public-company-registration) before making signup available.
The workspace administration panel can show the installed version and look up the latest published release.
Follow [rollout and recovery](cloud/operations.md#production-rollout-and-recovery) before upgrading either process.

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

## What PressJet Cloud includes

| Guide | What it covers |
| --- | --- |
| [Envelopes: prepare, send and track](cloud/envelopes.md) | Prepare an envelope of up to 16 PDFs for up to 128 recipients, place fields on the pages, choose the signing order and send it; then find, follow and download agreements. |
| [Envelope templates, bulk send, forms and workflows](cloud/templates-and-bulk-send.md) | Reuse documents, recipients and fields as envelope templates, send one agreement per CSV row, publish public forms anyone can sign, and chain agreements with conditional workflows. |
| [Embedded signing](cloud/embedded-signing.md) | Show the signing page inside your own application in an iframe and react to its events. |
| [Webhooks, events and reports](cloud/webhooks-and-reports.md) | Receive signed webhooks when agreements change, follow the event stream, and export agreement reports. |
| [Email delivery](cloud/email.md) | Send invitations, reminders and completion notices through your SMTP relay. |
| [Team, roles and sign-in](cloud/team-and-sign-in.md) | Invite teammates with roles, sign in with OIDC single sign-on, Google, Microsoft or an email link, and open a public workspace for company sign-up. |
| [Certificates, remote and qualified signatures](cloud/certificates.md) | Let signers sign with their own certificates, a remote certificate through CSC, or advanced and qualified signatures and ID cards through eID Easy, and seal completed envelopes with timestamps. |
| [Organizations, plans and billing](cloud/billing.md) | Administer organizations, set monthly plan limits and bill subscriptions and usage through Stripe. |
| [Security, privacy and compliance](cloud/security-and-compliance.md) | Control public verification, access codes, retention and backups, keep a tamper-evident audit chain with SIEM export, and turn on regulated records. |
| [Deploy, verify and recover](cloud/operations.md) | Validate a deployment, verify completed envelopes independently, and roll out upgrades with a recovery plan. |
