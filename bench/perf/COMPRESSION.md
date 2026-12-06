# PDF compression level (measured at 0be744b)

Deflate is 4–21 % of a render (`PROFILE-c05ade5.md`). This note records whether a cheaper
compression setting is worth its larger output. Result: keep krilla's default.

## What the engine can set

krilla 0.8.2 deflates every stream in `stream.rs` `deflate_encode` with a private
`const COMPRESSION_LEVEL: u8 = 6` through `flate2` (the zlib-rs backend in this build, see
`Cargo.lock`). It exposes no level. The only switch is `SerializeSettings::compress_content_streams`
(on by default), which covers page content, form XObjects, patterns, shading functions, Type 3
glyphs and CMaps. Fonts, images and ICC profiles are deflated at level 6 either way. krilla is a
published dependency, so a patched copy is not an option.

## Measured: content streams uncompressed

Rule (plan 02 Task 18): adopt a cheaper setting only if the corpus grows by at most 5 % and Gate A
`--require visual` and Gate B pass.

Output over the 32 fidelity fixtures of that commit (`bench/fidelity`, 34 today), which include `invoice-1/100/500/6600` and
`report-240` mirroring the perf cases):

| setting | total bytes | vs level 6 | perf-mirror fixtures |
|---|---|---|---|
| level 6 (default) | 1,479,586 | 1.00x | 509,243 |
| content streams uncompressed | 11,685,508 | 7.90x | 7,764,690 (15.25x) |

`report-240` grows 21x, `invoice-6600` 14x. The renders are visually identical (Gate A
`--require visual`: 0 differing pixels on all 32 at that commit), but the size rule fails by two orders of
magnitude, and the larger output also fails the perf gate on memory.

Perf gate (`run.sh`, CPU 2; instructions per render and `peak_anon_kib`):

| case | instructions, level 6 | uncompressed | ratio | peak_anon_kib, level 6 | uncompressed | ratio |
|---|---|---|---|---|---|---|
| invoice-30 | 12,025,600 | 11,210,828 | 0.932 | 8184 | 8228 | 1.005 |
| invoice-330 | 134,103,832 | 126,350,755 | 0.942 | 16832 | 16548 | 0.983 |
| invoice-1650 | 681,115,331 | 641,338,273 | 0.942 | 47656 | 53384 | 1.120 |
| invoice-6600 | 2,758,719,810 | 2,599,495,033 | 0.942 | 168296 | 190924 | 1.134 |
| report-12 | 16,491,022 | 14,154,587 | 0.858 | 7936 | 8292 | 1.045 |
| report-240 | 264,343,457 | 226,612,080 | 0.857 | 11932 | 21408 | 1.794 |
| html-invoice-1 | 5,470,850 | 5,015,192 | 0.917 | 7808 | 7708 | 0.987 |
| html-invoice-100 | 117,852,986 | 113,255,304 | 0.961 | 13100 | 13496 | 1.030 |
| html-invoice-500 | 600,799,221 | 578,994,536 | 0.964 | 35160 | 37840 | 1.076 |
| html-invoice-8000 | 9,716,251,504 | 9,363,604,802 | 0.964 | 452592 | 493384 | 1.090 |
| invoice-logo-png | 38,726,383 | 37,117,727 | 0.958 | 9552 | 9692 | 1.015 |

So content-stream deflate costs 4–14 % of the instructions of a render; turning it off is not
worth an output eight times larger.

## Estimated: other levels

krilla cannot be asked for another level, so these sizes come from re-encoding every Flate stream
of the level-6 corpus with CPython's zlib at each level (1,165,161 encoded bytes, 12,200,241 raw).
zlib-rs is derived from zlib-ng, whose levels do not use the same strategies as zlib's (zlib at
level 6 is already 0.4 % larger than zlib-rs at level 6 here), so these are indications only.

| zlib level | corpus bytes | vs file | zlib CPU vs level 6 |
|---|---|---|---|
| 1 | 1,853,873 | 1.253 | 0.44 |
| 2 | 1,735,369 | 1.173 | 0.44 |
| 3 | 1,672,989 | 1.131 | 0.49 |
| 4 | 1,653,989 | 1.118 | 0.69 |
| 5 | 1,533,946 | 1.037 | 0.78 |
| 6 | 1,485,590 | 1.004 | 1.00 |
| 7 | 1,479,894 | 1.000 | 1.20 |
| 8 | 1,459,356 | 0.986 | 2.23 |
| 9 | 1,456,354 | 0.984 | 3.13 |

Levels 1–4 cost 12–25 % more bytes. Level 5 is the only one inside the 5 % budget, and it would
save about a fifth of the deflate time, that is about 1–4 % of a render. If krilla ever exposes a
level, measure level 5 with `run.sh` and Gate A `--require visual`; until then nothing changes.
