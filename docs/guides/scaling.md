# Scale the API and the workers

With [durable jobs](../durable-jobs.md) the work of a render is a row in PostgreSQL, so the processes that accept requests and the processes that render them can be separate and scaled on their own. `PRESSJET_ROLE` chooses what one process does:

| Role | Serves requests | Claims jobs | Answers |
| --- | --- | --- | --- |
| `all` (default) | yes | yes | everything; the same as a server with no role |
| `api` | yes | never | everything, and the queue's size on `/metrics` |
| `worker` | no | yes | only `/health` and `/metrics`; every other path is `404` |

A `worker` needs `PRESSJET_JOBS_DATABASE_URL` (it starts nothing else to do) and, to be scaled by the queue, `PRESSJET_METRICS_TOKEN`. Webhooks, cleanup of expired PDFs and merges of batches are the workers' as well. An `api` process still renders the synchronous operations (`/v1/html`, `/v1/templates/{id}/render`) on its own render workers, so size `PRESSJET_WORKERS` for them. With no `PRESSJET_ROLE`, nothing changes from a single process.

## Who goes next

A worker claims the waiting job of the project that has the fewest jobs running, and among those the job that has waited longest. A project that queues a 10,000-record batch therefore shares the workers with another project's single jobs instead of running them all first: while the batch has records waiting, the other project's job is taken as soon as a worker is free. A project with nothing else waiting still uses every worker. Jobs whose claim ran out (a worker died) are claimed again the same way.

A worker keeps a short list of projects with jobs ready, the ones with the fewest jobs running first (at most 64: the 32 with the fewest, and a window of 32 of the rest that moves on each refresh, so no project waits long to be listed). One query refreshes the list at most once a second; every claim after that reads only the projects on it, an index lookup each, so its cost does not grow with the number of projects or of queued jobs. When a claim finds nothing on the list (another worker took the candidates, or a job became ready since the list was read), the oldest ready job of any project is taken instead, so a worker sleeps only when no job is ready. On 100,000 queued jobs and 2,000 active projects next to 300,000 finished jobs a claim takes about a millisecond.

Workers learn of new jobs from an `api` pod by polling the database, at most 250 ms apart, since the API and the workers share no process; a job queued through the API can wait that long before an idle worker sees it.

## What to scale on

`GET /metrics` (with the bearer token) of an `api`, a `worker` and an `all` process reports the queue, read from the database every five seconds, each count stopping at 10,000:

| Metric | Meaning |
| --- | --- |
| `pressjet_queue_depth{operation="html\|template\|merge"}` | Jobs ready to be claimed, at most 10,000 for each operation. Every process reports the same queue. |
| `pressjet_queue_oldest_seconds` | How long the oldest ready job has waited. |
| `pressjet_queue_read_failures_total` | Reads of the queue that failed; the gauges are zero after one, so alert on this rising. |
| `pressjet_queue_claims_total{project_class="small\|large"}` | Jobs this process claimed (counted by processes that claim). A claim is `large` when its project has more than 100 jobs waiting; project ids are never labels. |

Scale workers on `pressjet_queue_depth`, one replica per 20 jobs (the 10,000 cap covers 500 replicas), and alert on `pressjet_queue_oldest_seconds`.

## On Kubernetes

[`deploy/kubernetes-scaled.yaml`](https://github.com/tonysantana1492/pressjet/blob/main/deploy/kubernetes-scaled.yaml) has an API Deployment and Service, a worker Deployment, a KEDA `ScaledObject` that scales the workers on `max(sum without (operation) (pressjet_queue_depth))` with a threshold of 20, and a `PodDisruptionBudget` for each Deployment. It needs KEDA, Kubernetes 1.29 or later (the proxy sidecar is a native sidecar), and a Prometheus that scrapes the pods' `/metrics` with the metrics bearer token; annotation-based scraping alone gets `401`. The `ScaledObject` keeps one worker at least; scaling to zero would need a trigger that reads the API pods' metrics reliably. The server reaches PostgreSQL over a Unix socket or `127.0.0.1` only, so each pod carries a proxy sidecar to your database, and PDFs go to an S3-compatible bucket so that every pod can read them. The single Deployment in `deploy/kubernetes.yaml` is unchanged.

The Helm chart runs one kind of pod; `config.PRESSJET_ROLE` reaches it like any `PRESSJET_*` variable, and its default is `all`. Use the manifest above to scale the two apart.

## On one host

`deploy/jobs.compose.yml` starts the API and PostgreSQL as before. To split them, set `PRESSJET_ROLE=api` and add `--profile split --scale worker=2`; the workers share the database's socket.
