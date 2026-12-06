---
badge: Pilot
---

# Local native signing pilot

This guide describes the pilot. A workflow has up to 32 participants. See the
[workflow comparison](signing-workflows.md) for the storage-neutral signing API and each
integration's responsibilities.

For multiple PDFs, approvers, durable sending, and workspace operation, see the
[PressJet Cloud development API](cloud.md).

!!! note "Two ways to run signing"
    This pilot, `pressjet signing serve`, keeps agreements in its own PostgreSQL and sends the
    emails. To keep every signing record in your own database instead, any engine, and call
    stateless routes from an SDK, read [Signing with your own database](signing-library.md).

PressJet prepares a native contract template and records electronic acceptances
for up to 32 signers in sequential or parallel stages. The sender can open each invitation from
the local dashboard or send it to a local test inbox. After the last acceptance, a Rust worker
places each signer's marks, certifies the PDF once, and publishes it with signed evidence.

Use synthetic contracts and a test certificate. The HTTP listener binds to loopback, the PostgreSQL connection uses loopback or a Unix socket, and the email worker uses a loopback SMTP test server. The invitation proves access to the link. The organizational certificate seals the resulting PDF and evidence.

## Start the pilot

Build the current workspace with `cargo build --locked -p pressjet-server`. Use a local PostgreSQL database dedicated to the pilot. The application initializes its tables on startup. Use one local signing identity and keep it stable while processing the pilot's pending agreements. Each seal runs in its own worker process, which receives the signing key for that job only and is ended afterwards; the next job starts on a fresh one.

For a disposable database with Docker, start PostgreSQL on an unused local port.

```sh
docker run --rm -d --name pressjet-signing-db \
  -p 127.0.0.1:55432:5432 \
  -e POSTGRES_USER=pressjet -e POSTGRES_PASSWORD=local-pilot \
  -e POSTGRES_DB=pressjet_signing postgres:17-alpine
docker exec pressjet-signing-db pg_isready -U pressjet -d pressjet_signing
```

In the terminal for the API, set the database URL and sender configuration. You can use this key once to start a browser session, or issue an access link from your backend.

```sh
export PRESSJET_SIGNING_DATABASE_URL='host=127.0.0.1 port=55432 dbname=pressjet_signing user=pressjet password=local-pilot'
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
export PRESSJET_SIGNING_LINK_SECRET="$(python3 -c 'import secrets; print(secrets.token_urlsafe(32))')"
export PRESSJET_SIGNING_PROJECTS='{"default":{"project":"pilot","templates":["servicio"]}}'
export PRESSJET_TEMPLATE_DIR="$PWD/examples/signing"
export PRESSJET_PORT=8091 PRESSJET_WORKERS=1
target/debug/pressjet signing serve
```

Keep the same link secret when restarting the pilot. For multiple projects, configure secret keys with `PRESSJET_API_KEYS_FILE` and use the configured key IDs as keys in `PRESSJET_SIGNING_PROJECTS`. The project mapping grants signing access and lists the templates available to each key.

In a separate terminal, set the same database URL and give the worker its test PKCS#12 identity.

```sh
export PRESSJET_SIGNING_DATABASE_URL='host=127.0.0.1 port=55432 dbname=pressjet_signing user=pressjet password=local-pilot'
export PRESSJET_SIGNING_P12_BASE64="$(base64 -w0 spec/fixtures/test-signer.p12)"
export PRESSJET_SIGNING_P12_PASSPHRASE='pressjet-test'
export PRESSJET_WORKERS=1
target/debug/pressjet signing worker
```

Open the sign-in link from your account or use the project API key under **Use a project API key** at `http://127.0.0.1:8091`. Enter the contract terms and review the PDF. Enter the email address for each signer shown in the review, then send. In manual mode, the dashboard shows each invitation as its turn comes up. The signer reviews the contract, enters a name and confirms consent. The dashboard and the recipient page update as the agreement progresses, including when the PDF and evidence become available. Participant links last seven days and can download the final pair once it is available. The project key can recover an envelope by ID.

### Place signatures and initials on multiple pages

Number the signers in invitation order, starting at 1. Give each signer at least one full
signature box and add as many initials or additional signature boxes as the agreement needs,
up to 256 boxes total. The existing `sig:cliente` and `sig:empresa` template still maps to
the first and second signer.

- `sig:1` places the first signer's full name.
- `sig:1:initials:page-1` places the first signer's initials. Use a distinct suffix on each page.
- `sig:1:signature:last-page` places that signer's name in another location.
- `sig:2`, `sig:3`, and later numbers identify additional signers.

