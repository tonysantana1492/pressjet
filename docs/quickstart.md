# Generate your first PDF

Run PressJet on your machine, send a small HTML document, and save the response as a PDF. The commands below use Docker, OpenSSL, and curl. For a browser-only trial, open the [playground](https://pressjet.dev/#playground). For a local executable, see [Install PressJet](beta.md#print-your-first-pdf).

## 1. Start the API

Run both commands in the same terminal so curl can use the same key in the next step.

```bash
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
docker run --rm --detach --name pressjet-quickstart \
  --publish 127.0.0.1:8080:8080 \
  --env PRESSJET_API_KEY \
  ghcr.io/tonysantana1492/pressjet:0.1.0-beta.7
```

Check that the service is ready. A successful response includes `"status":"ok"`.

```bash
curl --fail-with-body http://127.0.0.1:8080/health
```

## 2. Send an invoice

The API accepts populated HTML and returns PDF bytes. Use print CSS to specify page size and margins. Pick curl, or save the Node.js (18 or later) or Python 3 version as a file and run it in the same terminal.

=== "curl"

    ```bash
    curl --fail --show-error http://127.0.0.1:8080/v1/html \
      --header "Authorization: Bearer $PRESSJET_API_KEY" \
      --header "Content-Type: application/json" \
      --data-binary @- --output invoice.pdf <<'JSON'
    {
      "version": 1,
      "html": "<!doctype html><html lang='en'><head><title>Invoice 42</title><style>@page { size: A4; margin: 20mm; } body { font-family: sans-serif; }</style></head><body><h1>Invoice 42</h1><p>Print production &mdash; $120.00</p><p><strong>Total due: $120.00</strong></p></body></html>"
    }
    JSON
    ```

=== "Node.js"

    ```js
    // send.mjs — run with: node send.mjs
    import { writeFile } from "node:fs/promises";

    const html = "<!doctype html><html lang='en'><head><title>Invoice 42</title><style>@page { size: A4; margin: 20mm; } body { font-family: sans-serif; }</style></head><body><h1>Invoice 42</h1><p>Print production &mdash; $120.00</p><p><strong>Total due: $120.00</strong></p></body></html>";
    const response = await fetch("http://127.0.0.1:8080/v1/html", {
      method: "POST",
      headers: {
        Authorization: `Bearer ${process.env.PRESSJET_API_KEY}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ version: 1, html }),
    });
    if (!response.ok) throw new Error(await response.text());
    await writeFile("invoice.pdf", Buffer.from(await response.arrayBuffer()));
    ```

=== "Python"

    ```python
    # send.py — run with: python3 send.py
    import json
    import os
    import urllib.request

    html = "<!doctype html><html lang='en'><head><title>Invoice 42</title><style>@page { size: A4; margin: 20mm; } body { font-family: sans-serif; }</style></head><body><h1>Invoice 42</h1><p>Print production &mdash; $120.00</p><p><strong>Total due: $120.00</strong></p></body></html>"
    request = urllib.request.Request(
        "http://127.0.0.1:8080/v1/html",
        data=json.dumps({"version": 1, "html": html}).encode(),
        headers={
            "Authorization": f"Bearer {os.environ['PRESSJET_API_KEY']}",
            "Content-Type": "application/json",
        },
    )
    with urllib.request.urlopen(request) as response:
        open("invoice.pdf", "wb").write(response.read())
    ```

Open `invoice.pdf`. You should see one A4 page with the invoice title, line item, and total.

## 3. Use it in your app

Send your finished HTML to [the API](http-api.md), build a [native document](document-format.md) from application data, or bind data to a [reusable template](templates.md). See the [self-hosting guide](self-hosting.md) when you are ready to operate the service.

When you finish testing, stop the container with `docker stop pressjet-quickstart`.
