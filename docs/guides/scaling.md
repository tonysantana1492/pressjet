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

The claim reads an index: it lists the projects that have jobs waiting, takes each one's oldest few ready jobs and picks among those, so its cost follows the number of projects, not the number of queued jobs. On 100,000 queued jobs next to 300,000 finished ones it takes about half a millisecond.

## What to scale on

`GET /metrics` (with the bearer token) of an `api`, a `worker` and an `all` process reports the queue, read from the database every two seconds:

| Metric | Meaning |
| --- | --- |
| `pressjet_queue_depth{operation="html\|template\|merge"}` | Jobs ready to be claimed. Every process reports the same queue. |
| `pressjet_queue_oldest_seconds` | How long the oldest ready job has waited. |
| `pressjet_queue_claims_total{project_class="small\|large"}` | Jobs this process claimed (counted by processes that claim). A claim is `large` when its project has more than 100 jobs waiting; project ids are never labels. |

Scale workers on `pressjet_queue_depth`, one replica per 20 jobs, and alert on `pressjet_queue_oldest_seconds`.

## On Kubernetes

[`deploy/kubernetes-scaled.yaml`](https://github.com/tonysantana1492/pressjet/blob/main/deploy/kubernetes-scaled.yaml) has an API Deployment and Service, a worker Deployment, a KEDA `ScaledObject` that scales the workers on `max(sum without (operation) (pressjet_queue_depth))` with a threshold of 20, and a `PodDisruptionBudget` for each Deployment. It needs KEDA and a Prometheus that scrapes the pods. The server reaches PostgreSQL over a Unix socket or `127.0.0.1` only, so each pod carries a proxy sidecar to your database, and PDFs go to an S3-compatible bucket so that every pod can read them. The single Deployment in `deploy/kubernetes.yaml` is unchanged.

The Helm chart runs one kind of pod; `config.PRESSJET_ROLE` reaches it like any `PRESSJET_*` variable, and its default is `all`. Use the manifest above to scale the two apart.

## On one host

`deploy/jobs.compose.yml` starts the API and PostgreSQL as before. To split them, set `PRESSJET_ROLE=api` and add `--profile split --scale worker=2`; the workers share the database's socket.
