# Chromium parity scoreboard

Each HTML fixture against its Chromium 156 reference, from `bench/fidelity/chromium.py score`.
`pages` is ours / Chromium's, `text` whether `pdftotext` matches, `tolerant` the share of
pixels that differ after the tolerant blend (lower is closer). Each phase adds a column.

| Fixture | Phase | main 2026-12-09 (6808af8) |
| --- | --- | --- |
| `notice` | — | 2/2 · same · 3.8903% |
| `addendum` | — | 4/4 · same · 7.7715% |
| `lease10` | — | 10/10 · same · 8.0878% |
| `lease20` | — | 20/20 · same · 9.5320% |
| `lease50` | — | 47/47 · same · 10.3530% |
| `table-80-rows` | — | 3/3 · differs · 2.9892% |
| `site-html` | — | 1/1 · same · 3.7116% |
| `statement` | — | 2/2 · differs · 5.9547% |
| `intake` | — | 1/1 · differs · 3.1734% |
| `simple-invoice` | — | 1/1 · same · 1.0607% |
| `table-auto-widths` | — | 1/1 · same · 3.7539% |
| `table-rowspan` | — | 1/1 · differs · 3.7430% |
| `table-page-break` | — | 3/3 · differs · 11.2057% |
| `mixed-font-baseline` | — | 1/1 · same · 1.8936% |
| `inline-image` | — | 1/1 · same · 4.3077% |
| `inline-svg` | — | 1/1 · same · 1.4607% |
| `floats` | — | 1/1 · differs · 7.7171% |
| `margin-boxes` | — | 3/3 · differs · 0.7150% |
| `lists-nested` | — | 1/1 · differs · 3.3578% |
| `justify-hyphenate` | — | 1/1 · differs · 4.1235% |
| `rtl-arabic-hebrew` | — | 1/1 · differs · 2.8439% |
| `borders-radius-backgrounds` | — | 1/1 · differs · 2.3350% |
| `gradient-card` | — | 1/1 · same · 0.4183% |
| `shadow-card` | — | 1/1 · same · 2.6909% |
| `line-height-normal` | 1 | 6/6 · same · 5.2824% |
| `table-quirks-font` | 1 | 1/1 · differs · 5.5124% |
| `table-auto-min-max` | 1 | 1/1 · same · 8.1556% |
| `table-long-cells` | 1 | 3/3 · differs · 9.7119% |
| `break-hyphen-digit` | 1 | 1/1 · differs · 3.9264% |
| `grid-tracks` | 2 | 1/1 · differs · 1.8189% |
| `grid-areas` | 2 | 1/1 · differs · 12.6323% |
| `grid-page-break` | 2 | 2/2 · same · 11.7068% |
| `float-wrap` | 3 | 1/1 · differs · 9.2781% |
| `float-clear` | 3 | 1/1 · differs · 12.9909% |
| `multicol-balance` | 4 | 1/1 · differs · 11.2095% |
| `multicol-page-break` | 4 | 4/3 · differs · 19.2129% |

No fixture is refused on `main`: all twelve new ones render (with today's emulation).
