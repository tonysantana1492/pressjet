# Leases: Pressjet against Chromium, page for page

A test set of lease documents, written by Pressjet with made-up names, addresses and amounts, and
the check that runs in CI. Each document is printed by Chromium (through Gotenberg) from its print
HTML, and Pressjet must match that page for page from the same HTML and from the native JSON.

| File | What it is |
| --- | --- |
| [content.py](content.py) | The five documents: a 2-page notice, a 4-page addendum and leases of 16, 40 and 104 clauses. |
| [build.py](build.py) | Writes each in every form: print HTML and CSS as written for a browser (`.html`); a node-for-node port to the 0.1 native format (`.port.json`); the native format with its own rules (`.json`); the same asking for PDF/A-2b and PDF/UA-1 (`.standards.json`). |
| [reference/](reference) | Gotenberg 8.39 with Archivo rendering the print HTML with Archivo installed. |
| [compare.py](compare.py) | Compares a PDF with the reference, with poppler only. |
| [check.py](check.py) | Renders everything with a Pressjet binary, compares, and validates the standards version with veraPDF. |

```bash
python3 bench/leases/check.py target/release/pressjet --table \
  --verapdf verapdf/cli@sha256:3252b49319482369382ab44bcc661d5f7ac6f14d0d5d84a62df2d89b936c28c0
```

To rebuild the references, render each `.html` from `build.py` with Gotenberg 8.39 and the Archivo
files from `crates/pressjet-engine/fonts` installed under `/usr/local/share/fonts`, posting it to
`/forms/chromium/convert/html` with `preferCssPageSize=true`.

The CI check also matches each signature target to its page in the Chromium reference. A separate 80-row table crosses page boundaries. The check reads the printed item and amount coordinates, verifies repeated column headers and the final authorization, and uses rasterized pages to check for visible ink at each word.

## Results

"Page starts" counts the pages that begin with the same three words as Chromium's page of that
number. Text is compared word for word with whitespace, list markers, footers, repeated table
headers and hidden signature markers left out. "Signature places" are the hidden
`[[sig:…]]` markers (HTML and port) or named nodes (`id`, native JSON) found in the PDF.

| Lease | Source | Pages (Chromium) | Same text | Page starts | Footers | Stranded headings | Signature places |
| --- | --- | --- | --- | --- | --- | --- | --- |
| notice | print HTML | 2 (2) | yes | 2/2 | 2/2 | 0 | 1 |
| notice | native JSON | 2 (2) | yes | 2/2 | 2/2 | 0 | 1 |
| notice | 0.1 port | 2 (2) | yes | 1/2 | 2/2 | 0 | 1 |
| addendum | print HTML | 4 (4) | yes | 4/4 | 4/4 | 0 | 3 |
| addendum | native JSON | 4 (4) | yes | 4/4 | 4/4 | 0 | 3 |
| addendum | 0.1 port | 4 (4) | yes | 2/4 | 4/4 | 0 | 3 |
| lease10 | print HTML | 10 (10) | yes | 10/10 | 10/10 | 0 | 8 |
| lease10 | native JSON | 10 (10) | yes | 10/10 | 10/10 | 0 | 8 |
| lease10 | 0.1 port | 11 (10) | yes | 2/10 | 11/11 | 0 | 8 |
| lease20 | print HTML | 20 (20) | yes | 20/20 | 20/20 | 0 | 8 |
| lease20 | native JSON | 20 (20) | yes | 20/20 | 20/20 | 0 | 8 |
| lease20 | 0.1 port | 23 (20) | yes | 2/20 | 23/23 | 0 | 8 |
| lease50 | print HTML | 47 (47) | yes | 47/47 | 47/47 | 0 | 8 |
| lease50 | native JSON | 47 (47) | yes | 47/47 | 47/47 | 0 | 8 |
| lease50 | 0.1 port | 55 (47) | yes | 2/47 | 55/55 | 0 | 8 |

The print HTML and the native JSON match Chromium on every page of all five leases. The 0.1
port, which ties each heading to its whole first paragraph with `wrap: false` (the only tool 0.1
had), still takes extra pages; with `keepWithNext` on the headings the native version does not need
it.

The `.standards.json` version of every lease passes veraPDF 1.30.4's PDF/A-2b and PDF/UA-1
profiles, and still does after `/v1/sign`.

## Moving off Gotenberg: time, CPU and memory

[resources.py](resources.py) sends each lease to Gotenberg 8.39 with Archivo as print HTML, and
to Pressjet as the same HTML and as native JSON, in containers that share one pinned logical CPU
and have 1 GiB each. One client sends the requests in turn, alternating the order every round
after a warm-up. CPU time and the sampled memory peak come from each container's cgroup v2
counters. Medians of seven requests on 20 December 2026, on an Intel Core i7-1265U:

| Document | Pages | Gotenberg HTML | Pressjet HTML | Pressjet JSON |
| --- | ---: | ---: | ---: | ---: |
| Notice | 2 | 272.1 ms · 264.9 ms CPU · 476.7 MiB | 4.3 ms · 3.0 ms CPU · 5.4 MiB | 3.1 ms · 2.5 ms CPU · 5.4 MiB |
| Addendum | 4 | 345.4 ms · 343.0 ms CPU · 481.1 MiB | 8.4 ms · 7.7 ms CPU · 5.5 MiB | 7.1 ms · 6.5 ms CPU · 5.3 MiB |
| Lease, 16 clauses | 10 | 360.7 ms · 359.3 ms CPU · 482.7 MiB | 16.5 ms · 15.8 ms CPU · 7.6 MiB | 12.7 ms · 11.8 ms CPU · 7.5 MiB |
| Lease, 40 clauses | 20 | 363.2 ms · 362.4 ms CPU · 490.9 MiB | 26.2 ms · 25.4 ms CPU · 8.1 MiB | 21.9 ms · 20.9 ms CPU · 8.0 MiB |
| Lease, 104 clauses | 47 | 485.2 ms · 476.5 ms CPU · 513.7 MiB | 49.1 ms · 48.2 ms CPU · 10.7 MiB | 41.4 ms · 40.7 ms CPU · 11.0 MiB |

Every PDF had Chromium's page count. [Every request](../results/adaptive-0.2.1/leases/resources.csv) ·
[Medians and p95](../results/adaptive-0.2.1/leases/resources-summary.csv)

```bash
python3 bench/leases/resources.py --binary target/static/release/pressjet --cpu 2
```

## What is not compared

Alignment, column widths and spacing are not checked by numbers; look at the PDFs. Chromium's
table auto layout can give columns a few points more or less than Pressjet's.
