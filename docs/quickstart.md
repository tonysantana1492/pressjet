# Generate your first PDF

Run the published **Beta 7** API with Docker, OpenSSL and curl. You will send one HTML invoice and save the PDF locally.

[Try the Playground](https://pressjet.dev/playground/){ .pj-action }
[Install the Linux binary](beta.md#print-your-first-pdf){ .pj-action }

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

Download the sample JSON request to the folder where you will run the example. It contains an HTML invoice and its print CSS.

[Download invoice-request.json](examples/files/invoice-request.json){ .pj-action .pj-action--primary download="invoice-request.json" }

Run curl or save the Node.js (22+) or Python 3 example to a file. Use the same terminal so the API key is available.

=== "curl"

    ~~~bash
    curl --fail-with-body http://127.0.0.1:8080/v1/html \
      -H "Authorization: Bearer $PRESSJET_API_KEY" \
      -H 'Content-Type: application/json' \
      --data-binary @invoice-request.json \
      --output invoice.pdf
    ~~~

=== "Node.js"

    ~~~js
    // Save as send.mjs and run with node send.mjs.
    import { readFile, writeFile } from "node:fs/promises";

    const response = await fetch("http://127.0.0.1:8080/v1/html", {
      method: "POST",
      headers: {
        Authorization: `Bearer ${process.env.PRESSJET_API_KEY}`,
        "Content-Type": "application/json",
      },
      body: await readFile("invoice-request.json"),
    });
    if (!response.ok) throw new Error(await response.text());
    await writeFile("invoice.pdf", Buffer.from(await response.arrayBuffer()));
    ~~~

=== "Python"

    ~~~python
    # Save as send.py and run with python3 send.py.
    import os
    from pathlib import Path
    from urllib.request import Request, urlopen

    request = Request(
        "http://127.0.0.1:8080/v1/html",
        data=Path("invoice-request.json").read_bytes(),
        headers={
            "Authorization": f"Bearer {os.environ['PRESSJET_API_KEY']}",
            "Content-Type": "application/json",
        },
    )
    with urlopen(request) as response:
        Path("invoice.pdf").write_bytes(response.read())
    ~~~

Open `invoice.pdf`. You should see one A4 page with the invoice title, line item, and total.

## 3. Use it in your app

Send your finished HTML to [the API](http-api.md), build a [native document](document-format.md) from application data, or bind data to a [reusable template](templates.md). Use the [Beta 7 OpenAPI contract](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.7/spec/openapi.yaml) for the exact routes supported by the image in this guide.

When you finish testing, stop the container with `docker stop pressjet-quickstart`.

## Render a native JSON document

With the [published CLI](beta.md#print-your-first-pdf) installed, save the
[sample native layout](examples/files/hello.document.json) as `hello.document.json`.

```sh
pressjet check hello.document.json
pressjet render hello.document.json -o hello.pdf
```

See the [version 1 schema](../spec/document.schema.json) and [document format](document-format.md)
for supported nodes, styles and document properties.
