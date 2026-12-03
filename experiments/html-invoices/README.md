# Local HTML invoice pilot

Start with the [common print HTML importer](COMMON.md) for populated invoices. It renders the published templates and other supported layouts without selecting a family. The experiments below are earlier translation baselines.

This experiment converts a populated UTF-8 HTML document on standard input into a Pressjet JSON document on standard output. The initial smoke fixture is synthetic. The [public fidelity corpus](references/README.md) adds two published templates, their reviewed layout profiles and end-to-end PDF comparisons. A4, page padding and heading sizes are pilot defaults. The experiment uses the HTML parser already pinned in the benchmark environment.

Start with a standard HTML doctype. An optional plain title supplies the PDF title. A body block may be an h1, h2 or p with plain text, or a fixed-column table. Inline declarations and internal stylesheets support six-digit hex color, left/right/center text alignment and normal/bold font weight. Font size, top/bottom padding and top/bottom margins support bounded pt and px lengths. A stylesheet may have up to 64 rules targeting single block names or single classes. Class rules take precedence over tag rules, then inline styles override both. The converter rejects unsupported body blocks, attributes, inline declarations and HTML parse errors. It accepts at most 16 KiB and 256 literal markup openers before parsing. These conservative limits suit the local pilot. A table starts with a colgroup of up to 12 explicit integer percentage widths totaling 100. It has an optional single-row thead and a nonempty tbody of rectangular plain-text rows. The importer emits a native row per tr and scopes the repeated header to its table. Column widths, unsupported spans and mixed cell content are checked before lowering. Automatic column sizing, general CSS, arbitrary assets and custom fonts are outside this profile.

## Migrate a published template

For an invoice based on one of the two reviewed designs, use `/pilot/migrate_reference.py anvil` or `/pilot/migrate_reference.py sparksuite` in place of `-m import_invoice` in the container command below. Supply that family's populated original HTML on stdin. The local profile reads the values and item rows from this input, applies its reviewed layout and emits a document for `pressjet render`. Changes to the input structure or embedded stylesheet require a profile review. The two profiles read their bundled template and image assets from the pilot directory. They never resolve a URL or file path supplied by the invoice. See the [comparison and test command](references/README.md).

## Reproduce the first invoice

From the repository root, build the static binary with `scripts/build-binary.sh`. Build the existing benchmark image once, then run the importer and tests offline:

```sh
docker build -t pressjet-invoice-pilot -f bench/competitors/WeasyPrint.Dockerfile bench/competitors
pilot="$PWD/experiments/html-invoices"
out=$(mktemp -d)
docker run --rm -i --read-only --network none --cap-drop ALL --memory 128m \
  -e PYTHONPATH=/service -v "$PWD/services/html:/service:ro" -v "$pilot:/pilot:ro" --entrypoint python pressjet-invoice-pilot \
  -B -m import_invoice < "$pilot/simple.html" > "$out/document.json" &&
  target/static/release/pressjet render "$out/document.json" -o "$out/invoice.pdf"
docker run --rm --read-only --network none -e PYTHONPATH=/service -v "$PWD/services/html:/service:ro" -v "$pilot:/pilot:ro" -w /pilot \
  --entrypoint python pressjet-invoice-pilot -B -m unittest -v
pdftotext -raw -nopgbrk "$out/invoice.pdf" -
```

The expected text is independently specified in the unit test. The fixture contains two items, for USD 90.00 and USD 10.00, and a total of USD 100.00. For an independent text comparison, generate a second PDF from this trusted fixture with WeasyPrint:

```sh
docker run --rm -i --network none --entrypoint python pressjet-invoice-pilot \
  -c 'import sys; from weasyprint import HTML; sys.stdout.buffer.write(HTML(string=sys.stdin.read()).write_pdf())' \
  < "$pilot/simple.html" > "$out/reference.pdf"
pdftotext -raw -nopgbrk "$out/invoice.pdf" "$out/actual.txt"
pdftotext -raw -nopgbrk "$out/reference.pdf" "$out/reference.txt"
diff -u "$out/reference.txt" "$out/actual.txt"
```

For the migration pilot, collect authorized, anonymized templates with their owner-approved reference PDFs outside version control. Record each template family, required edits, adaptation time, content comparison and visual review. Keep the synthetic case separate when reporting customer coverage.
