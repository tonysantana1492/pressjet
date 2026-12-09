# Paged media verification

These results are from engine revision `9fcf406` on an Intel Core i7-1265U development machine.
The [scale and performance commands](../README.md) generate the fixture inputs and measurements.

## PDF comparison

[Open the comparison with Beta 11 and WeasyPrint](pressjet-paged-media-comparison.png).
The same HTML fixtures show the running section names, the footnote on page 2 and a
generated reference that changes when an extra page is inserted.
[Open the editorial examples](pressjet-editorial.png) for running elements, named pages,
a list of figures and tables and both kinds of notes.

## Scale

Each row is the median of three renders. The reported RSS is the highest observed peak across
those renders. The largest documents run directly in the engine with explicit resource limits.

| Pages | Page references | Footnotes | Median | Peak RSS |
| ---: | ---: | ---: | ---: | ---: |
| 10 | 20 | 10 | <0.01 s | 12.0 MiB |
| 100 | 500 | 200 | 0.08 s | 21.3 MiB |
| 500 | 2,500 | 1,000 | 0.71 s | 60.5 MiB |
| 1,000 | 10,000 | 5,000 | 1.48 s | 208.6 MiB |
| 5,000 | 50,000 | 20,000 | 6.80 s | 934.1 MiB |
| 10,000 | 100,000 | 50,000 | 10.52 s | 1.98 GiB |

The combined editorial case produced 1,033 pages with 10,000 references, 1,000 footnotes
and 1,000 endnotes in 2.11 seconds. The HTTP load test completed 240 requests at each
of 1, 2, 4 and 8 workers. The endurance run completed 7,200 requests. Each durable
queue run produced 3,100 unique PDFs, including the run that killed a worker mid-flight.

[Scale chart](pressjet-paged-media-scale.png) · [Scale data](scale.csv) ·
[Editorial data](editorial-scale.csv) · [HTTP load data](http-load.jsonl)

## Existing documents

Across 11 worker cases, the largest change from Beta 11 was +1.45% in retired instructions
and +0.19% in peak anonymous memory, within the 3% gate. Total CLI RSS grew by 11.0% to
13.2% for the two leases and one invoice measured separately. The 24 Chromium fidelity
comparisons passed. The CLI, HTTP and WebAssembly fixtures were checked, including PDF/UA
and PDF/A fixtures validated with veraPDF and link destinations read by MuPDF and PDFium.

[Worker measurements](worker-performance.json) · [CLI measurements](cli-performance.csv)
