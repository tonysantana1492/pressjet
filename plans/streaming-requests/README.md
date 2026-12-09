# Streaming renders: memory that does not grow with the photos

Branch `perf/streaming-requests`, on top of `perf/image-memory` (#207).

## Goal

A render's private memory stays near constant as a document gains photos: about the size of
one photo plus the document without its photos, for any page count. Target for 500 pages with
one photo each (78 MiB request, 59 MiB PDF): under 30 MiB of anonymous memory across the HTTP
process and the worker, against 167 MiB after #207 and 500 MiB in Beta 12. Small documents
keep their speed and every server feature keeps working.

## Where the memory is after #207

| Phase | HTTP process | Worker |
| --- | --- | --- |
| Upload | whole request (78) | — |
| Hand-over | whole request (78) | JSON tree with base64 photos (78) |
| Render | — | decoded photos (59) |
| Write | — | decoded photos, shrinking, + PDF (59) |
| Answer | whole PDF (59) | whole PDF (59) |

Every row holds something proportional to the photos. The design removes each one.

## Design

1. **Spool large uploads to a file, not to memory.** A JSON or multipart body of at least
   1 MiB is written to an unlinked file in a private spool directory as it arrives (like nginx's
   client body buffer). The digests the server needs are computed on the way in: the pinned
   ticket's SHA-256, the idempotency hash and the result-cache key. Admission, queueing and the
   per-key lanes run after the upload, as today, so a slow client never holds a worker. Page
   cache is reclaimable; the private memory is a 64 KiB buffer.
   - `PRESSJET_SPOOL_DIR` (default the system temp dir) and `PRESSJET_SPOOL_BYTES` (threshold).
     Without a writable directory the server keeps today's in-memory path.
2. **The worker maps the spooled body.** The job frame names the spool file instead of carrying
   the bytes. The worker maps it read-only and parses with `from_slice` (no slow reader parsing).
3. **Photos stay where they arrived until they are written.** A custom deserializer builds the
   layout tree and, for an image `src` above a few KiB, records a reference to the base64 text in
   the mapping instead of copying it. Admission decodes only the first bytes to read the JPEG
   frame. Identical photos are found by a keyed hash of their text.
4. **The worker writes the PDF straight to its output.** The length of the finished PDF is
   known before the first byte (the splice already counts it), so the result frame's header goes
   first and every object follows. Each JPEG is decoded from base64 in 64 KiB chunks directly into
   the pipe. No output buffer, no decoded copy.
5. **The HTTP process streams the answer.** It forwards the worker's output to the client as it
   arrives, inside the existing response byte budget and write timeouts. Every refusal is known
   before the first byte. Streamed answers are not stored in the result cache.
6. **`store`, idempotency and tickets.** The worker reads top-level `store` and `metadata` while
   parsing and returns them with the result, so the server keeps the document as today without
   rewriting the body. Replays and cache hits are found from the digests once the upload ends,
   before a worker is taken.
7. **Multipart.** Image parts are spooled the same way, and the worker maps them.

## What stays proportional

- PNG photos: krilla decodes them and keeps the pixels deflated. Passing PNG data through as
  `FlateDecode` with PNG predictors is a separate change.
- The layout without its photos (text, tables), as today.
- Page cache for the spool file and the PDF while it is piped: reclaimable, reported apart from
  anonymous memory in the benchmark.

## Order of work, each step measured

1. Worker writes the PDF straight to its output (step 4), with the HTTP process streaming it (step 5).
2. Spooled uploads with digests on the way in, and the worker mapping them (steps 1, 2, 6).
3. Base64 photos referenced in the mapping and decoded only while written (step 3).
4. Multipart image parts spooled (step 7).
5. The benchmark reports anonymous memory and page cache separately. Tests for every feature
   that reads the body: tickets, `store`, idempotency, the cache, multipart, aborted uploads.

## Risks

- A spool directory is a new deployment requirement. Read-only root file systems need a volume
  or keep the in-memory path.
- Writing the answer as it is produced means a client that disconnects mid-download costs the
  worker's time, as it does now.
- Engine API: images get a source that is bytes in memory or base64 in a mapped buffer. The WASM
  and local SDK paths keep bytes in memory.

## Status (2026-12-09)

Steps 1–5 are done for JSON `/v1/generate` bodies: 500 pages with a photo each take 10.6 MiB of
private memory (page cache 137 MiB, reclaimable) and 609 ms of CPU. Left: multipart image parts
(step 7 of the design), PNG pass-through, and `store` with a spooled answer, which still reads the
mapped answer into the document store as before.
