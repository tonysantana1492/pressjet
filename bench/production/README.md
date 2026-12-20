# Validate a selective PressJet build on a dedicated server

Run from the repository root with a clean local Docker daemon. This command measures
the three binaries listed below. It does not deploy a build, publish results or change
the machine's CPU isolation settings.

```bash
python3 bench/production/validate.py --preflight
python3 bench/production/validate.py --out target/validation-run --traffic /data/sanitized.jsonl
python3 bench/production/validate.py --report target/validation-run
```

Omit `--traffic` to run the entire repository suite without customer inputs.
The report warns when its verdict only covers fixtures. For a quick wiring check
use `python3 bench/production/validate.py --smoke`. It needs the three executables,
Git, Python, Docker, two physical cores, and the Python container image.
Smoke always returns 2. Preflight returns 0 when prerequisites pass and never
issues a production verdict.

Allow **12 hours for sustained measurements alone**, plus builds and other suites.
For a remote session use tmux or your job runner. Each run creates a fresh directory
(default `target/validation-<UTC>`). The manifest records each phase as it finishes.
Use a new directory after interruptions. The report command verifies recorded hashes
and re-evaluates a finished run without launching containers. Keep the manifest with
its data. Checksums detect accidental changes and do not authenticate the manifest.

| Exit | Verdict | Meaning |
|---|---|---|
| 0 | READY | All required phases and thresholds passed for the tested workloads |
| 1 | NO-GO | The complete measurements show at least one failed threshold |
| 2 | INCOMPLETE | Smoke, setup failure, interrupted run, missing data or a driver error. Inspect phase logs and any recorded failures before retrying |

`report.md` summarizes the decision and `report.json` contains the checks and
metrics. A driver that exits early on a fidelity error leaves the suite incomplete
and blocks approval. An incomplete run takes precedence over failed thresholds.

Each HTTP window records cgroup CPU time in microseconds and independent
sampled peaks for anonymous, file, kernel, socket, slab and page-table memory
when exposed by the host. Divide `cpu_usec` by `completed` to estimate CPU
time per PDF. Components overlap and peaks may occur at different times.
Use `current_bytes` for total charged memory. The gate still evaluates both
total and anonymous memory against musl.

## Server setup

Use a dedicated Linux x86-64 host with cgroup v2, at least nine physical cores visible
to the process, working hardware counters, Docker Engine with Compose v2, Git,
Python 3.11+, Poppler tools, Bash, curl, OpenSSL, taskset and Node 24. Leave the
benchmark ports and Compose projects free. The scale benchmark recreates its own
database and volumes and deliberately stops a benchmark worker. Avoid sharing this
Docker daemon with other tests. The runner uses the first eight distinct physical
cores for servers and the others for clients. Reserve sibling threads and keep the
host idle externally. CPU affinity does not prevent other processes from using a core.
Provide enough client cores to avoid client saturation at 64 concurrent requests.

Install the current server binary as `target/opt/selective`. Preflight starts
a local candidate container and checks its startup confirmation. The runner passes
`PRESSJET_RENDER_MODE=adaptive` to the candidate and uses `legacy` for baseline workers.
Prepare the actual binaries under test. All are Linux executables.

| Path | Build |
|---|---|
| `target/opt/base` | musl control, [build recipe](../results/linkage-2026-12-19/README.md) |
| `target/opt/final` | previous tuned static GNU, [build recipe](../results/static-memory-2026-12-19/README.md#reproduce) |
| `target/opt/selective` | copy of `target/selective/pressjet` from [the selective builder](../../scripts/selective/README.md) |
| `target/validation-tools/0.1.0`, `0.1.1` | corresponding published musl executables |
| `target/validation-tools/gnu` | published 0.1.1 GNU executable |
| `target/validation-tools/forme-html` | [Forme HTML 0.34.1 CLI](../competitors/forme/README.md#native-cli) |

Set `VALIDATION_TOOLS` to an absolute directory to relocate the last four files.
Install Chrome and Edge or set `CHROME` and `EDGE` to their executable paths.
The runner also recognizes `$VALIDATION_TOOLS/edge/msedge` and Python packages
under `$VALIDATION_TOOLS/python`. Use verified release artifacts and the matching
WASM SDK in `sdks/wasm/dist` (renderer.js, pressjet.wasm and licenses).

```bash
python3 -m venv target/validation-env
source target/validation-env/bin/activate
python3 -m pip install -r bench/production/requirements.txt
npm ci --prefix bench/competitors/forme
(cd sdks/typescript && pnpm install --frozen-lockfile && pnpm run build)
docker pull python:3.13-slim
docker build -t pressjet-validation:1.100 - <bench/production/Dockerfile
docker pull ghcr.io/tonysantana1492/pressjet@sha256:004e4103bccf5387735975234308059122895becdc97d7dcc1f8d75341ce8cfb
docker build -t pj-gotenberg-archivo -f - crates/pressjet-engine/fonts <<'DOCKER'
FROM gotenberg/gotenberg:8.39
COPY Archivo_400Regular.ttf /usr/local/share/fonts/
DOCKER
python3 bench/production/test_gate.py
python3 bench/production/validate.py --preflight
```

Other images and Cargo dependencies are fetched on demand. `PRESSJET_DEV_IMAGE`
can override the validation image. The Rust examples are separate engine benchmarks.
The HTTP comparisons exercise adaptive reuse on the candidate worker.

## Workloads and decision rules

- For each of 1, 2, 4 and 8 workers, the three builds render both standard and variable
  one-page invoices for 1800 seconds each after warm-up. Each fresh server has a CPU
  and GiB per worker, eight concurrent clients per worker, and disabled response caching
  and access logs. The candidate must reach 900 PDFs/s **in every five-second window**
  across the server. The limit is aggregate at each worker count. Request or client
  failures interrupt the measurement.
- The candidate's sampled cgroup total and anonymous peaks must stay within 10% of
  musl per workload and worker count. The same budget covers medians for 11 direct
  worker cases, the 31-template gallery and text/photo memory sweeps. GNU is a
  secondary comparison. Memory percentages in the report use musl as denominator.
- The candidate's median time for 100, 200 and 500 pages must stay within 5% of
  musl for invoices, text and photos. The one-worker paired lease and invoice test
  uses the existing [tail checks](../competitors/check_tail.py). Alternate queue
  configurations and the comparison with previous GNU produce warnings.
- Require identical CLI and mixed worker PDFs, gallery text and 96 dpi pixels,
  matching mixed HTML text and rasters, valid forms and paged documents, and zero
  missing or duplicate durable jobs across disk, memory and worker recovery.
- Also run 500 distinct requests at both concurrency levels, invoice batches,
  competitors, historical releases, Forme, browser and WASM cases, workspace,
  leases, startup, signing, redaction, barcodes, PDF profiles, long paged-media
  scale/endurance and the engine instruction suite. See [phase commands](suite.sh).
- Optional replay accepts one anonymized native request per line, with exactly
  `version` (1) and `layout`. It posts to local disposable servers only. Ordered PDF
  digests must agree across builds. A byte mismatch blocks approval even if the
  rendered pages might be identical. Replay rates are diagnostic. It is sequential
  and does not reproduce arrival timing. Keep the input outside the checkout and
  output tree. The runner records hashes, counts and rates, not the original bodies.
