# Troubleshoot a render or deployment

Symptoms and fixes for renders that fail, look different than expected or run slowly, and for deployments that refuse requests.

Keep the request ID, renderer version, input type, and a synthetic example small enough to reproduce. The API and the layout report answer different questions.

## The API returns an error

| What you see | What to check |
| --- | --- |
| The app cannot connect | Run [the health check](../quickstart.md#1-start-the-api). Check the listening port, container logs, and network path. |
| Authentication fails | Check the Bearer header, key permissions, and the allowed origin for a publishable key. [API keys](../self-hosting.md#api-keys) |
| `429 rate_limited` | Check the key's rate and concurrency limits. |
| `503 server_busy` | Apply backoff and respect `Retry-After`. Check the worker pool and queue for sustained load. [Sizing](../self-hosting.md#sizing-and-scaling) |
| A request is rejected | Read the problem document's `code` and `detail`, then consult [error codes](../errors.md). |

## The PDF is wrong

Run `pressjet check input.html` locally or [send the request to `/v1/check`](../api/check.md). For a missing logo, compare its `src` with the attachment name. For missing text, check the font and its glyph coverage. For extra pages, inspect page size, margins, minimum block size, and forced breaks. [Fonts and images](resources.md) · [Pagination](pagination.md)

## The deployment is slow

Measure a representative request and preserve the request ID. Set `PRESSJET_SERVER_TIMING=1` first, then use `Server-Timing` to separate time waiting for a worker from rendering. Check `x-pressjet-served` to distinguish a fresh render from a cache hit or shared work. [Configuration and timing headers](../self-hosting.md#configuration)
