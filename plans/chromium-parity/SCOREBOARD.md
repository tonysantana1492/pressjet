# Chromium parity scoreboard

Each HTML fixture against its Chromium 156 reference, from `bench/fidelity/chromium.py score`.
`pages` is ours / Chromium's, `text` whether `pdftotext` matches, `tolerant` the share of
pixels that differ after the tolerant blend (lower is closer). Each phase adds a column.

| Fixture | Phase | main 2026-12-09 (6808af8) | phase 1 2026-12-10 (a3222e9) | phase 2 2026-12-10 (1a83265) | phase 3 2026-12-11 (de25457) | phase 4 2026-12-16 (266828e) | margins and pixels 2026-12-17 (da69296) | rare cases 2026-12-17 (7b6a539) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `notice` | — | 2/2 · same · 3.8903% | 2/2 · same · 3.1539% | 2/2 · same · 3.1539% | 2/2 · same · 3.1539% | 2/2 · same · 3.1539% | 2/2 · same · 2.3167% | 2/2 · same · 2.3167% |
| `addendum` | — | 4/4 · same · 7.7715% | 4/4 · same · 6.9346% | 4/4 · same · 6.9346% | 4/4 · same · 6.9346% | 4/4 · same · 6.9346% | 4/4 · same · 3.5556% | 4/4 · same · 3.5556% |
| `lease10` | — | 10/10 · same · 8.0878% | 10/10 · same · 7.3676% | 10/10 · same · 7.3676% | 10/10 · same · 7.3676% | 10/10 · same · 7.3676% | 10/10 · same · 3.4454% | 10/10 · same · 3.4454% |
| `lease20` | — | 20/20 · same · 9.5320% | 20/20 · same · 8.6892% | 20/20 · same · 8.6892% | 20/20 · same · 8.6892% | 20/20 · same · 8.6892% | 20/20 · same · 3.9322% | 20/20 · same · 3.9322% |
| `lease50` | — | 47/47 · same · 10.3530% | 47/47 · same · 9.4407% | 47/47 · same · 9.4407% | 47/47 · same · 9.4407% | 47/47 · same · 9.4407% | 47/47 · same · 4.1866% | 47/47 · same · 4.1866% |
| `table-80-rows` | — | 3/3 · differs · 2.9892% | 3/3 · same · 0.8399% | 3/3 · same · 0.8399% | 3/3 · same · 0.8399% | 3/3 · same · 0.8399% | 3/3 · same · 0.8399% | 3/3 · same · 0.8399% |
| `site-html` | — | 1/1 · same · 3.7116% | 1/1 · same · 1.8847% | 1/1 · same · 1.8847% | 1/1 · same · 1.8847% | 1/1 · same · 1.8847% | 1/1 · same · 1.2116% | 1/1 · same · 1.2116% |
| `statement` | — | 2/2 · differs · 5.9547% | 2/2 · differs · 5.5508% | 2/2 · differs · 5.5508% | 2/2 · differs · 5.5508% | 2/2 · differs · 5.5508% | 2/2 · differs · 5.2342% | 2/2 · differs · 5.2342% |
| `intake` | — | 1/1 · differs · 3.1734% | 1/1 · differs · 3.1992% | 1/1 · differs · 3.1992% | 1/1 · differs · 3.1992% | 1/1 · differs · 3.1992% | 1/1 · differs · 2.9778% | 1/1 · differs · 2.4730% |
| `simple-invoice` | — | 1/1 · same · 1.0607% | 1/1 · same · 1.0934% | 1/1 · same · 1.0934% | 1/1 · same · 1.0934% | 1/1 · same · 1.0934% | 1/1 · same · 0.7135% | 1/1 · same · 0.2499% |
| `table-auto-widths` | — | 1/1 · same · 3.7539% | 1/1 · same · 3.2900% | 1/1 · same · 3.2900% | 1/1 · same · 3.2900% | 1/1 · same · 3.2900% | 1/1 · same · 1.8734% | 1/1 · same · 1.8734% |
| `table-rowspan` | — | 1/1 · differs · 3.7430% | 1/1 · differs · 4.0723% | 1/1 · differs · 4.0723% | 1/1 · differs · 4.0723% | 1/1 · differs · 3.9433% | 1/1 · differs · 0.9257% | 1/1 · differs · 0.9257% |
| `table-page-break` | — | 3/3 · differs · 11.2057% | 3/3 · same · 7.8001% | 3/3 · same · 7.8001% | 3/3 · same · 7.8001% | 3/3 · same · 7.8001% | 3/3 · same · 4.2265% | 3/3 · same · 4.2265% |
| `mixed-font-baseline` | — | 1/1 · same · 1.8936% | 1/1 · same · 1.9053% | 1/1 · same · 1.9053% | 1/1 · same · 1.9053% | 1/1 · same · 1.9053% | 1/1 · same · 1.6454% | 1/1 · same · 1.6454% |
| `inline-image` | — | 1/1 · same · 4.3077% | 1/1 · same · 4.9623% | 1/1 · same · 4.9623% | 1/1 · same · 4.9623% | 1/1 · same · 4.9623% | 1/1 · same · 2.8016% | 1/1 · same · 2.8016% |
| `inline-svg` | — | 1/1 · same · 1.4607% | 1/1 · same · 1.4691% | 1/1 · same · 1.4691% | 1/1 · same · 1.4691% | 1/1 · same · 1.4691% | 1/1 · same · 0.3966% | 1/1 · same · 0.3966% |
| `floats` | — | 1/1 · differs · 7.7171% | 1/1 · differs · 7.7178% | 1/1 · differs · 7.7178% | 1/1 · same · 2.3390% | 1/1 · same · 2.3390% | 1/1 · same · 1.2330% | 1/1 · same · 1.2330% |
| `margin-boxes` | — | 3/3 · differs · 0.7150% | 3/3 · differs · 0.7382% | 3/3 · differs · 0.7382% | 3/3 · differs · 0.7382% | 3/3 · differs · 0.7382% | 3/3 · differs · 0.6750% | 3/3 · differs · 0.6750% |
| `lists-nested` | — | 1/1 · differs · 3.3578% | 1/1 · differs · 3.3630% | 1/1 · differs · 3.3630% | 1/1 · differs · 3.3630% | 1/1 · differs · 3.3630% | 1/1 · differs · 0.9590% | 1/1 · differs · 0.9590% |
| `justify-hyphenate` | — | 1/1 · differs · 4.1235% | 1/1 · differs · 4.0660% | 1/1 · differs · 4.0660% | 1/1 · differs · 2.4715% | 1/1 · differs · 2.4715% | 1/1 · differs · 1.4447% | 1/1 · differs · 1.4447% |
| `rtl-arabic-hebrew` | — | 1/1 · differs · 2.8439% | 1/1 · differs · 2.8484% | 1/1 · differs · 2.8484% | 1/1 · differs · 2.8484% | 1/1 · differs · 2.8484% | 1/1 · differs · 2.6197% | 1/1 · differs · 2.6197% |
| `borders-radius-backgrounds` | — | 1/1 · differs · 2.3350% | 1/1 · differs · 2.3994% | 1/1 · differs · 2.3994% | 1/1 · differs · 2.3994% | 1/1 · differs · 2.3994% | 1/1 · differs · 1.8786% | 1/1 · differs · 1.8786% |
| `gradient-card` | — | 1/1 · same · 0.4183% | 1/1 · same · 0.2947% | 1/1 · same · 0.2947% | 1/1 · same · 0.2947% | 1/1 · same · 0.2947% | 1/1 · same · 0.3557% | 1/1 · same · 0.3557% |
| `shadow-card` | — | 1/1 · same · 2.6909% | 1/1 · same · 2.7442% | 1/1 · same · 2.7442% | 1/1 · same · 2.7442% | 1/1 · same · 2.7442% | 1/1 · same · 0.2084% | 1/1 · same · 0.2084% |
| `line-height-normal` | 1 | 6/6 · same · 5.2824% | 6/6 · same · 4.8686% | 6/6 · same · 4.8686% | 6/6 · same · 4.8686% | 6/6 · same · 4.8686% | 6/6 · same · 2.3564% | 6/6 · same · 2.3564% |
| `table-quirks-font` | 1 | 1/1 · differs · 5.5124% | 1/1 · same · 1.5444% | 1/1 · same · 1.5444% | 1/1 · same · 1.5444% | 1/1 · same · 1.5444% | 1/1 · same · 2.4068% | 1/1 · same · 2.4068% |
| `table-auto-min-max` | 1 | 1/1 · same · 8.1556% | 1/1 · differs · 7.5730% | 1/1 · differs · 7.5730% | 1/1 · differs · 7.5730% | 1/1 · differs · 7.5730% | 1/1 · differs · 6.0115% | 1/1 · differs · 6.0115% |
| `table-long-cells` | 1 | 3/3 · differs · 9.7119% | 3/3 · same · 7.8343% | 3/3 · same · 7.8343% | 3/3 · same · 7.8343% | 3/3 · same · 7.8343% | 3/3 · differs · 6.0765% | 3/3 · differs · 6.0765% |
| `break-hyphen-digit` | 1 | 1/1 · differs · 3.9264% | 1/1 · same · 3.3820% | 1/1 · same · 3.3820% | 1/1 · same · 3.3820% | 1/1 · same · 3.3820% | 1/1 · same · 3.4088% | 1/1 · same · 3.4088% |
| `grid-tracks` | 2 | 1/1 · differs · 1.8189% | 1/1 · differs · 1.6933% | 1/1 · same · 1.2133% | 1/1 · same · 1.2133% | 1/1 · same · 1.2133% | 1/1 · same · 1.1642% | 1/1 · same · 1.1642% |
| `grid-areas` | 2 | 1/1 · differs · 12.6323% | 1/1 · differs · 12.6160% | 1/1 · same · 1.1111% | 1/1 · same · 1.1111% | 1/1 · same · 1.1111% | 1/1 · same · 0.3377% | 1/1 · same · 0.3377% |
| `grid-page-break` | 2 | 2/2 · same · 11.7068% | 2/2 · same · 11.8228% | 2/2 · same · 11.8214% | 2/2 · same · 11.8214% | 2/2 · same · 11.8214% | 2/2 · same · 2.5488% | 2/2 · same · 2.5488% |
| `float-wrap` | 3 | 1/1 · differs · 9.2781% | 1/1 · differs · 9.2704% | 1/1 · differs · 9.2704% | 1/1 · same · 3.6585% | 1/1 · same · 3.6585% | 1/1 · same · 1.2087% | 1/1 · same · 1.2087% |
| `float-clear` | 3 | 1/1 · differs · 12.9909% | 1/1 · differs · 12.9861% | 1/1 · differs · 12.9861% | 1/1 · differs · 1.9308% | 1/1 · differs · 1.9308% | 1/1 · differs · 0.8618% | 1/1 · differs · 0.8618% |
| `multicol-balance` | 4 | 1/1 · differs · 11.2095% | 1/1 · differs · 11.1567% | 1/1 · differs · 11.1567% | 1/1 · differs · 11.1567% | 1/1 · differs · 8.8234% | 1/1 · same · 3.0088% | 1/1 · same · 3.0088% |
| `multicol-page-break` | 4 | 4/3 · differs · 19.2129% | 4/3 · differs · 19.1775% | 4/3 · differs · 19.1775% | 4/3 · differs · 19.1775% | 3/3 · same · 18.0555% | 3/3 · same · 4.8779% | 3/3 · same · 4.8779% |

No fixture is refused on `main`: all twelve new ones render (with today's emulation).
