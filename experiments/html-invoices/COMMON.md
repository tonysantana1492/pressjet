# Render HTML invoices locally

One importer accepts populated UTF-8 HTML documents and fragments. WeasyPrint 70.0 computes the cascade, table geometry, line breaks and page breaks. The importer translates page boxes to positioned native text, images and rectangles. Pressjet validates the tree and writes selectable PDF text and embedded fonts. Run the import again after changing invoice data.

## Render a PDF

From the repository root, build the two components:

```sh
scripts/build-binary.sh
docker build -t pressjet-invoice-pilot -f bench/competitors/WeasyPrint.Dockerfile bench/competitors
```

Render the original Sparksuite invoice with its logo attached:

```sh
pilot="$PWD/experiments/html-invoices"
binary="$PWD/target/static/release/pressjet"
timeout 30s docker run --rm -i --read-only --network none --tmpfs /tmp:size=32m \
  --cap-drop ALL --security-opt=no-new-privileges --memory 256m --pids-limit 64 \
  -e PYTHONPATH=/service -v "$PWD/services/html:/service:ro" -v "$pilot:/pilot:ro" -v "$binary:/pressjet:ro" -w /pilot \
  --entrypoint python pressjet-invoice-pilot -B -m print_html --pdf --pressjet /pressjet \
  --image https://sparksuite.github.io/simple-html-invoice-template/images/logo.png references/sparksuite/logo.png \
  < "$pilot/references/sparksuite/invoice.html" > invoice.pdf
```

An invoice with embedded CSS and no images only needs the HTML input. Mount a dedicated read-only asset directory for other attachments. Pass repeated `--css FILE` for companion user stylesheets, `--image URL FILE` for local image bytes and `--omit-image URL` to acknowledge a missing image. Without `--pdf`, stdout contains the native document tree. Diagnostics go to stderr.

## Scope and limits

- Supported print features include nested tables, row and column spans, image attachments, running headers and footers, and the four portrait sizes in the Pressjet schema.
- Inputs are validated before layout. Scripts, event attributes, external stylesheet links, CSS imports, custom fonts and unattached images are refused. URLs identify attached resources. Both the local CLI and private benchmark adapter are separate from the public HTTP service.
- The HTML limit is 16 KiB and 256 markup openers. Separate limits cover nesting, logical cells, stylesheets, decoded image pixels, generated pages and emitted boxes. The page-count check occurs after layout. The isolated command above enforces memory and wall-time limits.
- Font support targets Pressjet's bundled Liberation faces. Box shadows trigger an omission diagnostic. Text metrics and decorative details can differ. The pilot targets left-to-right invoices and does not generate tagged PDF/UA.
- The translator uses the pinned WeasyPrint version's internal layout boxes. Rerun the fidelity suite when updating it.

## Verify fidelity

```sh
out=$(mktemp -d)
experiments/html-invoices/references/verify.sh "$out"
```

The same importer reads both published originals. Only the supplied stylesheets and image attachments differ. The tests compare all extracted words and their counts, item order, monetary amounts, page counts and the position of each amount. A three-page variant verifies ten line items, repeated headers, page numbering and the final total. The WeasyPrint references share CSS layout code with the importer, so these comparisons mainly test translation and native PDF writing. The benchmark additionally verifies invoice contents against two Chromium services.

| Original | Difference in total right edge | Difference in total top |
| --- | ---: | ---: |
| Sparksuite | <0.1 pt | +2.1 pt |
| Anvil | <0.1 pt | +3.7 pt |

Both Anvil outputs explicitly omit its unavailable company logo. A third public template, [Inambe's invoice](https://github.com/Inambe/html-invoice-template/blob/2f29162197e67910f3f5cf7757c5452f7554c603/invoice.html), was refused by input validation. It also declares A3 paper and links to an externally hosted font stylesheet.

## Identical HTML results

Warm HTTP measurements on November 28, 2026, on an Intel Core i7-1265U Linux host. The HTML input SHA-256 was `9c071ed3d55f5d4e355251c115152ee24e7040fde575ab1fed690f6d640d7c8d`. The static Pressjet binary SHA-256 was `267e5beca639fdad01a50f567da37a7d6c0bd9bef383e83406b46e560cb49028`. All 192 timed responses passed the invoice checks. [Raw request and container measurements](../../bench/results/html-common-18-rows.csv)

| Renderer | Clients | Median (ms) | p95 (ms) | CPU (ms/PDF) | Peak RAM (MiB) | PDF/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Pressjet | 1 | 48.85 | 111.82 | 44.00 | 52.82 | 17.03 |
| WeasyPrint | 1 | 154.94 | 360.99 | 152.46 | 49.65 | 5.14 |
| Gotenberg | 1 | 422.43 | 591.95 | 447.57 | 235.51 | 2.36 |
| Browserless | 1 | 906.05 | 1197.30 | 951.59 | 428.81 | 1.09 |
| Pressjet | 4 | 126.00 | 278.99 | 48.36 | 58.63 | 18.27 |
| WeasyPrint | 4 | 407.53 | 692.78 | 158.26 | 50.09 | 6.26 |
| Gotenberg | 4 | 2810.64 | 3077.58 | 721.43 | 400.49 | 1.43 |
| Browserless | 4 | 3986.34 | 4661.52 | 1030.28 | 953.75 | 0.98 |

On this input Pressjet had the lowest latency and CPU time. WeasyPrint used the least sampled RAM. Output sizes for the four warm-up PDFs were 18,264 bytes (Pressjet), 8,511 (WeasyPrint), 16,956 (Gotenberg) and 30,877 (Browserless). Font defaults, tagging and writer options vary between engines.

## Reproduce the identical-HTML benchmark

Use native Linux Docker, cgroup v2, Poppler, Python 3.10+ and the static Pressjet binary:

```sh
export PRESSJET_API_KEY=pj_sk_local_benchmark_fixture_only
comparison() {
  docker compose -f bench/competitors/compose.yaml -f experiments/html-invoices/benchmark.compose.yaml "$@"
}
comparison build weasyprint
comparison up -d gotenberg browserless weasyprint html-pilot
out=$(mktemp -d)
python3 -B experiments/html-invoices/benchmark.py "$out/samples.csv" --examples "$out/examples"
python3 -B experiments/html-invoices/benchmark.py "$out/samples.csv" --summarize
comparison down
```

Each service receives identical HTML for a new one-page, 18-item warehouse invoice. The driver checks every item/price pair and the USD 171.00 total on every response. One discarded request warms each service. The Pressjet and WeasyPrint adapters each serve requests serially, and the Pressjet adapter starts the native writer for every request. Limits are 1 CPU and 1 GiB per service. HTTP times include parsing, layout, writing and reading the PDF. Poppler runs outside the timing window.

Each renderer serves 24 sequential requests and six batches of four concurrent requests. The order of services rotates between rounds. p95 is nearest rank over 24 observations per combination. CPU is container CPU time per batch divided by PDF count. RAM is the median of the container peaks sampled every 5 ms during each batch. Throughput is PDF count divided by total batch wall time. This local comparison covers one small table invoice; larger documents, cold starts and hosted services require separate measurements.
