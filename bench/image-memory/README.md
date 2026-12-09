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

What remains is the hand-over: the HTTP process holds the whole request while the worker reads
and parses it.

Files: `beta-12-2026-12-09.jsonl` (the released image, text and images), `branch-2026-12-09.jsonl`.
