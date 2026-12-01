# Leases: Pressjet against Chromium, page for page

A test set of lease documents, written by Pressjet with made-up names, addresses and amounts, and
the check that runs in CI. Each document is printed by Chromium (through Gotenberg) from its print
HTML, and Pressjet must match that page for page from the same HTML and from the native JSON.

| File | What it is |
| --- | --- |
| [content.py](content.py) | The five documents: a 2-page notice, a 4-page addendum and leases of 16, 40 and 104 clauses. |
| [build.py](build.py) | Writes each in every form: print HTML and CSS as written for a browser (`.html`); a node-for-node port to the 0.1 native format (`.port.json`); the native format with its own rules (`.json`); the same asking for PDF/A-2b and PDF/UA-1 (`.standards.json`). |
| [reference/](reference) | Gotenberg 8.39 (Chromium 156) rendering the print HTML with Archivo installed. |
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

[resources.py](resources.py) sends each lease to Gotenberg 8.39 (Chromium 156) as print HTML, and
to Pressjet as the same HTML and as native JSON, in containers that share one pinned logical CPU
and have 1 GiB each. One client sends the requests in turn, alternating the order every round
after a warm-up. CPU time and the sampled memory peak come from each container's cgroup v2
counters. Medians of seven requests on 29 November 2026, on an Intel Core i7-1265U:

| Document | Pages | Gotenberg HTML | Pressjet HTML | Pressjet JSON |
| --- | ---: | ---: | ---: | ---: |
| Notice | 2 | 217.1 ms · 215.2 ms CPU · 533.5 MiB | 5.4 ms · 4.8 ms CPU · 12.1 MiB | 4.3 ms · 4.0 ms CPU · 11.8 MiB |
| Addendum | 4 | 257.4 ms · 252.6 ms CPU · 538.9 MiB | 11.4 ms · 10.8 ms CPU · 12.6 MiB | 9.3 ms · 8.8 ms CPU · 12.6 MiB |
| Lease, 16 clauses | 10 | 273.8 ms · 271.6 ms CPU · 542.5 MiB | 29.4 ms · 28.1 ms CPU · 14.7 MiB | 21.0 ms · 20.1 ms CPU · 14.4 MiB |
| Lease, 40 clauses | 20 | 284.1 ms · 282.8 ms CPU · 547.5 MiB | 53.2 ms · 52.5 ms CPU · 16.3 MiB | 43.6 ms · 42.8 ms CPU · 16.3 MiB |
| Lease, 104 clauses | 47 | 405.6 ms · 404.7 ms CPU · 569.2 MiB | 116.2 ms · 114.0 ms CPU · 22.4 MiB | 99.0 ms · 98.1 ms CPU · 22.1 MiB |

Every PDF had Chromium's page count. [Every request](results/resources.csv) ·
[Medians and p95](results/resources-summary.csv)

```bash
python3 bench/leases/resources.py --binary target/static/release/pressjet --cpu 2
```

## What is not compared

Alignment, column widths and spacing are not checked by numbers; look at the PDFs. Chromium's
table auto layout can give columns a few points more or less than Pressjet's.
