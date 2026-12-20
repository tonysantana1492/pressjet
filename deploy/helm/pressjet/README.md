# PressJet Helm chart

Deploys the PressJet server on Kubernetes 1.29 or later. The optional parts are switched on in the
values:

| Part | Values | What it adds |
| --- | --- | --- |
| API keys | `auth.keysFile` or `auth.apiKey` | The key file as a mounted Secret, re-read without a restart when it changes. |
| Settings | `config` | Any `PRESSJET_*` setting from the [server configuration](../../../docs/guides/server-configuration.md), through a ConfigMap. |
| Durable jobs | `jobs` | `/v1/jobs` with PostgreSQL in the pod (`bundled`) or yours behind a proxy sidecar (`external`). |
| Stored templates | `templates` | `/v1/templates/{id}/render` from a ConfigMap or any volume. |
| Fonts | `fonts` | Your `.ttf`/`.otf` files for every document. |
| Render tickets | `tickets.keys` | `POST /v1/tickets`, so a browser renders with a short-lived ticket your backend asked for. Same keys on every replica. See [render tickets](../../../docs/guides/render-tickets.md). |
| Signing | `signing` | `/v1/sign` certificate, time-stamp authority, verification key, envelope key ring, trust anchors. |
| Reference HTML | `htmlReference` | The WeasyPrint service for `"engine": "reference"`, as a sidecar on a private socket. |
| Edge | `ingress`, `service` | An Ingress (terminate TLS there) and the Service. |
| Scaling | `replicaCount`, `autoscaling`, `podDisruptionBudget` | Replicas, a CPU autoscaler and a disruption budget. |
| Metrics | `metrics` | `GET /metrics` behind a bearer token, and a Prometheus Operator `ServiceMonitor`. |
| Isolation | `networkPolicy` | Only DNS and the egress you list leave the pod. |

[`values.yaml`](values.yaml) documents every value. The chart refuses, when it renders, the
combinations the server would refuse at start: no keys, a setting given twice, a short key, the
bundled database with more than one replica.

## Install

Make a key and a key file, then install with it:

```sh
docker run --rm ghcr.io/tonysantana1492/pressjet:0.2.0 keys new --id my-backend
# Keep the printed API key for the client; put the key file entry in keys.json:
#   {"keys": [{"id": "my-backend", "hash": "sha256:..."}]}
kubectl create secret generic pressjet-keys --from-file=keys.json
helm install pressjet deploy/helm/pressjet --set auth.keysFile.existingSecret=pressjet-keys
helm test pressjet
```

Check it:

```sh
kubectl port-forward svc/pressjet 8080:80
curl http://127.0.0.1:8080/health
```

Add keys by updating the Secret: the server reloads the file within 5 seconds of Kubernetes updating the mounted file, which Kubernetes does on its own schedule, without restarting.

## Size it

A worker renders one job at a time. Keep `config.PRESSJET_WORKERS` equal to the CPUs in
`resources.limits.cpu`, and allow about 512 MiB per worker for large documents
(`PRESSJET_WORKER_HEAP_MB`). Large request bodies and answers go to the pod's `/tmp` on the node's
disk instead of memory; `tmp.sizeLimit` (2 GiB) covers the default request and queue limits, so
raise it with them. Scale out with replicas: each pod keeps its own queue and cache. See
[Sizing and scaling](../../../docs/self-hosting.md#sizing-and-scaling).

Behind an ingress controller or load balancer, set `config.PRESSJET_PROXY_ADDRESSES` to the ranges
its connections come from. Otherwise they all count as one client against the 64 connections per
address.

## Durable jobs

The server reaches PostgreSQL only over a Unix socket or `127.0.0.1`, and without TLS of its own.
The chart therefore offers two ways:

- `jobs.mode: bundled` runs PostgreSQL as a sidecar in the pod, over a shared socket, with its data
  on a PersistentVolumeClaim that `helm uninstall` keeps. It is the durable jobs Compose setup on Kubernetes:
  one replica, no failover.

  ```sh
  helm install pressjet deploy/helm/pressjet --set auth.keysFile.existingSecret=pressjet-keys \
    --set replicaCount=1 --set jobs.enabled=true --set jobs.password.value="$(openssl rand -hex 24)"
  ```

- `jobs.mode: external` uses your PostgreSQL through a sidecar that listens on `127.0.0.1` and
  carries the connection over TLS: `pgbouncer`, `cloud-sql-proxy`, `alloydb-auth-proxy` or similar,
  given in `jobs.external.proxy`. Any number of replicas share the database.

Each key ID is a jobs project. Completion webhooks come from `jobs.webhooks`.

## Stored templates

Put small templates in `templates.files`; the chart stores them in a ConfigMap. For your own
ConfigMap or Secret, give it in `templates.volume` and list its files in `templates.fileNames`:
the server refuses symbolic links in the template directory, and those volumes are made of them,
so the chart mounts each file on its own. A change to `templates.files` rolls the pods, because the server
loads templates at startup; restart them yourself after changing your own volume.

## Reference HTML service

`htmlReference.enabled` adds the `pressjet-html` image as a sidecar. The server talks to it over a
socket in a memory volume, and the sidecar starts, and answers on that socket, before the server.
In Compose the service has no network at all; in a pod it shares the pod's network, so turn on
`networkPolicy` to keep it from reaching anything.

## Upgrade

Changes to `config` or the chart's secrets roll the pods; a key file change does not. Keep
`image.tag` and `htmlReference.image.tag` equal: they default to the chart's `appVersion`.
