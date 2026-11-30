# 03 · Correct mixed-direction text and discretionary hyphens

A bilingual invoice must keep names, invoice numbers, currency and punctuation readable on the same line. A discretionary hyphen must appear when the line actually breaks at that point. Deliver the fixes separately so either can be reviewed or reverted on its own.

## Discretionary hyphens

1. Build cases with U+00AD at a chosen break, an unused break, the end of a line near the margin, and inside a styled span. Include the same word without the optional break.
2. Carry the chosen break through measurement and glyph painting. Include the visible hyphen advance when deciding if the line fits. A soft hyphen inside an unbroken word takes zero visible width. Keep automatic dictionary hyphenation a separate capability.
3. Check glyph visibility, line width, word positions, copy/paste behavior and pagination through native and HTML paths. Accept when the chosen break paints exactly one hyphen, all other optional breaks stay invisible, and the original word can be recovered by the documented extraction policy.

## Bidirectional paragraphs

1. Add human-reviewed expected lines for Arabic and Hebrew mixed with Latin identifiers, decimal amounts, parentheses, punctuation, isolates, styled spans and wrapped lines. Record component language, base direction and expected logical text separately from visible ordering.
2. Resolve paragraph direction and embedding levels using the Unicode bidirectional algorithm. Shape script and direction runs with the existing font pipeline, break by measured advances and reorder runs for each resulting line. Preserve source-cluster mappings through PDF painting and tagged-text generation.
3. Run relevant Unicode bidi test vectors, inspect Arabic joining across styled spans, extract logical text and inspect the raster beside the approved fixture. Have a fluent reader review the bilingual specimens before advertising support. Retain accurate diagnostics for unsupported cases.

**Release gate.** Both paths must preserve English and Spanish lines and widow/orphan pagination outside approved fixes. Capture narrow and wide justification, p95, CPU and peak memory using 01. If only one fix passes, ship that fix with its fixtures and keep the other tracked independently.

[Release baseline](01-release-baseline.md)
