# Memory of documents with many photos

How much memory one render takes as a document grows from 1 to 500 pages, each page with a
heading, a paragraph and, in the image runs, its own 640×480 JPEG (about 110 KiB). The figure
is the peak of the container's cgroup v2 memory, sampled every 5 ms: the HTTP process and the
worker together, idle memory included. One CPU, a fresh container per size, one warm-up and
three measured renders; the middle peak is reported. `image_memory.py` holds the method.

| Pages with a photo | PDF | Beta 12 | This branch | Peak ÷ PDF |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 0.12 MiB | 6.3 MiB | 6.0 MiB | — |
| 50 | 5.8 MiB | 56.0 MiB | 21.5 MiB | 3.7× |
| 100 | 11.7 MiB | 103.4 MiB | 37.3 MiB | 3.2× |
| 200 | 23.5 MiB | 195.0 MiB | 69.6 MiB | 3.0× |
| 500 | 58.8 MiB | 499.9 MiB | 167.3 MiB | 2.8× |

Text-only documents were unchanged: 500 pages peak at about 9–11 MiB in both.

Where the memory went in Beta 12, for 500 photos (a 78 MiB request): the HTTP process held the
request and then the PDF; the worker held its own copy of the request, the parsed JSON with
every photo as base64, every photo decoded, krilla's serialized copy of each photo and the
finished PDF. This branch releases the request in each process once it has been handed on,
decodes the photos one by one and drops their text, writes each JPEG into the finished PDF
itself instead of through krilla, and returns large blocks to the system as they are freed.

## Streaming renders, December 9 (historical)

From `perf/streaming-requests` on, a `/v1/generate` body of 1 MiB or more is written to a file as
it arrives, the worker maps it and leaves each base64 photo in it until the photo is written into
the PDF, the worker writes the PDF straight to the HTTP process, and the HTTP process keeps the
answer in a file. The container's total then mixes two kinds of memory, so `private_memory.py`
reports them apart: private (anonymous) memory, which the processes own, and page cache, which
holds the request and the answer and which the kernel reclaims under pressure.

| Pages with a photo | PDF | Private memory | Page cache | Total | CPU |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 0.12 MiB | 4.0 MiB | 0.0 MiB | 6.2 MiB | — |
| 50 | 5.8 MiB | 4.7 MiB | 12.8 MiB | 19.6 MiB | — |
| 100 | 11.7 MiB | 5.5 MiB | 25.0 MiB | 32.6 MiB | — |
| 200 | 23.5 MiB | 6.5 MiB | 52.4 MiB | 62.2 MiB | — |
| 500 | 58.8 MiB | 10.6 MiB | 137.0 MiB | 153.1 MiB | 609 ms |

For comparison, Beta 12's 500 photos were about 500 MiB of private memory and 1,560 ms of CPU,
and the first branch's 164 MiB and 1,210 ms. Text-only documents are unchanged (500 pages: about
10 MiB, 90 ms of CPU). Wall-clock times on the measuring machine varied with other load, so CPU
time is the figure to compare.

Files: `beta-12-2026-12-09.jsonl` (the released image, text and images),
`branch-2026-12-09.jsonl` (the first branch), `streaming-2026-12-09.jsonl` (this one: private
memory by size, text-only runs, and the 500-photo run with CPU).


## PressJet 0.2.1, December 20

The Linux glibc binary ran in adaptive mode with one worker. The private memory
driver samples every 3 ms and selects the middle of three runs by anonymous memory.
The last column comes from a separate CPU test. Individual component peaks may
occur at different times.

| Photos | PDF MiB | Anonymous MiB | File cache MiB | Total MiB | CPU ms |
|---:|---:|---:|---:|---:|---:|
| 1 | 0.12 | 3.3 | 0.0 | 5.2 | 3.5 |
| 50 | 5.82 | 4.0 | 12.8 | 18.8 | 69.7 |
| 100 | 11.69 | 4.5 | 24.4 | 31.7 | 139.2 |
| 200 | 23.47 | 5.9 | 54.4 | 63.9 | 238.8 |
| 500 | 58.79 | 9.9 | 135.0 | 151.6 | 565.8 |

[Private memory](../results/adaptive-0.2.1/private-selective.jsonl) · [CPU and total memory, text and photos](../results/adaptive-0.2.1/photos-selective.jsonl)
