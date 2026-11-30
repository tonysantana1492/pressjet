# 01 · Establish a release baseline

A maintainer should be able to tell which lines, pages or resource costs changed in a candidate and reproduce the difference on the same machine.

1. Render the shipped invoice template and data, a long table with repeated headers, a lease, narrow and wide justified paragraphs in English and Spanish, and 25/50/100/200-page documents with explicit breaks. Add tiny fixtures for mixed Arabic/Hebrew/Latin text, soft hyphens and widow/orphan handling. Pin source, fonts, font licenses, page sizes, locale, tool versions and input digests. Record known failures separately.
2. Save expected page counts, words per line, line boxes in PDF points, reading order, links, embedded fonts and diagnostics. Rasterize both outputs with the same pinned tool at 144 dpi. Compare unchanged fixtures to the approved PressJet release. For HTML additionally record Chromium print output as a compatibility reference. Inspect visible differences together with the text measurements. Keep signed or timestamped output out of byte-equality tests.
3. Measure release and candidate on the same CPU allocation, memory cap, build mode, fonts, worker count and request mix. Alternate run order. Record elapsed p50/p95, process-tree CPU milliseconds per valid PDF, valid PDFs per second, peak process-tree memory or container peak memory, output bytes and error counts. Name the memory method. Count startup and warm requests separately. Measure the complete service path and the in-process SDK separately.
4. Start with five paired rounds, at least 100 warm requests per round and ten fresh starts per build. Save raw samples and the runner invocation. Include idle-to-first-request, one-client sequential and mixed concurrent cases. Reject samples with host contention and record the reason. Keep failed requests in the error counts.

## Release decision

- Every unchanged fixture must preserve page count, text content, line breaks, reading order and links. Flag geometry changes above 0.25 pt and every visible raster difference for review. Require a reviewed expected result for each intentional change before accepting new reference files.
- A new crash, invalid PDF, data crossover, missing glyph or dropped diagnostic blocks the affected change. Re-run existing CLI, HTTP, HTML and SDK entry points, including existing PDF/A-2b and PDF/UA-1 checks.
- Proposed investigation thresholds are a 5% increase in warm p50, p95 or CPU per PDF, a 5% drop in valid throughput, or a 10% increase in peak memory or cold-start time. Report smaller changes as well. Repeat a threshold crossing on a quiet runner. An unexplained repeatable regression blocks release. Overlapping noisy results are inconclusive.
- Attach fixture-level results, machine and build identifiers, raw timings and a short explanation of accepted changes. Keep the last passing artifact and fixtures so the maintainer can revert one change and rerun the same suite.

[Invoice inputs](../agents/examples/) · [Layout report](../layout-report.md)
