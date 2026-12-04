# Self-hosting

Pressjet is one binary, `pressjet`, shipped as the image `ghcr.io/tonysantana1492/pressjet`
(`linux/amd64` and `linux/arm64`) and as release binaries. The image has no shell and runs as a
non-root user.

## Run it

```bash
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
docker run -d --name pressjet -p 127.0.0.1:8080:8080 \
  --read-only --memory 1g --cpus 2 \
  -e PRESSJET_API_KEY \
  ghcr.io/tonysantana1492/pressjet:0.1.0-beta.7
```

`GET /health` returns `200` with `status` set to `ok`. The image's `HEALTHCHECK` uses
`pressjet healthcheck` and works without a shell. Run health probes inside the container with
`pressjet healthcheck`, as the Kubernetes example does: it connects over loopback, which keeps
reserved connections when every other slot is taken (see `PRESSJET_MAX_CONNECTIONS`). `GET /v1/info`
lists the operations, fonts and limits the server offers.

Examples for Docker Compose and Kubernetes are in [deploy/](../deploy).

## Deploy to Vercel

Use **Deploy with Vercel** to copy the repository to your Git account. For an existing fork, import
it as a new Vercel project and keep the root directory at the repository root.
[Pressjet README](https://github.com/tonysantana1492/pressjet#self-hosting)

Vercel builds the existing `Dockerfile` with its Container Runtime, available in beta on all plans.
Vercel Hobby is free within its included quotas for personal, non-commercial projects. On Hobby, copy
the repository to a personal Git account. Commercial deployments on Vercel require Pro or Enterprise.
[Container Runtime](https://vercel.com/docs/functions/runtimes/container) ·
[Hobby plan](https://vercel.com/docs/plans/hobby) ·
[Git repository limits](https://vercel.com/docs/limits#connecting-a-project-to-a-git-repository) ·
[Commercial use](https://vercel.com/docs/limits/fair-use-guidelines#commercial-usage)

1. Generate a secret with `openssl rand -hex 32` and save it in Vercel as `PRESSJET_API_KEY`.
2. Keep `PORT` at `8080` so Vercel sends requests to the port exposed by the container. The button
   fills in this value. Set it manually when importing a fork.
3. Set `PRESSJET_MAX_CONNECTIONS_PER_ADDRESS` to `0`. Every request reaches the container through
   Vercel's proxy, whose addresses are not published, so the per-address cap would count all your
   clients as one.
4. Deploy and use the HTTPS deployment URL as the base URL in your backend or Pressjet SDK.

After deployment, check the API and render a PDF. Set `PRESSJET_API_KEY` in your terminal to the
same secret you saved in Vercel before running these commands.

```bash
PRESSJET_URL=https://your-project.vercel.app
curl -fsS "$PRESSJET_URL/health"
curl -fsS "$PRESSJET_URL/v1/html" \
  -H "Authorization: Bearer $PRESSJET_API_KEY" -H 'Content-Type: application/json' \
  -d '{"version":1,"html":"<p>Hello from Pressjet</p>"}' -o pressjet.pdf
```

Vercel Functions apply request size, response size, and duration limits in addition to Pressjet's
own settings. Plan for a 4.5 MB request limit and a 4.5 MB limit for non-streamed responses. Cache
entries and rate limits are local to each autoscaled instance. [Vercel Functions limits](https://vercel.com/docs/functions/limitations)

## Deploy the signing demo to Vercel

This button deploys the entire PDF API and the two-recipient signing workflow in one Vercel
project. Both use the same base URL and API key. The image uses Pressjet Beta 7 and starts the
sender dashboard, signing worker and a private, temporary PostgreSQL database. It creates a
test certificate at startup for both the signing workflow and direct PDF signing through
`POST /v1/sign`. [Deploy the PDF API and signing demo to Vercel](https://vercel.com/new/clone?repository-url=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet&root-directory=deploy%2Fvercel-signing-demo&project-name=pressjet-signing-demo&env=PRESSJET_API_KEY%2CPORT&envDefaults=%7B%22PORT%22%3A%228080%22%7D&envDescription=Generate%20a%20demo%20key%20with%20openssl%20rand%20-hex%2032%20and%20leave%20PORT%20set%20to%208080.%20This%20demo%20clears%20all%20documents%20on%20restart.&envLink=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet%2Fblob%2Fmain%2Fdocs%2Fself-hosting.md%23deploy-the-signing-demo-to-vercel)

**Temporary data.** Use fictitious recipients and sample documents. The database, invitations,
signatures, PDFs and evidence disappear when Vercel stops, replaces or restarts the instance.
Requests routed to a different instance have their own separate state. Try the flow from the
production URL in one sitting and download the files you want to keep.
[Use your own database for signing](#use-your-own-database-for-signing) ·
[Vercel instance lifecycle](https://vercel.com/docs/functions/runtimes/container#scale-in-behavior)

1. In Vercel, set `PRESSJET_API_KEY` to the output of `openssl rand -hex 32` and leave `PORT`
   at `8080`. For a manual import, set Root Directory to `deploy/vercel-signing-demo`.
2. Use the deployment URL as the PDF API base URL. Check `GET /health` and `GET /v1/info`,
   then try the [PDF rendering example](#deploy-to-vercel). To use the signing workflow, open
   the same URL in your browser and choose **Use a project API key**. Enter the key you set in Vercel.
3. Prepare the sample agreement with two distinct test addresses, such as `client@example.test`
   and `company@example.test`. Review the preview and send it for signature.
4. Open or copy the first invitation from the dashboard. Sign with a test name, return to the
   dashboard, and open the second invitation when it appears. Demo invitations are shared manually.
5. After the second acceptance, download the signed PDF and evidence from the dashboard.

## Use your own database for signing

The [stateless signing API](signing-library.md) lets your application store the envelope in its
own database and send the invitations. PressJet validates invitation tokens, enforces the signing
order, and seals the PDF with signed evidence.

### Use the built-in signing panel

Keep your application database and sign-in system. Your backend checks the sender’s project
permissions, then calls the signing API with a project secret key. To open the built-in panel
from your application, call `POST /v1/signing/panel-links` and send the browser to the returned
short-lived URL. You can also call the signing API from your own sender and signer interfaces.
[Open the panel from your application](https://github.com/tonysantana1492/pressjet/blob/main/docs/signing.md#open-the-panel-from-your-application) ·
[Build your own interface](https://github.com/tonysantana1492/pressjet/blob/main/docs/signing.md#bring-your-own-interface)

PressJet authorizes each recipient through their invitation token, enforces signing order and
records consent against the exact PDF version the recipient reviewed. The signing worker seals
the final PDF with the configured PKCS#12 identity and publishes it with cryptographically
signed evidence. Your backend can keep the envelope ID with its own records and retrieve both
files from the signing API. [Signing endpoints](https://github.com/tonysantana1492/pressjet/blob/main/docs/signing.md#http-entry-points)

For persistent signing, point `pressjet signing serve` and `pressjet signing worker` at the
same PostgreSQL database you manage using `PRESSJET_SIGNING_DATABASE_URL`. Use a dedicated
database on persistent storage for envelopes, invitations, consent records, PDFs and evidence.
Keep `PRESSJET_SIGNING_LINK_SECRET` and the worker’s signing identity stable across restarts.
The current self-hosted pilot connects to PostgreSQL over loopback or a Unix socket.
[Start the self-hosted pilot](https://github.com/tonysantana1492/pressjet/blob/main/docs/signing.md#start-the-pilot)

## API keys

A server needs keys; it refuses to start without them.

**One key.** `PRESSJET_API_KEY` accepts a single secret, allowed every operation, `sign`
included. Good for one backend talking to its own Pressjet.

**A key file.** `PRESSJET_API_KEYS_FILE` points to a JSON file that lists many keys, each with its
own name, permissions and rate limit. The server stores only the SHA-256 of each key, so the file
can be read by operators without revealing usable keys.

```bash
pressjet keys new --id billing-service
pressjet keys new --id customer-portal --publishable
```

Each command prints the key once and the entry to add to the file:

```json
{
  "keys": [
    { "id": "billing-service", "hash": "sha256:…" },
    { "id": "reports", "hash": "sha256:…", "operations": ["generate", "merge"],
      "rateLimit": { "perMinute": 600, "burst": 100 } },
    { "id": "customer-portal", "hash": "sha256:…", "kind": "publishable",
      "allowedOrigins": ["https://app.example.com"] },
    { "id": "old-backend", "hash": "sha256:…", "disabled": true }
  ]
}
```

| Field | Meaning |
| --- | --- |
| `id` | Name in logs, metrics and rate limits: letters, digits, `-`, `_`, `.`; at most 64. |
| `hash` | `sha256:` and the hex SHA-256 of the key, as `keys new` prints it. |
| `kind` | `secret` (default) or `publishable`. |
| `operations` | Allowed operations; default all but `sign` and `signing` for secret keys, `generate`, `preview`, `check` and `verify` for publishable ones. A secret key signs PDFs only when its list names `sign`, and runs the envelope signing operations only when it names `signing` (see [Signing](#signing) and [Envelope signing keys](#envelope-signing-keys)). A publishable key can never `sign` or `signing`. |
| `allowedOrigins` | Exact browser origins. Required for publishable keys; on a secret key it enables CORS answers for those origins. |
| `rateLimit` | `perMinute` and optional `burst` (default a sixth of `perMinute`). Omit for no limit. |
| `maxConcurrent` | Requests this key may have in progress at once (1–8192); default `PRESSJET_MAX_CONCURRENT_PER_KEY` or, when that is unset, the server's share described there. |
| `signVerificationCodes` | Whether the [verification codes](verification.md#key-scopes) of this key's documents are signed, for the key's own scope. Default `true` for secret keys; a publishable key can never sign them. |
| `disabled` | `true` keeps the entry but stops the key from working. |

The server checks the file every five seconds and reloads it when its contents change. A file that no
longer parses is reported on standard error and the previous keys stay in force, so a typo never
locks everyone out. To rotate a key: add the new one, move clients to it, then disable or remove the
old one.

**Secret and publishable keys.** Secret keys start with `pj_sk_` and belong on servers only.
Publishable keys start with `pj_pk_` and are meant to ship inside a web page: the server accepts
them only on requests whose `Origin` is in the key's list and only for the key's operations; only those
answers carry `Access-Control-Allow-Origin`. Preflight requests all get the same answer, so they
reveal nothing about which origins have keys. Give them a modest rate limit, because
anyone can copy a key from a page.

`PRESSJET_AUTH=disabled` turns authentication off entirely. Use it only on a private network that
nothing untrusted can reach; the server warns at start. With a signing certificate configured it
refuses to start, because every caller could sign with it, unless you also set
`PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING=1`.

## Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `PRESSJET_HOST` | `0.0.0.0` | Address to listen on. |
| `PRESSJET_PORT` | `8080` | Port; `0` picks a free one and prints it. |
| `PRESSJET_API_KEY` | | One secret key (32+ characters). |
| `PRESSJET_API_KEYS_FILE` | | Path of the key file. |
| `PRESSJET_AUTH` | | `disabled` to run without keys. |
| `PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING` | `false` | `true` (or `1`) lets a server with `PRESSJET_AUTH=disabled` start with a signing certificate, so every caller may sign. Without it, that combination stops the start. |
| `PRESSJET_RATE_LIMIT_PER_MINUTE` | `0` (none) | Rate limit for `PRESSJET_API_KEY` or a server without keys. |
| `PRESSJET_RATE_LIMIT_BURST` | a sixth of the above | Burst for that limit. |
| `PRESSJET_WORKERS` | CPU count | Worker processes, one job each at a time. |
| `PRESSJET_SHORT_JOB_WAIT_MS` | `0` | With at least two workers, a positive value reserves one worker for small jobs whose queue wait reaches this age in milliseconds. Zero enables the regular FIFO pool for all workers. |
| `PRESSJET_MAX_QUEUE` | `32` | Requests that may wait for a worker before new ones get `503 server_busy`. |
| `PRESSJET_MAX_CONCURRENT_PER_KEY` | with several keys, `PRESSJET_MAX_RUNNING_PER_KEY` + a quarter of `PRESSJET_MAX_QUEUE` (at least 1); with one key or `PRESSJET_AUTH=disabled`, half of workers + queue | Requests one key may have in progress at once (1–8192), from arrival until its client has the answer, so one caller cannot take every slot. Beyond it the key gets `429 rate_limited`. A value set here applies however many keys there are; a key's `maxConcurrent` overrides it. |
| `PRESSJET_MAX_RUNNING_PER_KEY` | with several keys, one fewer than `PRESSJET_WORKERS` (at least 1); with one key or `PRESSJET_AUTH=disabled`, every worker | Jobs one key may have on workers at once (1–64) while another key has a job waiting for a worker. When nobody else is waiting, a key may also take any idle worker, so a single busy key still uses the whole machine. Once another key's job is waiting and not itself held at its own share, the busy key's next jobs wait until it is back under this number, and the other key's job takes the next worker that comes free, within one job's time. Jobs already running are never stopped. With a single worker there is nothing to share. A value set here applies however many keys there are. Durable jobs count toward their project's jobs but never wait for them. |
| `PRESSJET_MAX_CONNECTIONS` | `1024` | Open connections at once. A connection beyond it is closed as soon as it is accepted. Sixteen more are kept for the machine's own address (`127.0.0.1`, `::1`, or `127.0.1.1` where the system maps its hostname there), so a health check run inside the container, such as the image's `HEALTHCHECK` or `pressjet healthcheck`, still gets an answer when every other slot is taken. The reserve also covers a server bound to one address (`PRESSJET_HOST`) when the check connects from that same address, as `pressjet healthcheck` does with `PRESSJET_HOST` set. A reverse proxy on the same machine also connects from the machine's own address, so it can take the reserved connections too. A probe from outside, such as a Kubernetes `httpGet` probe from the node, has no reserve. |
| `PRESSJET_MAX_CONNECTIONS_PER_ADDRESS` | `64` | Open connections at once from one client address; an IPv6 `/64` counts as one address. A connection beyond it is closed as soon as it is accepted, so one host cannot take every slot. The machine's own addresses (`127.0.0.1`, `::1`, `127.0.1.1`, and the address the server is bound to when a connection also comes from it) are not counted, so a reverse proxy in the same network namespace (the same pod, or the same host without container networking) is not limited. A proxy in another container or on another host connects from its own address: list it in `PRESSJET_PROXY_ADDRESSES`. Raise the cap when many clients reach the server through one address that is not a proxy you run (a NAT gateway), or set `0` to turn it off. |
| `PRESSJET_PROXY_ADDRESSES` | | Addresses and ranges, separated by commas (`10.0.0.0/8, 192.0.2.10`), whose connections are not counted against `PRESSJET_MAX_CONNECTIONS_PER_ADDRESS`: the reverse proxies, ingress controllers or load balancers that carry many clients' connections. They still count against `PRESSJET_MAX_CONNECTIONS`. On Kubernetes, list the pod and node ranges the ingress and Service traffic arrive from. The server warns at start about a range wider than an IPv4 `/8` or an IPv6 `/32`. |
| `PRESSJET_FIRST_BYTE_SECONDS` | `2` | Time a new connection may stay silent before the first byte of its request (1 to 120). After that byte, `PRESSJET_HEADER_TIMEOUT_MS` applies. |
| `PRESSJET_HEADER_TIMEOUT_MS` | `10000` | Time for request headers to arrive once the request has begun; also closes idle keep-alive connections. |
| `PRESSJET_WRITE_TIMEOUT_MS` | `30000` | Close a connection if a pending response write makes no progress for this long. |
| `PRESSJET_MIN_WRITE_BYTES_PER_SECOND` | `16384` | Slowest a client may take an answer, as an average since the answer started. Every 10 seconds after the first 10, the bytes sent so far must reach this rate times the time elapsed less 10 seconds, or the connection is closed. The burst that first fills the socket buffers (up to a few MiB) counts, so a client reading far below the rate is cut after minutes, not seconds. `0` turns the check off. |
| `PRESSJET_RESPONSE_WRITE_SECONDS` | `120` | With the minimum rate turned off, the longest an answer may take to reach its client. With it on, a client that keeps up the minimum rate may take longer, so a large document still reaches a slow link. |
| `PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES` | 4 × `PRESSJET_MAX_RESPONSE_BYTES` | Bytes of rendered answers held for their clients at once, across all requests (from `PRESSJET_MAX_RESPONSE_BYTES` to just under 4 GiB). A finished answer that does not fit waits for room until its job's deadline, then gets `503 server_busy`; an answer that fits never waits behind a larger one. The count is approximate: an answer is charged in full even when the cache shares its bytes, and it is released once the last part is handed to the socket, which may still be sending it. |
| `PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES_PER_KEY` | with several keys, a quarter of the above and at least `PRESSJET_MAX_RESPONSE_BYTES`; with one key or `PRESSJET_AUTH=disabled`, all of it | The part of that budget one key may hold. A key whose next answer would exceed it gets `429 rate_limited` with `Retry-After`, so one key's slow clients cannot keep other keys' answers waiting. With a single key (`PRESSJET_API_KEY`, a key file listing one key, or no keys) there is no one to share with, so by default that key may use the whole budget. A value set here applies however many keys there are. |
| `PRESSJET_BODY_TIMEOUT_MS` | `10000` | Time for an admitted request's body to arrive. |
| `PRESSJET_TIMEOUT_MS` | `30000` | Deadline for rendering, including the wait in the queue. |
| `PRESSJET_MAX_REQUEST_BYTES` | 20 MiB | Largest request body. |
| `PRESSJET_MAX_RESPONSE_BYTES` | 64 MiB | Largest PDF or preview a job may produce. |
| `PRESSJET_MAX_PAGES` | `200` | Pages per document (up to 2,000). |
| `PRESSJET_MAX_NODES` | `20000` | Nodes per document. HTML may have 6 elements and comments and 16 000 bytes of styles per node. Raising it needs a proportionally larger `PRESSJET_WORKER_HEAP_MB`. |
| `PRESSJET_MAX_PIXELS` | 24,000,000 | Image pixels per request, counted from image dimensions. |
| `PRESSJET_WORKER_HEAP_MB` | `512` | Memory cap of each worker process. Sized for the default `PRESSJET_MAX_NODES`; raise it in proportion when raising that. |
| `PRESSJET_WORKER_RECYCLE_RSS_MIB` | `96` | Resident memory (MiB) above which a worker is replaced by a fresh process after its job; `0` keeps every worker. The memory a large document used stays with its worker until then. The fresh process starts before the next job takes the worker's place, so queued jobs are not refused. Linux only (read from `/proc`); on other systems workers are kept. |
| `PRESSJET_CACHE_BYTES` | 64 MiB | Result cache size; `0` disables it. Signed answers are never cached. |
| `PRESSJET_CACHE_TTL_MS` | `60000` | How long a cached result is kept. |
| `PRESSJET_FONTS_DIR` | | A folder of `.ttf` and `.otf` files (64 at most) installed for every document at startup, in the server, its workers and the CLI. `/v1/info` lists their families. Fonts whose license forbids embedding stop the start. |
| `PRESSJET_ACCESS_LOG` | `true` | One JSON line per request on standard output. |
| `PRESSJET_LOG_FAILURES` | `false` | Also write each refusal's reason to standard error. |
| `PRESSJET_SERVER_TIMING` | `false` | `true` (or `1`) adds a `Server-Timing` header to fresh renders. Its queue duration shows how busy the server is to every key holder, so it is off unless you are measuring. |
| `PRESSJET_METRICS_TOKEN` | | Enables `GET /metrics` behind this bearer token (32+ characters). |
| `PRESSJET_SIGNING_P12_BASE64` | | PKCS#12 certificate and key for `/v1/sign`, base64. |
| `PRESSJET_SIGNING_P12_PASSPHRASE` | | Its passphrase. |
| `PRESSJET_SIGNING_LOCATION` | | Location shown by PDF readers. |
| `PRESSJET_SIGNING_CONTACT` | | Contact shown by PDF readers. |
| `PRESSJET_VERIFICATION_KEY` | | Seed of the Ed25519 key that signs [verification codes](verification.md), base64 (`pressjet keys verification` makes one). The server, its workers and the CLI sign with it; `/v1/info` lists the public half. |
| `PRESSJET_SIGNING_KEYS` | | The key ring for `/v1/signing/*`, as JSON text. Set this or the file variable, not both. See [Envelope signing keys](#envelope-signing-keys). |
| `PRESSJET_SIGNING_KEYS_FILE` | | Path of a file holding the key ring. |
| `PRESSJET_SIGNING_TRUSTED_PROXY_IP` | | Signing service only. The loopback IPv4 address the reverse proxy connects from; its `X-Real-IP` then counts as the client address for rate limits and receipts. Needs `PRESSJET_SIGNING_PROXY_SECRET`. See [signing API](signing-api.md#acceptance-receipts-and-signed-evidence). |
| `PRESSJET_SIGNING_PROXY_SECRET` | | Signing service only. The secret that proxy sends as `X-Pressjet-Proxy-Secret`: at least 32 visible ASCII characters. See [signing API](signing-api.md#acceptance-receipts-and-signed-evidence). |

A value out of range stops the start with a message naming the variable.

Every successful response says how it was produced in `x-pressjet-served`: `rendered`, `shared`
(an identical request was rendering at the same moment and its result answered both) or `cache`.
Benchmarks should send distinct requests and verify this header to measure rendering.
With `PRESSJET_SERVER_TIMING=1`, fresh renders also include `Server-Timing`.
The `queue` duration covers admission to the job pool through acquiring a worker
slot. The `render` duration covers wall time holding that slot, including worker
communication and any reference service call. Both are in milliseconds.
HTTP upload, authorization, job hashing and response transfer fall outside these two intervals.

## TLS and reverse proxy

Pressjet speaks plain HTTP and does not terminate TLS. The compose file publishes the port on
`127.0.0.1` only. To serve the internet, put a TLS-terminating reverse proxy or load balancer in
front of it, and give that proxy its own connection limits, request-size limits and slow-client
timeouts: the server's limits protect one process, not a public edge.

- List the proxy's address in `PRESSJET_PROXY_ADDRESSES`. A proxy in another container or on
  another host otherwise counts as a single client against `PRESSJET_MAX_CONNECTIONS_PER_ADDRESS`.
- For the signing service, set `PRESSJET_SIGNING_TRUSTED_PROXY_IP` and
  `PRESSJET_SIGNING_PROXY_SECRET` as described in [signing API](signing-api.md#limits).
- Keep the first-byte, header, write-rate and response settings in the table above as a second
  layer behind the proxy's own.
- Probe `/health` from inside the container (`pressjet healthcheck`), not through the public edge.
- If you publish the port yourself, bind it to the interface the proxy uses, not `0.0.0.0`.
- The Compose file publishes `127.0.0.1:8080:8080`. To publish on all interfaces, change the
  mapping to `"8080:8080"` (only behind a TLS proxy).

## Sizing and scaling

When a mixed workload needs a latency target, `PRESSJET_SHORT_JOB_WAIT_MS` lets small native HTML and generate requests keep their place in the regular queue while waiting to use the reserved worker. Eligibility uses a JSON body of at most 16 KiB. Body size is a scheduling estimate. Multipart requests, reference renders and other operations use the regular workers. The pool enforces the configured worker count, queue limit, per-key admission and job deadline across both paths.

- A worker renders one job at a time, so `PRESSJET_WORKERS` equal to the CPUs is right for most
  loads. A worker may grow up to `PRESSJET_WORKER_HEAP_MB`; a 500-page invoice needed
  `PRESSJET_WORKER_HEAP_MB=900` and fails at the default 512. The warm service measured about
  15–28 MiB on the [invoice benchmark](../bench/competitors/README.md), including charged file
  cache.
- A worker keeps some of the memory a large document used after the job ends. Measured on x86-64,
  in MiB resident for the glibc build (the one the Docker image runs) and the static musl build: 13
  and 11 after the start-up render; 13–21 and 13–24 after a mix of one-page to 330-row invoices and
  reports; 43 and 26 after a 1,650-row invoice; 63 and 152 after a 6,600-row invoice; 235 and 151
  after an 8,000-row HTML invoice. The default `PRESSJET_WORKER_RECYCLE_RSS_MIB=96` replaces only
  workers left that large: on glibc the 6,600-row invoice stays under it and its worker is kept,
  on musl it is replaced. A replaced worker's caches of request fonts and decoded images go with
  it, and those caches count toward its resident memory, so heavy use of large request fonts or
  images can by itself bring a worker to the threshold and have it replaced.
- On the [page-count benchmark](../README.md#page-count-and-concurrent-clients) a page cost
  1.3–2.6 ms of CPU, and one pinned CPU served 593 one-page documents per second to one client
  (p95 2.2 ms) and 791 to eight clients (p95 13.7 ms). Heavy images and very dense pages cost
  more. Measure your own documents with `bench/bench.py`.
- The server keeps no state that matters between requests (the cache is an optimization), so scale
  out by running more instances behind a load balancer. Rate limits are per instance: divide a
  key's limit by the number of instances, or put a gateway in front for exact global limits.
- `503 server_busy` with `Retry-After: 1` means the queue is full: add instances or workers. The
  SDKs retry it automatically.
- Each key may have only its share of requests in progress (`PRESSJET_MAX_CONCURRENT_PER_KEY` or
  the key's `maxConcurrent`); beyond it the key gets `429 rate_limited`, so one busy or slow
  caller cannot starve the others. With several keys, a busy key may use every idle worker, but
  as soon as another key is waiting, the next free worker goes to that key
  (`PRESSJET_MAX_RUNNING_PER_KEY`). Connections are capped overall (`PRESSJET_MAX_CONNECTIONS`)
  and per client address (`PRESSJET_MAX_CONNECTIONS_PER_ADDRESS`), must begin their request
  within `PRESSJET_FIRST_BYTE_SECONDS`, and must send their headers and body within their
  deadlines. Behind a reverse proxy or load balancer that connects from its own addresses, list
  them in `PRESSJET_PROXY_ADDRESSES` so its pooled connections are not capped per address.
- A request stays in progress, and its answer stays counted against
  `PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES` and its key's share, until the client has taken the
  answer. A client whose average since the answer started falls below
  `PRESSJET_MIN_WRITE_BYTES_PER_SECOND` is disconnected; it receives fewer
  bytes than the answer's `Content-Length`, so a truncated document is never mistaken for a
  complete one. At the default, a 60 MiB PDF needs about an hour on the slowest link allowed.

## Observability

- **Access log.** Each request writes one JSON line: time, request id, key id, operation, status,
  duration and sizes. A signing request also names its `signingOperation` (`view`, `seal`, ...); that
  field is in the log only, not a metrics label. Document content is never logged.
- **Request ids.** A safe `X-Request-Id` from the caller is kept, otherwise one is made; it is in the
  response header, the access log and every error body.
- **Metrics.** With `PRESSJET_METRICS_TOKEN` set, `GET /metrics` serves Prometheus text: requests by
  operation and status, time spent, queue and worker gauges, cache hits, and
  `pressjet_responses_cut_total`, the answers closed because the client took them too slowly, by
  `reason`: `rate` (below `PRESSJET_MIN_WRITE_BYTES_PER_SECOND`), `deadline` (past
  `PRESSJET_RESPONSE_WRITE_SECONDS` with no minimum rate) or `stall` (no progress for
  `PRESSJET_WRITE_TIMEOUT_MS`).

## Security model

- Documents are data, never code: every object is checked against closed lists of node kinds,
  properties and styles, with bounds on numbers, text, depth, nodes, pages and pixels.
- Nothing is fetched: images arrive in the request. Nothing is read from disk while rendering; fonts
  are compiled in.
- Each job runs in a separate worker process started without the server's environment, with a
  memory cap (`RLIMIT_DATA`) and a deadline after which it is killed and replaced. Only the jobs
  that certify a PDF (`/v1/sign`, the signing pilot's seal and the envelope's `seal` and
  `void-copy`) receive the signing key, in a buffer wiped once it is sent; the worker that
  received it is ended after that one job and a fresh one takes its place. Envelope calls receive
  the key ring the same way, and a worker that holds it serves only envelope calls.
- Error details describe the request's structure (for example
  `unknown font family at /children/0/…/fontFamily`); they repeat no document content beyond the
  key names the caller wrote, shortened.
- Cached results are kept per API key, so one tenant cannot detect another's documents by timing.
- Keys are compared by their SHA-256 digests; the key file holds no usable secrets.

Report vulnerabilities as described in [SECURITY.md](../SECURITY.md).

## Signing

`/v1/sign` adds a PAdES B-B signature (`ETSI.CAdES.detached`, SHA-256, RSA) with the server's
certificate. Provide the certificate and key as a PKCS#12 file:

```bash
openssl pkcs12 -export -inkey key.pem -in cert.pem -certfile chain.pem -out signer.p12
export PRESSJET_SIGNING_P12_BASE64="$(base64 < signer.p12 | tr -d '\n')"
```

A certificate that cannot be read stops the start. Without one, `/v1/sign` answers
`501 signing_not_configured` and `/v1/info` leaves `sign` out of its operations.

Who may sign: the single `PRESSJET_API_KEY` may. A key in `PRESSJET_API_KEYS_FILE` may only when
its entry lists `sign` in `operations`; otherwise `/v1/sign` and the MCP `sign_pdf` tool answer
`403 forbidden`. To give a key every operation, both kinds of signing included:

```json
{ "id": "billing-service", "hash": "sha256:…",
  "operations": ["generate", "draw", "merge", "overlay", "preview", "rasterize", "sign", "html",
                 "check", "verify", "template-render", "signing"] }
```

The signature records the server's clock. `signingTime` may be left out; a value more than 300
seconds from the server's clock is refused with `400 invalid_request`, and a value within that
window is replaced by the server's time.

## Envelope signing keys

The stateless `/v1/signing/*` routes keep nothing: the integrator stores each envelope in their own
database, and PressJet seals it with a secret so that a changed copy is refused. Those secrets are the
key ring. Without one, all ten routes answer `501 signing_keys_not_configured` and `/v1/info` leaves
`signing` out of its operations. `seal` and `void-copy` also need the certificate of
[Signing](#signing) and otherwise answer `501 signing_not_configured`.

Only `seal` and `void-copy`, the two calls that certify a PDF, receive the certificate, and the
worker that ran one is replaced afterwards. Every envelope call receives the key ring. At most one
worker that received only the key ring is kept apart, for the next envelope call that does not
certify a PDF; a job of another kind that finds it the only idle worker ends it and runs on a fresh
worker. So neither secret stays in a worker that serves other jobs.

This is an example: generate your own; never use this one. It is public, so anyone can forge envelopes
sealed with it.

```json
{
  "current": "2026-12",
  "keys": {
    "2026-12": "tHmXq1m3q8W5kYJ0lq6Xg0wY8pQeVb2c4nZr7sUa9dE"
  }
}
```

Each secret is 32 random bytes, base64url without padding. Make one, and put the JSON in
`PRESSJET_SIGNING_KEYS` or in a file named by `PRESSJET_SIGNING_KEYS_FILE`:

```bash
openssl rand -base64 32 | tr '+/' '-_' | tr -d '='
```

`current` names the key that seals and issues invitations; it must be one of `keys`. A key id has 1 to 32
letters, digits, `.`, `_` or `-`, and the ring holds at most 32 keys and 64 KiB. A start fails, naming the
variable and the reason (never key material), when both variables are set, when the value is blank or not
Unicode, when the file cannot be read or when the ring is invalid: a repeated or malformed key id, a secret
that is not 32 bytes, a `current` that is not in `keys`, more than 32 keys, or text that is not the JSON
above. The ring is read at start, so a change
needs a restart. Keep it with the server's other secrets and away from the database that stores the
envelopes: the guarantee that a stored envelope was not edited depends on it.

**Rotation.** Add a new key id to `keys` and set `current` to it. New envelopes and every change to an
existing one are sealed with the new key, while envelopes sealed with the old key still verify. Keep the old
key id until no stored envelope names it in `seal.kid` or `tokenKid`, and until its pending invitations have
been used or have expired, then remove it. An envelope whose key was removed is refused with
`envelope_seal_invalid`. Removing a key id that an envelope's `tokenKid` still names makes `effects` for
that envelope fail with `501 signing_keys_not_configured`, because its invitations can no longer be
checked.

**Who may call.** The single `PRESSJET_API_KEY`, and secret keys whose `operations` list names
`signing`; a key without an `operations` list does not get it. See [API keys](#api-keys). With
`PRESSJET_AUTH=disabled` and a key ring, every caller that reaches the server may run the
envelope operations, and the server logs a warning when it starts; keep such a server on a
private network. A server's keys share one trust domain: any key with `signing` can operate on any envelope. It also lets that key prepare any template in the
registry, even one whose explicit list lacks `template-render`. A request is limited by
`PRESSJET_MAX_REQUEST_BYTES` like any other, and the signing routes set no limit of their own. PDFs may be
16 MiB and drawn images 128 KiB. A 16 MiB PDF is 21.3 MiB as base64, so the default 20 MiB fits PDFs up to
about 14 MiB. The largest `seal`, with 64 images, is about 32 MiB, so set `PRESSJET_MAX_REQUEST_BYTES` to
34 MiB (`35651584`) to use the full caps.

Template preparation needs a template registry (`PRESSJET_TEMPLATE_DIR`); without one, or for an unknown
template, `prepare` answers 404. Every signing answer is `Cache-Control: private, no-store`.

**Clock.** The server stamps every change with its own `SystemTime::now()`, and an envelope never accepts
an instant earlier than one it already records. A clock that steps back, or skew between replicas, answers
`409 clock_behind` on the next change. Run NTP on every replica. The refusal is transient: repeat the
request once the skew has passed.

**Load.** Every signing call, including each signer-page `view`, takes a worker slot and counts toward
`PRESSJET_MAX_QUEUE`, `503 server_busy` and the per-key `maxConcurrent`. The worker kept apart for
envelope calls counts toward `PRESSJET_WORKERS`. Envelope calls that do not certify a PDF and run one
after another reuse it, adding well under a millisecond; concurrent ones beyond the first run on a
worker that is then replaced. A job of another kind that finds only that worker idle ends it and waits
for a fresh process, which adds about 5 ms to a small render. To keep signer traffic from
crowding out rendering (or the reverse), give signing its own key with its own `maxConcurrent`.

## Verification codes

Documents with the `verification` property carry a code on every page; see
[Barcodes and verification codes](verification.md). To sign those codes, make a key once and
keep its seed with the server's other secrets:

```bash
pressjet keys verification
export PRESSJET_VERIFICATION_KEY='<the seed it printed>'
```

A seed that cannot be read stops the start. Without one, codes carry no signature. Publish the
public key where verifiers can find it; `/v1/info` also answers it as `verificationKey`.
`/v1/verify` and `pressjet verify` read scanned codes back. Each signed code names the
[key scope](verification.md#key-scopes) of the API key that asked for the document; publishable
keys, and entries with `"signVerificationCodes": false`, get unsigned codes.

## Without Docker

Releases after 0.1.0-beta.7 include Linux binaries for glibc 2.28+, and a static musl build for
Alpine and older systems (`pressjet-<tag>-<arch>-unknown-linux-gnu.tar.gz` and
`…-unknown-linux-musl.tar.gz`, for `x86_64` and `aarch64`); 0.1.0-beta.7 and earlier ship only the
static build. Prefer the glibc build where it runs: on one core it renders about 1.4 times as many
one-page documents per second as the static build
([measurement](../bench/perf/ALLOCATOR.md#glibc-vs-static-musl)). On a glibc older than 2.28
(Amazon Linux 2, CentOS 7, Ubuntu 18.04) use the static build. Build one yourself with Rust 1.100+:

```bash
cargo build --release -p pressjet-server
./target/release/pressjet --help
```

`pressjet render document.json -o document.pdf` renders a file without a server, which is handy for
scripts and for checking a document.

The local CLI uses the same `PRESSJET_MAX_PIXELS` setting for `render`, `check`, `template`,
`dev` and `redact`. The default is 24,000,000 pixels and the accepted range is 1 to 200,000,000.
This command raises the budget to 100 million pixels for one render. `redact` also stops after
`PRESSJET_REDACTION_TIMEOUT_MS` (default 30,000, range 100 to 600,000), runs each redaction in a
child process limited to `PRESSJET_REDACTION_HEAP_MB` of memory (default 1,024, range 16 to
65,536) and `PRESSJET_REDACTION_CPU_MS` of processor time (default the time budget), and issues
plans under
`--plan-key-file`, or else a per-user key in `~/.config/pressjet`; see
[Redaction](guides/redaction.md).

```sh
PRESSJET_MAX_PIXELS=100000000 pressjet render photos.json -o photos.pdf
```

## Print existing HTML

`POST /v1/html` needs nothing extra: the workers compile the HTML and its CSS into the native
format and render it with the engine ([what the compiler reads](html.md)). The response header
`x-pressjet-engine: native` says so.

### The optional reference service

A deployment may also run the WeasyPrint service and send `"engine": "reference"` to compare
with it. It listens on a private Unix socket shared with the Rust server. From the repository root, configure the key file as described above and build both images from the same checkout.

```sh
docker compose -f deploy/docker-compose.yml -f deploy/html.compose.yml up -d --build
```

Without the socket, a request with `"engine": "reference"` gets `501 html_not_configured`. Send populated UTF-8 HTML with `"engine": "reference"` to the same authenticated server used for native documents; the response header `x-pressjet-engine: reference` says the service printed it.

```sh
curl --fail-with-body http://localhost:8080/v1/html \
  -H "Authorization: Bearer $PRESSJET_API_KEY" -H 'Content-Type: application/json' \
  -d '{"version":1,"engine":"reference","html":"<h1>Invoice 42</h1><p>Total due: 100 USD</p>"}' -o invoice.pdf
```

The print profile accepts paragraphs, headings, tables, repeated table headers, running headers and footers, inline print CSS and attached stylesheets. Supply PNG/JPEG bytes under `images` keyed by the exact resource name used in the document. External stylesheet links, scripts, event attributes, CSS imports and unattached resources are refused. See the [tested templates and fidelity measurements](../experiments/html-invoices/COMMON.md).

Set `PRESSJET_HTML_MAX_BYTES` for Compose to select an HTML source limit between 16,384 (default) and 4,194,304 bytes, and `PRESSJET_HTML_CONCURRENCY` (1 to 64, default 2) for the conversions it runs at once. A refusal names every element, property and font the reference profile refused, in the problem's `detail`; `profile` may be `pdf-ua-1` or `pdf-a-2b`. A font that is not installed is refused rather than replaced. The JSON envelope is limited to the smaller of 4 MiB and the configured HTTP body limit. Up to eight stylesheets share 16 KiB. Up to 16 image attachments or explicit omissions share a 2 MB attachment budget. Images share four million pixels or the configured pixel limit, whichever is smaller. Admission, key permissions, tenant cache partitioning, page and node limits and the render deadline also apply. Publishable keys require an allowed origin and explicit permission for the HTML operation.

Each conversion runs in a fresh subprocess with a ceiling of 512 MiB of virtual memory, lowered by `PRESSJET_WORKER_HEAP_MB`. One service instance can run two conversions concurrently. Compose gives it a read-only root filesystem, private writable temporary storage, a process cap and no network interface for external connections. Mount the socket volume only in its matching API container. Build and restart the pair together whenever updating the protocol, renderer or fonts.

**Row layout inside the reference service.** The reference service automatically accelerates a run of at least eight matching top-level flex rows with fixed or growing text columns, including Latin invoice text and currency symbols. Page-edge rows, complex selectors, HTML tables, attached resources and PDF/UA retain their print-layout support. To compare a template against the reference renderer, set `PRESSJET_HTML_NATIVE_ROWS=0` on the HTML service container and recreate it. Set it to `1` to enable the optimization again. This setting affects only `"engine": "reference"` requests; the default native path does not use it. [Implementation and fidelity checks](architecture.md#optional-html-reference-service)

**Brand fonts.** Install trusted, static TrueType files read-only under `/usr/local/share/fonts` in the HTML container. Set `PRESSJET_HTML_FONTS` on that container to a comma-separated list of their family names. Select a default with the request's `fontFamily`. A CSS declaration on an element can override the default. The service checks the declared faces and embedding flags at startup. The branded and tagged PDF writer rejects missing glyphs and failed font subsetting. Supply only fonts licensed for every tenant of that deployment. Use a separate deployment for a private tenant catalog.

**Accessible invoices.** Select `"profile":"pdf-ua-1"` to retain semantic HTML structure in the PDF. Include an HTML language, a document title, descriptive headings, meaningful table headers and image alternatives. Use column or row scope on headers. Each data cell must have an associated header. Repeated header text stays visible on each page and appears once in the logical table. Validate each template and review reading order, language and alternative text with assistive technology. The [reference invoice](../services/html/invoice.ua.html) and a [list sample](../services/html/lists.ua.html) are checked with veraPDF during CI.

To reproduce the deployment check on Linux, install Docker, Python 3 and Poppler, build the server and run:

```sh
docker build -t pressjet:local .
services/html/check-deployment.sh pressjet:local
```

### Measure HTML and native invoices

On a Linux cgroup v2 host, pass a CSV destination to the deployment check. To regenerate the chart, install Matplotlib in the plotting environment.

```sh
services/html/check-deployment.sh pressjet:local results.csv
python3 bench/html_service.py --plot results.csv results.png
```

The command measures the deployment under test. The figures below come from the [service benchmark](../bench/competitors/README.md) of 29 November 2026 on an Intel Core i7-1265U: a release build, one pinned logical CPU and 1 GiB per container, one worker, and 21 warm sequential requests per cell. HTML went to `POST /v1/html` on the default native path.

| Invoice items | Input | HTTP median | CPU median | Peak RAM¹ |
| ---: | --- | ---: | ---: | ---: |
| 1 | HTML | 2.51 ms | 1.98 ms | 15.07 MiB |
| 1 | JSON | 2.00 ms | 1.52 ms | 15.32 MiB |
| 100 | HTML | 13.46 ms | 12.39 ms | 16.18 MiB |
| 100 | JSON | 7.77 ms | 7.43 ms | 16.39 MiB |
| 500 | HTML | 57.31 ms | 55.72 ms | 28.04 MiB |
| 500 | JSON | 31.95 ms | 31.47 ms | 28.41 MiB |

¹ Median of per-request peaks of the container's cgroup `memory.current`, which includes the warm service and charged file cache. These samples measure one host and workload. [Summary CSV](../bench/results/competitors-2026-11-29-summary.csv)

## Render a stored template

The template endpoint is available in builds that advertise `template-render` in `GET /v1/info`.
Set `PRESSJET_TEMPLATE_DIR` to an operator-owned, read-only mount. At startup the server
loads up to 128 files named `<id>.template.json`, up to 1 MiB each and 16 MiB in total.
IDs start with a lowercase ASCII letter or digit and can contain those characters and
hyphens, up to 64 characters. Restart with the previous directory to revert a change.
Secret keys with the default permissions include `template-render`. Scoped secret keys
require that operation explicitly.

Use a local candidate built by [the Compose example](../deploy/templates.compose.yml).

```sh
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
docker compose -f deploy/templates.compose.yml up --build -d
curl --fail http://127.0.0.1:8080/health
jq -c '{version: 1, data: .}' docs/agents/examples/invoice.data.json |
  curl --fail -H 'Content-Type: application/json' \
    -H "Authorization: Bearer $PRESSJET_API_KEY" \
    --data-binary @- http://127.0.0.1:8080/v1/templates/invoice/render -o invoice.pdf
pdfinfo invoice.pdf
```

The fixture produces two pages. The `PressJet-Template-Digest` response header identifies
the loaded bytes. The caller supplies data only. The server applies its normal request size,
queue, timeout and page limits.

[Template guide](agents/templates.md) · [HTTP contract](../spec/openapi.yaml)

## Try the local console

The [local console](../services/local-console/README.md) adds a loopback interface with
project keys, validation and activation of template revisions, and a local usage history.

## Certify a PDF

Add `"certify": true` to the existing signature object in `POST /v1/sign` to declare the
document final. The signing service adds the document modification policy to the same
certificate-backed signature. The certification option requires an unsigned PDF with
no existing permissions dictionary. Use the [recipient PDF verifier](product-delivery/reader-acceptance.md#verify-a-delivered-pdf)
with the recipient's public trust anchors to check signature integrity, chain trust and the
no-edits certification policy.

[PDF 32000-1 signature policy](https://opensource.adobe.com/dc-acrobat-sdk-docs/standards/pdfstandards/pdf/PDF32000_2008.pdf)

## Durable rendering jobs

Enable the [durable jobs pilot](durable-jobs.md) for HTML and stored templates with PostgreSQL.

## Local API and website

From the repository root:

```sh
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
docker compose -f deploy/local.compose.yml up --build -d
curl -fsS http://127.0.0.1:8787/health
curl -fsS http://127.0.0.1:8787/v1/html \
  -H "Authorization: Bearer $PRESSJET_API_KEY" -H 'Content-Type: application/json' \
  -d '{"version":1,"html":"<p>Local invoice</p>"}' -o invoice.pdf
```

Open the benchmark at http://127.0.0.1:4173/#forme. The website serves files from the local web directory. Build the playground assets with the [WASM package instructions](../sdks/wasm/README.md). Both ports bind to loopback. The local API uses a 1 GiB limit, one logical CPU, two workers and a 115 ms small-job wait. `PRESSJET_LOCAL_CPUSET` chooses a logical CPU available to Docker (default `0`). `PRESSJET_LOCAL_CPUS` controls the CPU quota. When changing the worker count, set `PRESSJET_LOCAL_WORKERS` and `PRESSJET_LOCAL_SHORT_WAIT_MS` together. For a single FIFO worker, set them to `1` and `0` respectively. Set `PRESSJET_LOCAL_MEMORY` to change the memory limit. Use the same environment with `docker compose -f deploy/local.compose.yml down` to stop the demo.
