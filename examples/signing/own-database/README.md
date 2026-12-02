# Sign a PDF with your own SQLite database

A small web app that shows [signing with your own database](../../../docs/signing-library.md) from
start to finish. An owner uploads a PDF and names two signers. Each signer opens a link, signs
(one draws a signature, the other types a name), and the app seals the result. Everything lives in
one SQLite file. The app uses only the PressJet Python SDK and the standard library.

PressJet keeps no signing state: this app stores every envelope, event and file, as the
[storage contract](../../../docs/signing-library.md#the-storage-contract) asks.

## From a fresh clone to a sealed PDF

You need Python 3.11 or later and a PressJet server that has the signing key ring and a
certificate ([the guide](../../../docs/signing-library.md) says how to set one up).

```sh
# 1. Use the SDK in this clone (it has no dependencies)
export PYTHONPATH="$PWD/sdks/python/src"

# 2. Point the app at your server
export PRESSJET_URL=http://127.0.0.1:8080 PRESSJET_API_KEY=<a secret key that may use signing>

# 3. Check that everything works, with no browser (prints where the sealed PDF landed)
python examples/signing/own-database/app.py --self-test

# 4. Run the app
python examples/signing/own-database/app.py serve --port 8000

# 5. Open http://127.0.0.1:8000/, create an agreement, then open the signing links the
#    console prints. After the second signature the owner page offers the sealed PDF.
```

Step 1 uses the SDK in this repository because the signing calls are not in a released
`pressjet` package yet. Once a release includes signing, `pip install pressjet` replaces it.

The server's test key ring and certificate for local tries are `spec/fixtures/envelope/keys.json`
(`PRESSJET_SIGNING_KEYS_FILE`) and `spec/fixtures/test-signer.p12` with the passphrase
`pressjet-test` (`PRESSJET_SIGNING_P12_BASE64`, `PRESSJET_SIGNING_P12_PASSPHRASE`). They are public
and trusted nowhere: never use them for real agreements.

## What each file does

| File | What it does |
| --- | --- |
| `app.py` | The app. The `Store` class is the storage contract over SQLite, `App` makes the PressJet calls and performs the effects, and a small `http.server` handler serves the owner page, the signer API and the downloads. `--self-test` drives all of it over HTTP. |
| `signer.html` | The signer's page, plain HTML and JavaScript with no dependencies. It reads the token from the URL fragment, shows the page images with the signature boxes, and offers a 600x200 canvas (exported as PNG) or a typed name. |
| `sample.pdf` | A one-page agreement used when the owner uploads nothing. Two signature boxes sit in its blank space at the bottom. |

The database has the tables `envelopes`, `events` and `files` from the contract, plus two the app
uses for itself: `agreements` (a title for the owner's list) and `performed_effects` (the effect ids
already done).

## How it follows the contract

- **Insert only if absent, update only on a matching version.** `insert_if_absent` and
  `update_if_version` in `app.py`. On a mismatch `App.advance` reloads the envelope and repeats the
  PressJet call.
- **Events in the same transaction** as the envelope.
- **Stored as JSON text.** Envelopes and events are saved with `json.dumps` and never rebuilt from
  their members.
- **Files by hash.** The PDF, each drawn PNG, the sealed PDF and the evidence file.
- **Effects after the save.** `invite` prints the signing link, `seal` seals and stores the files,
  `notifyCompletion` prints a line. Each effect id is recorded, and on start `serve` asks PressJet
  for the effects each envelope still calls for (at start, every 30 seconds, and when a signer retries
  a decision already saved), so a failed effect or a crash between saving and performing loses
  nothing. A failed effect never turns a saved decision into an error.
- **The decision is bound to what the signer saw.** The page sends back the revision, PDF digest,
  consent version and prior acceptance from its own view, and PressJet refuses a mismatch.
- **The token stays in the URL fragment** (`/sign/<id>#<token>`), so browsers do not send it to
  servers. The signer page posts it in request bodies to this app only.

## What to change for a real application

- **Authentication.** The owner page and the downloads are open. Put your sign-in in front of
  `/`, `/agreements` and `/download/...`, and tie each agreement to its owner. Once sign-in uses
  cookies, protect `POST /agreements` against CSRF with a token or an `Origin` check.
- **Email.** Printing signing links to the console is for this demo only: a link is a bearer
  secret and the console is not a delivery channel. `App.invite` and the `notifyCompletion` branch
  of `App.perform_one` print instead of sending. Send the link there, to that signer only; the token is a bearer secret.
- **Your own database.** Replace `Store` with your own tables, keeping its five behaviours:
  insert if absent, update if the version matches (and report whether a row changed), append events
  in the same transaction, store by hash, and load by id. For PostgreSQL or MySQL, treat a
  serialization failure or deadlock as a conflict too.
- **Signature boxes.** `FIELDS` in `app.py` places two boxes near the bottom of page 1, which suits
  Letter and A4. Compute them from your layout, or from anchors if you build the PDF with a
  template.
- **The client's address.** The app records the socket's address. Behind a proxy, read the
  address your proxy sets, and only trust it from your proxy.
- **Serving.** `http.server` is for trying things out. Put the same handlers behind your web
  framework, over HTTPS.
