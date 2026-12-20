# PressJet release comparison, December 19, 2026

The static releases had similar median HTTP latency at 500 items. JSON changed by
−0.2% and HTML by +0.8%. Both releases ran faster here than the development build
in the [December 18 comparison](../competitors-2026-12-18-summary.csv). That difference
between sessions cannot be attributed to the release. Keep the December 18 results
together when comparing engines.

| Items | Input | 0.1.0 median ms | 0.1.1 median ms | 0.1.0 p95 ms | 0.1.1 p95 ms |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | JSON | 2.18 | 2.25 | 3.00 | 3.87 |
| 1 | HTML | 2.70 | 2.64 | 3.36 | 3.77 |
| 100 | JSON | 6.72 | 6.74 | 7.52 | 7.29 |
| 100 | HTML | 11.74 | 11.97 | 12.48 | 12.70 |
| 500 | JSON | 24.21 | 24.16 | 28.19 | 27.74 |
| 500 | HTML | 46.29 | 46.64 | 53.44 | 54.71 |

At 500 items median sampled peak container memory rose from 17.14 to 17.84 MiB
for JSON and from 17.11 to 17.87 MiB for HTML. This includes charged file cache.
With 21 samples, nearest-rank p95 is the second slowest observation.

## Reproduction

Follow the [paired comparison](../../competitors/README.md#compare-pressjet-builds-in-the-same-session)
with explicit `--rows 1 100 500`. Both services used python:3.12-slim as the base
and ran the x86_64-unknown-linux-musl release executable with `serve`. Binary SHA-256

- 0.1.0 (baseline) `680fa378e71b70d82e3d1fce2772e6980a8dceaa1445f0e49c2cb0e9aa049571`
- 0.1.1 `180d02e7062869d3829582a53e7fffc5340089c8abd63dc01817290fedd630ac`

A separate run used the GHCR pressjet images 0.1.0-beta.12 (baseline) and 0.1.1
(digest from release.json) with the same driver. Compare builds within each run.
Both runs used logical CPU 2 on an i7-1265U, 1 GiB per container, one worker,
cache disabled, one warm-up and 21 timed requests per case. All 504 measured
PDFs passed the driver's checks across the two runs.

[Static requests](static-samples.csv) · [Static timings](static-results.jsonl) ·
[Docker requests](docker-samples.csv) · [Docker timings](docker-results.jsonl)
