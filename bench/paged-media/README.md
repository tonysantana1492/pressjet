# CSS paged media

The fixtures reproduce the original checks for section headers, same-page footnotes and
generated page references. They also cover a fixed running-element control, an index
generated from destination titles, and a reference whose destination moves by one page.
Editorial fixtures cover scoped counters, changing running elements, named pages with a
recto break, an endnote and a footnote in the same document, and a list of captions.
The checks inspect actual PDF text, page assignments and coordinates through Poppler.
Pass `--verapdf verapdf/cli` to `check.py` to validate the PDF/UA-2 and PDF/A-4 outputs.
The reader check verifies link destinations through MuPDF and PDFium and checks
the corresponding structure destinations.

## Reproduce

```sh
cargo build --locked --release -p pressjet-server
python3 bench/paged-media/check.py target/release/pressjet --out target/paged-media/pdf
python3 bench/paged-media/fuzz.py target/release/pressjet --seed 1066 --count 100
# Requires pymupdf, pypdf and pypdfium2.
python3 bench/paged-media/check_readers.py target/paged-media/pdf

cargo build --locked --release -p pressjet --example paged_media_bench
python3 bench/paged-media/scale.py target/release/examples/paged_media_bench target/paged-media/scale
python3 bench/paged-media/scale.py target/release/examples/paged_media_bench target/paged-media/editorial --editorial
python3 bench/paged-media/http_load.py target/release/pressjet target/paged-media/http --requests 240
python3 bench/paged-media/http_load.py target/release/pressjet target/paged-media/endurance \
  --requests 240 --endurance-rounds 30
python3 bench/paged-media/recovery.py target/release/pressjet target/paged-media/recovery
python3 bench/paged-media/durable.py --binary target/release/pressjet --workers 4,4k \
  --records 2500 --singles 600 --out target/paged-media/durable.json
```

The scale generator uses the same mixture of headers, forward and backward references,
and notes at each size. It checks every generated reference and every note against its
expected page. The editorial scale run includes up to 1,000 running headings, 10,000
references to logical page numbers, and 1,000 notes of each type. The large cases use explicit in-process budgets because the HTTP server
has a 2,000-page configuration ceiling. The load test uses an isolated loopback server
and reports the short and long jobs separately. The endurance run samples anonymous memory
after each round on Linux. The durable test starts its own PostgreSQL
and MinIO containers, runs the existing batch fixture alongside paged-media jobs, and
kills a worker during one run to verify recovery without missing or duplicate PDFs.

`performance.py` compares representative existing documents under Linux `perf`.
Run it on one CPU with access to the hardware counters. It reports retired user-space
instructions and peak RSS. RSS includes shared mappings, so treat it separately from the
anonymous-memory gate of the general performance suite.

```sh
python3 bench/leases/build.py target/paged-media/leases
taskset -c 2 python3 bench/paged-media/performance.py \
  /path/to/beta11 target/release/pressjet target/paged-media/performance.csv \
  target/paged-media/leases/lease10.html target/paged-media/leases/lease50.html \
  spec/fixtures/invoice.document.json
```

To compare visually, render the fixtures with the official Beta 11 CLI and with WeasyPrint
70.0 into separate directories. Pass those directories and the candidate test output to
`compare_graphic.py BASELINE CANDIDATE REFERENCE OUTPUT.png`. It uses Poppler, Pillow and
DejaVu Sans to crop and label the actual rendered pages.

`render_wasm.cjs` runs a fixture through the WASI renderer using Node's WASI API.
