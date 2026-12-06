# Horizontal scaling: the same work on 1, 2 and 4 workers

[run.py](run.py) answers one question: if the API and the workers run as separate processes that
share only PostgreSQL and an object store, does adding one-CPU workers add throughput, and does the
system lose or repeat a document on the way, including when a worker dies?

For each run (1, 2 and 4 workers, and 4 workers with one killed) it starts [compose.yaml](compose.yaml) on a fresh database:

| Service | What it is |
| --- | --- |
| `postgres` | PostgreSQL 17 with `pg_stat_statements`, listening on a Unix socket shared by the containers. |
| `minio` | MinIO, the artifact store (`PRESSJET_ARTIFACT_STORE=s3`). |
| `api1`, `api2` | `PRESSJET_ROLE=api`: accept requests, claim nothing. |
| `worker` x N | `PRESSJET_ROLE=worker`, `cpus: 1` each: claim and render one job at a time. |

All Pressjet processes are one binary, mounted into a `debian:trixie-slim` container.

From 8 client threads it then submits, spread over the two api processes, one batch of 10,000
records of the gallery `invoice` template (one page, six lines each: a batch request is limited to 4 MiB) and 2,000 single HTML jobs. The batch has
its own project; the single jobs use four, since one project may queue 1,000 jobs a day and 32 at a
time. Every single-job client submits a job and polls it to the end before the next, so at most
eight single jobs are waiting. A run ends when the batch and every single job have finished.

## What it records

* **PDFs per second**: 12,000 documents over the time from the first request to the last finished job.
* **Time to completion**: p50, p95 and maximum from submission to `succeeded` for the single jobs
  (as the client saw it, polling every 50 ms), and for the batch's records from the database
  (`finished_at - created_at`; all records are queued at once, so this is mostly waiting).
* **Queue depth and PostgreSQL connections every second**, from `GET /metrics` and
  `pg_stat_activity`, with the host's CPU use and the container CPU and memory at the half-way point.
* **The most expensive statements** from `pg_stat_statements`.
* **Lost and duplicated documents.** After the run the batch's own report, the rows of
  `pressjet_jobs` and `pressjet_documents`, the ids the clients saw and the objects in MinIO (listed
  from its data directory) must agree: every job and every record has exactly one distinct artifact
  key, every key has an object, and no object is without a key. `lost` counts jobs and records
  without a PDF, `duplicated` counts a record or job with two, repeated ids and objects no row names.
* **Worker loss.** In the `4k` run, `docker kill -s KILL` stops one worker once 30 % of
  the documents are done and the victim is rendering (its CPU use over the last second, from its cgroup, is above 2 % of a core, as an idle worker is not), so
  the kill lands just after 30 %; the result records the actual percentage. The other three must finish its work once its
  claim runs out (the render timeout plus five seconds), so that run also reports how many jobs were
  run a second time (`jobsRunMoreThanOnce`).

The script exits non-zero if any run loses or repeats a document.

## Run it

Needs Linux with Docker and Compose, and a glibc build of the server:

```sh
docker run --rm -v "$PWD":/app -w /app -v pressjet-cargo-registry:/usr/local/cargo/registry \
  -v pressjet-scale-target:/target -e CARGO_TARGET_DIR=/target rust:1.100-slim-trixie \
  cargo build --release --locked -p pressjet-server
docker run --rm -v pressjet-scale-target:/target -v "$PWD/target/scale":/out alpine \
  cp /target/release/pressjet /out/pressjet

python3 bench/scale/run.py --binary target/scale/pressjet --commit "$(git rev-parse --short HEAD)" \
  --out bench/results/scale-$(date +%F).json
```

`--workers` (default `1,2,4,4k`, where `4k` kills one of four workers), `--records`, `--singles` and
`--clients` change the run. `--objects-tmpfs` keeps MinIO's objects in memory, a diagnostic that
shows how much of the time is the object store's disk. A full run takes about 15 minutes. Results depend on the host: every client, both api processes, PostgreSQL and
MinIO share its CPUs with the workers, and the result file records the host's load average before
each run. Remove the build volume with `docker volume rm pressjet-scale-target` when done.

The numbers of the last run (commit `8ab9949`, which settles a batch with one index probe instead of a locked count per record; four workers gave 1.7 to 2.2 times one worker on disk and 2.6 to 2.7 times with `--objects-tmpfs`, run to run spread included) are in [performance.md](../../docs/performance.md#scaling-across-workers)
and the raw result, with the per-second series, is `bench/results/scale-*.json`.
