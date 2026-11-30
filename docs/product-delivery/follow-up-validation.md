# Delivery follow-up

The release candidate fixes discretionary breaks that become available after a line wraps,
bounds the left-to-right paint traversal and reuses one paginated layout for local preview
diagnostics and PDF generation. JSON previews expose revision-bound node fragments when requested.
The editor resolves anonymous fragments by JSON Pointer and rejects offsets from an earlier source
revision. The public render and check requests retain their existing contracts.

Go, PHP and Python gained typed associated files and interactive fields, the archive profile values
and optional signing certification. Each SDK also sends application data to stored templates.
The browser preview retains the active download through a failed update. Its packaged worker,
keyboard activation and revision handling were exercised in Edge and Chrome. All four adapters
matched the HTML sample, and the optional print helpers matched inline CSS byte for byte.

The gallery bundle includes source, sample data, previews, PDF downloads and a manifest with hashes
for each example. The image checks compare HTTP to CLI bytes and exercise a revision change on
restart. The local console test restores an online SQLite backup to a new database and checks
revision, usage and revoked and cross-project credentials. It also verifies distinct request IDs
for repeated renders and reports a simulated usage-write failure while returning the PDF.
The redaction check uses independent
OCR and object inspection on 0° and 90° documents with cropping, annotations, an attachment and
an incremental update.

## Performance and fidelity

The two-page invoice, four-page lease and the 25, 50, 100 and 200-page samples matched byte for byte.
The invoice also matched at 144 dpi. The 100-page JSON preview reached its first valid PDF in a
median of 88 ms versus 116 ms in the preceding candidate, over nine alternating local starts.
Removing the intermediate PNG round trip reduced median redaction time from 139 ms to 101 ms
for a ten-page sample over seven alternating runs. The redacted PDF bytes were identical.

An optimized AMD64 HTTP comparison against `fbc4b38` used seven alternating pairs of 500 requests
with 15 untimed requests after the first PDF. Servers ran on one logical CPU in fresh Linux cgroups.
The open schedule sent 160 arrivals per second with 20% long invoices, 12 generator slots and the
result cache disabled. Both binaries completed every request.

| Metric | Baseline | Follow-up |
| --- | ---: | ---: |
| Sequential p95 | 2.641 ms | 2.311 ms |
| Sequential CPU per PDF | 1.84 ms | 1.60 ms |
| Sequential peak process-tree RSS | 38.62 MiB | 39.59 MiB |
| Sequential peak cgroup memory | 20.66 MiB | 20.30 MiB |
| Open mixed p95 | 6.832 ms | 6.675 ms |
| Open mixed p99 | 9.866 ms | 10.071 ms |
| Open mixed CPU per PDF | 2.38 ms | 2.30 ms |
| Open mixed peak cgroup memory | 21.75 MiB | 21.66 MiB |

The paired median change in sequential p95 was −10.78%, with a 95% block-bootstrap interval
from −20.80% to +7.73%. Open mixed p95 changed −2.28%, with an interval from −20.37% to −1.05%.
Sequential anonymous PSS was 18.66 MiB on both builds. Peak RSS still increased and the two
memory methods count pages differently. A separate exploratory schedule at 500 arrivals per
second saturated the generator and lost arrivals on both builds. The host had concurrent work
during that run. Latency under saturation and native ARM64 performance remain release checks.

```sh
python3 scripts/check-product-delivery.py baseline candidate --extended
python3 scripts/measure-product-delivery.py baseline candidate --rounds 7 --requests 500 --warmup 15
python3 scripts/measure-product-delivery.py baseline candidate --rounds 7 --requests 500 --warmup 15 \
  --mixed --clients 12 --arrival-rate 160 --cache-bytes 0 --cgroup-parent /path/to/delegated-cgroup
python3 scripts/check-local-delivery.py candidate
python3 scripts/check-template-image.py pressjet:ci
```

## Release checks still open

- The native ARM64 image check runs in CI. The local image check used AMD64.
- VS Code 1.148 loaded the extension, registered its commands and resolved a UTF-16 source
  range in its real extension host. Full picker interaction, HTML and expanded-template source
  ranges, and synthetic margin and page-break provenance still require acceptance.
- Extend the typography corpus before altering shaping at unsafe break points or changing
  paragraph line breaking. The queue and build-profile experiments remain dependent on
  a measured bottleneck.
- Exercise fields in two interactive readers and run recipient acceptance for certification and
  archival profiles. The [PDF/UA-2 experiment](../../bench/pdf-profiles/README.md) passed the
  machine checks for a minimal fixture. Native production output and assistive-technology review
  remain separate release requirements.
- Package publication, a native Node addon, a Python wheel containing the engine and a
  deployed console remain pending. The console is exercised locally.
