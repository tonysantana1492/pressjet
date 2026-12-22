# Server configuration

Every environment variable the PressJet HTTP server reads, with its default and allowed range.
This page tracks `main`; for an installed server's operations and limits, check `GET /v1/info`. A value outside its allowed range stops startup and
reports the variable name.

[Start a local server](../self-hosting.md#run-it){ .pj-action }
[Set up API keys](../self-hosting.md#api-keys){ .pj-action }
[Size the worker pool](../self-hosting.md#sizing-and-scaling){ .pj-action }

## Listener and authentication

| Variable | Default | Meaning |
| --- | --- | --- |
| `PRESSJET_HOST` | `0.0.0.0` | Address to listen on. |
| `PRESSJET_PORT` | `8080` | Port; `0` picks a free one and prints it. |
| `PRESSJET_API_KEY` | | One secret key (32+ characters). |
| `PRESSJET_API_KEYS_FILE` | | Path of the key file. |
| `PRESSJET_AUTH` | | `disabled` to run without keys; `postgres` to keep organizations, projects, keys, plans, usage and templates in PostgreSQL (see [Tenancy](tenancy.md)). With `postgres`, `PRESSJET_API_KEY`, `PRESSJET_API_KEYS_FILE` and `PRESSJET_TEMPLATE_DIR` stop the start. |
| `PRESSJET_TENANCY_DATABASE_URL` | | With `PRESSJET_AUTH=postgres`, the tenancy database as a connection string over a Unix socket or loopback, like `PRESSJET_JOBS_DATABASE_URL` (it may name the same database). Tables are created at start under an advisory lock. Never logged. |
| `PRESSJET_ADMIN_TOKEN_FILE` | | With `PRESSJET_AUTH=postgres`, the file holding the token that opens `/admin/v1`: one line of 32 to 1024 visible characters, read once at start (at most 1 KiB is read). Not needed by a `PRESSJET_ROLE=worker` process. The token is never read from the environment and never logged. |
| `PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING` | `false` | `true` (or `1`) lets a server with `PRESSJET_AUTH=disabled` start with a signing certificate, so every caller may sign. Without it, that combination stops the start. |
| `PRESSJET_TICKET_KEYS` | | Base64 keys of 32 bytes, comma-separated, that sign and check [render tickets](render-tickets.md): the first signs, every one is accepted. `pressjet keys ticket` makes one. Every replica needs the same list. Needs API keys. |
| `PRESSJET_TICKET_SINGLE_USE` | | `memory` remembers spent single-use tickets in the process, which is right for one replica only. With the durable jobs database configured, the database remembers them for every replica, and this setting is not needed. |
| `PRESSJET_RATE_LIMIT_PER_MINUTE` | `0` (none) | Rate limit for `PRESSJET_API_KEY` or a server without keys. |
| `PRESSJET_RATE_LIMIT_BURST` | a sixth of the above | Burst for that limit. |

## Workers and queues

| Variable | Default | Meaning |
| --- | --- | --- |
| `PRESSJET_WORKERS` | CPU count | Worker processes, one job each at a time. |
| `PRESSJET_RENDER_MODE` | `adaptive` | Workers reuse compressed streams and font subsets for direct native requests below 8192 bytes. The budget is 64 KiB per worker. Scope changes and ineligible requests clear retained entries. Set `legacy` and restart to disable reuse. |
| `PRESSJET_EXPERIMENTAL_REUSE` | unset | Compatibility setting for upgrades from the optional reuse archive. Workers honor `false` as `legacy` and `true` as `adaptive` only when `PRESSJET_RENDER_MODE` is unset. |
| `PRESSJET_SHORT_JOB_WAIT_MS` | `0` | With at least two workers, a positive value reserves one worker for small jobs whose queue wait reaches this age in milliseconds. Zero enables the regular FIFO pool for all workers. |
| `PRESSJET_MAX_QUEUE` | `32` | Requests that may wait for a worker before new ones get `503 server_busy`. |
| `PRESSJET_MAX_CONCURRENT_PER_KEY` | with several keys, `PRESSJET_MAX_RUNNING_PER_KEY` + a quarter of `PRESSJET_MAX_QUEUE` (at least 1); with one key or `PRESSJET_AUTH=disabled`, half of workers + queue | Requests one key may have in progress at once (1–8192), from arrival until its client has the answer, so one caller cannot take every slot. Beyond it the key gets `429 rate_limited`. A value set here applies however many keys there are; a key's `maxConcurrent` overrides it. |
| `PRESSJET_MAX_RUNNING_PER_KEY` | with several keys, one fewer than `PRESSJET_WORKERS` (at least 1); with one key or `PRESSJET_AUTH=disabled`, every worker | Jobs one key may have on workers at once (1–64) while another key has a job waiting for a worker. When nobody else is waiting, a key may also take any idle worker, so a single busy key still uses the whole machine. Once another key's job is waiting and not itself held at its own share, the busy key's next jobs wait until it is back under this number, and the other key's job takes the next worker that comes free, within one job's time. Jobs already running are never stopped. With a single worker there is nothing to share. A value set here applies however many keys there are. Durable jobs count toward their project's jobs but never wait for them. |
| `PRESSJET_WORKER_HEAP_MB` | `512` | Memory cap of each worker process, on Linux. Sized for the default `PRESSJET_MAX_NODES`; raise it in proportion when raising that. macOS has no per-worker cap; the page, pixel and node limits bound each job there. |
| `PRESSJET_WORKER_RECYCLE_RSS_MIB` | `96` | Resident memory (MiB) above which a worker is replaced by a fresh process after its job; `0` keeps every worker. The memory a large document used stays with its worker until then. The fresh process starts before the next job takes the worker's place, so queued jobs are not refused. Linux only (read from `/proc`); on other systems workers are kept. |
| `PRESSJET_SPOOL_BYTES` | 1 MiB | `/v1/generate` bodies of at least this size are written to a file while they arrive instead of held in memory, and answers of at least this size are kept in a file too; `0` keeps every body and answer in memory. The worker reads a spooled body in place and keeps its base64 photos there until each is written into the PDF, so 500 pages with a photo each take about 11 MiB of private memory. The files hold page cache, which the kernel reclaims under pressure. |
| `PRESSJET_SPOOL_DIR` | the system temporary directory | Where the spooled bodies and answers are written, in a directory of their own that only the server's user can read, removed when the server stops. Needs to be writable: on a read-only root file system, mount a volume here. When the directory cannot be made, the server logs it and keeps bodies in memory. |

## Connections and deadlines

| Variable | Default | Meaning |
| --- | --- | --- |
| `PRESSJET_MAX_CONNECTIONS` | `1024` | Open connections at once. A connection beyond it is closed as soon as it is accepted. Sixteen more are kept for the machine's own address (`127.0.0.1`, `::1`, or `127.0.1.1` where the system maps its hostname there), so a health check run inside the container, such as the image's `HEALTHCHECK` or `pressjet healthcheck`, still gets an answer when every other slot is taken. The reserve also covers a server bound to one address (`PRESSJET_HOST`) when the check connects from that same address, as `pressjet healthcheck` does with `PRESSJET_HOST` set. A reverse proxy on the same machine also connects from the machine's own address, so it can take the reserved connections too. A probe from outside, such as a Kubernetes `httpGet` probe from the node, has no reserve. |
| `PRESSJET_MAX_CONNECTIONS_PER_ADDRESS` | `64` | Open connections at once from one client address; an IPv6 `/64` counts as one address. A connection beyond it is closed as soon as it is accepted, so one host cannot take every slot. The machine's own addresses (`127.0.0.1`, `::1`, `127.0.1.1`, and the address the server is bound to when a connection also comes from it) are not counted, so a reverse proxy in the same network namespace (the same pod, or the same host without container networking) is not limited. A proxy in another container or on another host connects from its own address: list it in `PRESSJET_PROXY_ADDRESSES`. Raise the cap when many clients reach the server through one address that is not a proxy you run (a NAT gateway), or set `0` to turn it off. |
| `PRESSJET_PROXY_ADDRESSES` | | Addresses and ranges, separated by commas (`10.0.0.0/8, 192.0.2.10`), whose connections are not counted against `PRESSJET_MAX_CONNECTIONS_PER_ADDRESS`: the reverse proxies, ingress controllers or load balancers that carry many clients' connections. They still count against `PRESSJET_MAX_CONNECTIONS`. On Kubernetes, list the pod and node ranges the ingress and Service traffic arrive from. The server warns at start about a range wider than an IPv4 `/8` or an IPv6 `/32`. |
| `PRESSJET_FIRST_BYTE_SECONDS` | `2` | Time a new connection may stay silent before the first byte of its request (1 to 120). After that byte, `PRESSJET_HEADER_TIMEOUT_MS` applies. |
| `PRESSJET_HEADER_TIMEOUT_MS` | `10000` | Time for request headers to arrive once the request has begun; also closes idle keep-alive connections. |
| `PRESSJET_WRITE_TIMEOUT_MS` | `30000` | Close a connection if a pending response write makes no progress for this long. |
| `PRESSJET_MIN_WRITE_BYTES_PER_SECOND` | `16384` | Slowest a client may take an answer, as an average since the answer started. Every 10 seconds after the first 10, the bytes sent so far must reach this rate times the time elapsed less 10 seconds, or the connection is closed. The burst that first fills the socket buffers (up to a few MiB) counts, so a client reading far below the rate is cut after minutes, not seconds. `0` turns the check off. |
| `PRESSJET_RESPONSE_WRITE_SECONDS` | `120` | With the minimum rate turned off, the longest an answer may take to reach its client. With it on, a client that keeps up the minimum rate may take longer, so a large document still reaches a slow link. |
| `PRESSJET_BODY_TIMEOUT_MS` | `10000` | Time for an admitted request's body to arrive. |
| `PRESSJET_TIMEOUT_MS` | `30000` | Deadline for rendering, including the wait in the queue. |

## Render limits and caching

| Variable | Default | Meaning |
| --- | --- | --- |
| `PRESSJET_MAX_REQUEST_BYTES` | 20 MiB | Largest incoming request body (1 KiB to 256 MiB; 413 `payload_too_large`). |
| `PRESSJET_MAX_RESPONSE_BYTES` | 64 MiB | Largest PDF or preview a job may produce. |
| `PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES` | 4 × `PRESSJET_MAX_RESPONSE_BYTES` | Bytes of rendered answers held for their clients at once, across all requests (from `PRESSJET_MAX_RESPONSE_BYTES` to just under 4 GiB). A finished answer that does not fit waits for room until its job's deadline, then gets `503 server_busy`; an answer that fits never waits behind a larger one. The count is approximate: an answer is charged in full even when the cache shares its bytes, and it is released once the last part is handed to the socket, which may still be sending it. |
| `PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES_PER_KEY` | with several keys, a quarter of the above and at least `PRESSJET_MAX_RESPONSE_BYTES`; with one key or `PRESSJET_AUTH=disabled`, all of it | The part of that budget one key may hold. A key whose next answer would exceed it gets `429 rate_limited` with `Retry-After`, so one key's slow clients cannot keep other keys' answers waiting. With a single key (`PRESSJET_API_KEY`, a key file listing one key, or no keys) there is no one to share with, so by default that key may use the whole budget. A value set here applies however many keys there are. |
| `PRESSJET_MAX_PAGES` | `200` | Pages per document (up to 2,000). |
| `PRESSJET_MAX_NODES` | `20000` | Nodes per document, with the copies its `columns` make. HTML may have 6 elements and comments and 16 000 bytes of styles per node. Raising it needs a proportionally larger `PRESSJET_WORKER_HEAP_MB`. |
| `PRESSJET_MAX_PIXELS` | 24,000,000 | Distinct image pixels per request, counted once per file digest (1 to 200,000,000; 422 `limit_exceeded`). |
| Fixed remote resource budget (no variable) | 8 MiB | Fetched bytes plus rewritten CSS URL bytes; separate from the uploaded request (413 `payload_too_large`). |
| Fixed remote resource size (no variable) | 2 MiB | Each download or registration (413 `payload_too_large`). |
| Fixed reference-renderer JSON envelope (no variable) | 4 MiB | Applies only to the optional reference renderer; the HTTP request limit can lower it (413 `payload_too_large`). |
| `PRESSJET_CACHE_BYTES` | 64 MiB | Result cache size; `0` disables it. Signed answers are never cached. |
| `PRESSJET_CACHE_TTL_MS` | `60000` | How long a cached result is kept. |
| `PRESSJET_FONTS_DIR` | | A folder of `.ttf` and `.otf` files (64 at most) installed for every document at startup, in the server, its workers and the CLI. `/v1/info` lists their families. Fonts whose license forbids embedding stop the start. |
| `PRESSJET_TEMPLATE_DIR` | | An operator-owned, read-only folder of up to 128 `<id>.template.json` files, 1 MiB each and 16 MiB in all, loaded at start for `POST /v1/templates/{id}/render` and `pressjet signing serve`, which requires it. It cannot be combined with `PRESSJET_AUTH=postgres`. See [Render a stored template](../self-hosting.md#render-a-stored-template). |
| `PRESSJET_HTML_SOCKET` | | Path of the Unix socket of the reference HTML service. Without it, requests that ask for the reference renderer get `501 html_not_configured`. |
| `PRESSJET_REDACTION_TIMEOUT_MS` | `30000` | Time budget of each `pressjet redact` step (100 to 600000). |
| `PRESSJET_REDACTION_HEAP_MB` | `1024` | Memory limit of the child process that runs each `pressjet redact` step (16 to 65536). |
| `PRESSJET_REDACTION_CPU_MS` | the time budget | Processor-time limit of that child process (100 to 600000), rounded up to whole seconds. |

## Durable jobs

| Variable | Default | Meaning |
| --- | --- | --- |
| `PRESSJET_JOBS_DATABASE_URL` | | PostgreSQL DSN on a Unix socket or loopback that turns on [durable jobs](../durable-jobs.md). Needs API keys. |
| `PRESSJET_ROLE` | `all` | What this process does with durable jobs: `all` serves requests and claims jobs; `api` serves requests, queues jobs and never claims one; `worker` claims jobs and answers only `/health` and `/metrics` (it needs `PRESSJET_JOBS_DATABASE_URL`). See [scaling](scaling.md). |
| `PRESSJET_JOBS_WEBHOOKS_FILE` | | Path of the JSON file that maps projects to their completion webhooks. |
| `PRESSJET_ARTIFACT_STORE` | `postgres` | Where succeeded jobs keep their PDFs: `postgres` (the table `pressjet_artifacts` in the jobs database), `file` (under `PRESSJET_ARTIFACT_DIR`) or `s3` (an S3-compatible bucket, from the `PRESSJET_S3_` variables). Changing it does not move PDFs already stored; they stay readable only from the store that holds them. |
| `PRESSJET_ARTIFACT_DIR` | | Directory of the `file` store, created at start when missing. Each PDF is `<project>/<yyyy>/<mm>/<job id>.pdf`, written under a temporary name and renamed, so a reader never sees part of one. Every replica needs the same directory. |
| `PRESSJET_ARTIFACT_RETENTION_DAYS` | `7` | Days a job's PDF is kept after it succeeds (0 to 36,500). A job's row stays at least 30 days after it finishes, and as long as its PDF, so `0` keeps both the PDF and its job for ever. Each job's expiry is fixed when it succeeds: a new value applies to jobs that succeed afterwards, not to those already stored. |
| `PRESSJET_ARTIFACT_REDIRECT` | `false` | With `true`, `GET /v1/jobs/{id}/pdf` with an API key answers `302` to a presigned URL of the `s3` store, valid for one hour, so the PDF goes from the bucket to the client directly. The URL is signed for `PRESSJET_S3_ENDPOINT`, which clients must therefore reach. A `job-pdf` ticket is still answered with the bytes, so a single-use ticket stays single-use and keeps its filename. Needs `PRESSJET_ARTIFACT_STORE=s3`. |
| `PRESSJET_S3_ENDPOINT` | | Base URL of the S3-compatible service, `http` or `https` with no path, such as `https://s3.eu-west-1.amazonaws.com` or `http://127.0.0.1:9000`. Required for `s3`. |
| `PRESSJET_S3_BUCKET` | | The bucket, which must exist. Required for `s3`. Objects use the job keys, `<project>/<yyyy>/<mm>/<job id>.pdf`. |
| `PRESSJET_S3_REGION` | `us-east-1` | The region requests are signed for. |
| `PRESSJET_S3_ACCESS_KEY_ID` | | The access key. Required for `s3`; it needs `s3:PutObject`, `s3:GetObject` and `s3:DeleteObject` on the bucket's objects and `s3:ListBucket` on the bucket. Without `s3:ListBucket`, AWS answers `403` instead of `404` for a missing key, and the server treats that as an error rather than as a PDF that is not there. |
| `PRESSJET_S3_SECRET_ACCESS_KEY_FILE` | | Path of a file holding the secret access key on one line, read once at start. Required for `s3`. The key is never taken from the environment (`PRESSJET_S3_SECRET_ACCESS_KEY` stops the start) and never logged. |
| `PRESSJET_S3_PATH_STYLE` | `true` | Address objects as `<endpoint>/<bucket>/<key>`, as MinIO and most self-hosted services expect. `false` puts the bucket in the host name, `<bucket>.<endpoint host>/<key>`. |

## Logs and metrics

| Variable | Default | Meaning |
| --- | --- | --- |
| `PRESSJET_ACCESS_LOG` | `true` | One JSON line per request on standard output. |
| `PRESSJET_LOG_FAILURES` | `false` | Also write each refusal's reason to standard error. |
| `PRESSJET_SERVER_TIMING` | `false` | `true` (or `1`) adds a `Server-Timing` header to fresh renders. Its queue duration shows how busy the server is to every key holder, so it is off unless you are measuring. |
| `PRESSJET_METRICS_TOKEN` | | Enables `GET /metrics` behind this bearer token (32+ characters). |

## Signing and verification

| Variable | Default | Meaning |
| --- | --- | --- |
| `PRESSJET_SIGNING_P12_BASE64` | | PKCS#12 certificate and key for `/v1/sign`, base64. |
| `PRESSJET_SIGNING_P12_PASSPHRASE` | | Its passphrase. |
| `PRESSJET_TSA_URL` | | RFC 3161 time-stamp authority for `/v1/sign` levels B-T, B-LT and B-LTA. The server contacts no other host for time-stamps. |
| `PRESSJET_TSA_AUTHORIZATION` | | `Authorization` header value for a commercial time-stamp authority. |
| `PRESSJET_REVOCATION_HOSTS` | | Comma-separated OCSP and CRL hosts allowed while embedding B-LT data; unset allows the hosts named by the server's own signing chain and its TSA's. |
| `PRESSJET_TRUST_ANCHORS` | | PEM file with trust anchors for the signer and TSA chains when completing B-LT or B-LTA, and for `/v1/validate-signatures` requests that bring none. |
| `PRESSJET_SIGNING_LOCATION` | | Location shown by PDF readers. |
| `PRESSJET_SIGNING_CONTACT` | | Contact shown by PDF readers. |
| `PRESSJET_VERIFICATION_KEY` | | Seed of the Ed25519 key that signs [verification codes](../verification.md), base64 (`pressjet keys verification` makes one). The server, its workers and the CLI sign with it; `/v1/info` lists the public half. |
| `PRESSJET_SIGNING_KEYS` | | The key ring for `/v1/signing/*`, as JSON text. Set this or the file variable, not both. See [Envelope signing keys](../self-hosting.md#envelope-signing-keys). |
| `PRESSJET_SIGNING_KEYS_FILE` | | Path of a file holding the key ring. |
| `PRESSJET_SIGNING_TRUSTED_PROXY_IP` | | Signing service only. The loopback IPv4 address the reverse proxy connects from; its `X-Real-IP` then counts as the client address for rate limits and receipts. Needs `PRESSJET_SIGNING_PROXY_SECRET`. See [signing API](../signing-api.md#acceptance-receipts-and-signed-evidence). |
| `PRESSJET_SIGNING_PROXY_SECRET` | | Signing service only. The secret that proxy sends as `X-Pressjet-Proxy-Secret`: at least 32 visible ASCII characters. See [signing API](../signing-api.md#acceptance-receipts-and-signed-evidence). |

## Signing service and Cloud

Read by `pressjet signing serve`, `pressjet signing worker` and `pressjet signing mail`. See
[Signing](../signing.md), [signing API](../signing-api.md) and [Cloud](../cloud.md).

| Variable | Default | Meaning |
| --- | --- | --- |
| `PRESSJET_SIGNING_DATABASE_URL` | | PostgreSQL connection string of the signing database. Required. |
| `PRESSJET_SIGNING_LINK_SECRET` | | 32 random bytes as base64url; signs the signing links. Required, and the same for every process of one deployment. |
| `PRESSJET_SIGNING_PROJECTS` | | JSON that maps API key IDs to a project and its templates. Required by `pressjet signing serve`. |
| `PRESSJET_SIGNING_ORIGIN` | | Origin of the signing page that invitations link to: HTTPS with `smtp`, a loopback HTTP origin with a port with `local`. |
| `PRESSJET_SIGNING_PANEL_ORIGIN` | `http://127.0.0.1:<port>` | Exact HTTPS (or loopback HTTP) origin of the signing panel. Public Cloud registration requires it. |
| `PRESSJET_SIGNING_DB_CONNECTIONS` | `12` | Database connections per process (4 to 128). |
| `PRESSJET_SIGNING_RUNTIME_THREADS` | `2` | Async runtime threads per process (1 to 32). |
| `PRESSJET_SIGNING_RATE_LIMIT_PER_MINUTE` | `600` | Requests a minute per client (1 to 1,000,000). |
| `PRESSJET_SIGNING_RATE_LIMIT_BURST` | a sixth of the above, rounded up | Burst of that limit (1 to 1,000,000). |
| `PRESSJET_SIGNING_EMAIL` | `off` for `serve`, `local` for `mail` | `off`, `local` or `smtp`. |
| `PRESSJET_SIGNING_SMTP_HOST` | | Relay host name. Required with `smtp`. |
| `PRESSJET_SIGNING_SMTP_PORT` | `587` with `starttls`, `465` with `implicit` | Relay port. Required with `local`, where the relay is on `127.0.0.1`. |
| `PRESSJET_SIGNING_SMTP_TLS` | `starttls` | `starttls` or `implicit`. |
| `PRESSJET_SIGNING_SMTP_USERNAME` | | Relay user name. Required with `smtp`. |
| `PRESSJET_SIGNING_SMTP_PASSWORD_FILE` | | Path of the file holding the relay password. Required with `smtp`. |
| `PRESSJET_SIGNING_SMTP_FROM` | | Sender mailbox. Required with `smtp`. |
| `PRESSJET_SIGNING_SMTP_CA_FILE` | | PEM trust certificate for a private relay. |
| `PRESSJET_SIGNING_WEBHOOKS_FILE` | | JSON file of webhook destinations per workspace. |
| `PRESSJET_SIGNING_OIDC_FILE` | | JSON file of OpenID Connect provider connections. |
| `PRESSJET_CLOUD_COMMAND_SLOTS` | `1` | Concurrent generation and batch jobs per API process (1 up to the smaller of `PRESSJET_WORKERS` and half of `PRESSJET_SIGNING_DB_CONNECTIONS`). |
| `PRESSJET_CLOUD_SEAL_LEVEL` | `B-B` | Signature level of sealed envelopes: `B-B`, `B-T`, `B-LT` or `B-LTA`. Above `B-B` needs `PRESSJET_TSA_URL`. |
| `PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL` | `B-B` | Level of the personal archive: `B-B`, `B-T`, `B-LT` or `B-LTA`. |
| `PRESSJET_CLOUD_EMAIL_ACCESS` | `off` | `off`, `signin` or `signup`; the last two need signing email delivery. |
| `PRESSJET_CLOUD_AUDIT_READERS` | | JSON map from an API key ID to a workspace ID. |
| `PRESSJET_CLOUD_PLANS_FILE` | | JSON file that assigns organizations to named plans. |
| `PRESSJET_CLOUD_USAGE_RATES_FILE` | | JSON file that maps organization IDs to the price of each sent document. |
| `PRESSJET_CLOUD_STRIPE_MODE` | `test` | `test` or `live`. |
| `PRESSJET_CLOUD_STRIPE_WEBHOOK_SECRET` | | Stripe signing secret (starts with `whsec_`) for the billing webhook. |
| `PRESSJET_CLOUD_STRIPE_KEY` | | Stripe key for Checkout. |
| `PRESSJET_CLOUD_STRIPE_PRICE_ID` | | Stripe price for Checkout. Required with `PRESSJET_CLOUD_STRIPE_KEY`. |
| `PRESSJET_CLOUD_STRIPE_RETURN_URL` | | HTTPS return URL of Checkout. Required with `PRESSJET_CLOUD_STRIPE_KEY`. |
| `PRESSJET_CLOUD_STRIPE_INVOICING_KEY` | | Restricted Stripe key (`rk_` or `sk_`, matching the mode) for usage invoices. |
| `PRESSJET_CLOUD_STRIPE_INVOICING_TEST_URL` | | Loopback origin that replaces the Stripe API in test mode; needs `PRESSJET_CLOUD_STRIPE_INVOICING_KEY`. For tests. |
| `PRESSJET_CLOUD_CSC_PROVIDERS_FILE` | | JSON file of the approved CSC remote-signing providers. |
| `PRESSJET_CLOUD_EIDEASY_IDENTITY_FILE` | | JSON file of the eID Easy identity settings. |
| `PRESSJET_CLOUD_EIDEASY_SIGNING_FILE` | | JSON file of the eID Easy signing settings and issuer certificates. |
| `PRESSJET_CLOUD_EIDEASY_WIDGET_URL` | | eID Easy widget URL for your client and method. |

`PRESSJET_ADMIN_TOKEN` is not read; setting it stops the start. Use `PRESSJET_ADMIN_TOKEN_FILE`.
