# Local native signing pilot

PressJet prepares a native contract template, opens an envelope for two people and records their electronic acceptances in order. The sender can open each invitation from the local dashboard. After the second acceptance, a separate Rust worker adds both visible names, certifies the PDF once and publishes it with signed evidence.

Use synthetic contracts and a test certificate. The HTTP listener binds to loopback, the PostgreSQL connection uses loopback or a Unix socket, and invitations are exposed through the authorized sender's dashboard. The invitation proves access to the link. The organizational certificate seals the resulting PDF and evidence.

## Start the pilot

Build the current workspace with `cargo build --locked -p pressjet-server`. Use a local PostgreSQL database dedicated to the pilot. The application initializes its tables on startup. Use one local signing identity and keep it stable while processing the pilot's pending agreements.

For a disposable database with Docker, start PostgreSQL on an unused local port.

```sh
docker run --rm -d --name pressjet-signing-db \
  -p 127.0.0.1:55432:5432 \
  -e POSTGRES_USER=pressjet -e POSTGRES_PASSWORD=local-pilot \
  -e POSTGRES_DB=pressjet_signing postgres:17-alpine
docker exec pressjet-signing-db pg_isready -U pressjet -d pressjet_signing
```

In the terminal for the API, set the database URL and sender configuration. Enter the value of `PRESSJET_API_KEY` in the dashboard.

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

Open `http://127.0.0.1:8091`, connect with the sender key, prepare the example PDF and create the envelope for two test addresses. Open the invitation for the client, review the contract, enter a name and accept. Refresh the dashboard to get the company's turn. After the company accepts, refresh to download the PDF and CMS evidence. Participant links last seven days and can download the final pair once it is available. The project key can recover an envelope by ID.

A template uses two visible, distinct boxes marked `sig:cliente` and `sig:empresa`. Each box must fit inside one page and use the standard PDF profile. The pilot fits the typed name into the box using a standard PDF font with support for Spanish accents. The signer page offers a PDF download for devices that lack inline PDF viewing.

## HTTP entry points

Sender routes use a configured project key and recipient routes use the token after the invitation URL fragment as an authorization bearer. Opening the page and reading the agreement are separate from the submission that records consent.

| Method and path | Purpose |
|---|---|
| `GET /v1/signing/templates` | List available template IDs and their SHA-256 digests. |
| `POST /v1/signing/revisions` | Prepare from `templateId`, `templateSha256` and `data`. Send an `Idempotency-Key`. The response includes `revisionId`, `pdfSha256`, dimensions and field positions. |
| `GET /v1/signing/revisions/{revisionId}/pdf` | Download the exact review bytes. |
| `POST /v1/signing/envelopes` | Open an envelope with `revisionId`, `pdfSha256` and two email addresses in `recipients`, client first. |
| `GET /v1/signing/envelopes/{envelopeId}` | Read the status, current local invitation and final digests. |
| `POST /v1/signing/envelopes/{envelopeId}/revoke` | Revoke an open request. |
| `GET /v1/signing/envelopes/{envelopeId}/{pdf,evidence}` | Download either published artifact as the sender. |
| `GET /v1/signing/invitation` | Retrieve the review metadata, consent and prior acceptance, if applicable. |
| `POST /v1/signing/invitation` | Send the review ID and hash, action, consent, name and prior acceptance ID. Follow the exact request shape in the browser client. |
| `GET /v1/signing/invitation/{original,pdf,evidence}` | Download the original review, final PDF or CMS evidence as the recipient. |

The pilot stores PDFs and evidence in PostgreSQL. The final acceptance and closing job are committed together. Workers may retry the seal after a failed attempt. Only the worker with the current lease can publish, and publication commits the PDF, evidence and status together.

## Verify and test

With the dependencies of `scripts/verify_recipient_pdf.py` and OpenSSL installed, check both downloaded files against a trusted public PEM certificate. The optional original checks the bytes the participants reviewed.

```sh
python3 scripts/verify_signing_agreement.py contrato-firmado.pdf justificante.p7m \
  --trust-anchor root.pem --original contrato.pdf
```

The integration test uses a local disposable database, synthetic addresses, an ephemeral certificate, OpenSSL and Poppler. It tests concurrent retries, project boundaries, the original PDF hash, a restart with closing work pending, the visible names and the signed agreement evidence.

```sh
python3 scripts/check-native-signing.py --binary target/debug/pressjet
```