Each box must fit on one page and must not overlap another signing box. The template uses the
standard PDF profile. Each person reviews the same PDF and accepts once for all of their marks.
They enter initials when their boxes call for them. The signer page lists the relevant pages and
offers a PDF download.

Generate a five-page example with initials on the first four pages and signatures on the fifth.
Register the generated template ID in the project grant and supply text for each `page_1`
through `page_5` field.

```sh
python3 examples/signing/multi-page-template.py --signers 4 --pages 5 \
  > examples/signing/four-signers.template.json
```

Update the signing server and its mail and closing workers together before using numbered
templates or parallel stages. PostgreSQL upgrades existing two-signer envelopes when the signing service starts.

## Send automatic invitations to a local test inbox

Start Mailpit on unused loopback ports. Mailpit captures messages for testing.

```sh
docker run --rm -d --name pressjet-signing-inbox \
  -p 127.0.0.1:11025:1025 -p 127.0.0.1:18025:8025 axllent/mailpit:v1.30.6
```

Set `PRESSJET_SIGNING_EMAIL=local` in the API terminal before starting the server. Keep the same
link secret if restarting. Use a distinct address ending in `.test` for each signer, for example
`cliente@example.test` and `empresa@example.test`.

Start the mail worker in a third terminal with the same database URL and
`PRESSJET_SIGNING_LINK_SECRET` as the API. Give it the origin of the signing page and the Mailpit
SMTP port.

```sh
export PRESSJET_SIGNING_ORIGIN=http://127.0.0.1:8091
export PRESSJET_SIGNING_SMTP_PORT=11025
target/debug/pressjet signing mail
```

Review the contract, click **Send for signature** and open Mailpit at `http://127.0.0.1:18025`. The first stage's invitations are
queued with the envelope. To let people sign in parallel, choose the same stage for them in the sender panel. The next stage's invitations are queued once everyone in the current stage has signed. The
worker queues a completion notice for every signer when it publishes the artifacts. Each recipient
receives their own
download link in the completion notice. It stays available for seven days from publication.

The sender sees SMTP acceptance, queued work or failed delivery in the dashboard. A temporary
failure retries with the same Message-ID and link. If the SMTP server accepted a message and the
worker lost the reply, the inbox may show a second copy of the same invitation. A repeated
invitation returns the same signing receipt. Agreements already created in dashboard mode keep
that setting.

## Bring your own interface

A customer can host their own sender dashboard, signer page, or both. The signing API owns
document preparation, recipient authorization, turn order, consent, receipts, retries and
publication. Use the same endpoints for the built-in and custom experiences.

The [sender and signer pages](signing-pages.md) guide covers the built-in workspace, opening the panel from your application, and custom pages. The [signing API](signing-api.md) lists the sender, recipient and panel-session endpoints and the evidence each acceptance records. The OIDC sign-in routes are described in [Pressjet Cloud](cloud.md).

## Verify and test

With the dependencies of `scripts/verify_recipient_pdf.py` and OpenSSL installed, check both downloaded files against a trusted public PEM certificate. The optional original checks the bytes the participants reviewed.

```sh
python3 scripts/verify_signing_agreement.py signed-agreement.pdf signing-evidence.p7m \
  --trust-anchor root.pem --original agreement.pdf
```

The integration test uses a local disposable database, synthetic addresses, an ephemeral certificate, OpenSSL and Poppler. It tests concurrent retries, project boundaries, the original PDF hash, a restart with closing work pending, the visible names and the signed agreement evidence.

```sh
python3 scripts/check-native-signing.py --binary target/debug/pressjet
python3 scripts/check-native-signing.py --email --binary target/debug/pressjet
python3 scripts/check-native-signing.py --signers 4 --email --custom-ui --trusted-proxy --binary target/debug/pressjet
python3 scripts/check-native-signing.py --staged --email --binary target/debug/pressjet
```

The email test uses a local SMTP fixture that rejects the first attempt temporarily. It signs
from the received links, checks all completion notices and verifies the downloaded files.

## Sequential native approvals

In a native Rust application, declare one empty signature widget per reviewer and use the
[Cargo SDK's approval sequence](guides/rust.md#collect-sequential-approvals). Each approval fills
one widget in an incremental revision. The original revision and all earlier signatures remain
byte-for-byte intact. Keep the approval state in memory until the sequence finishes. This API
handles approvals without certification. Signature verification and trust decisions remain part
of delivery.
