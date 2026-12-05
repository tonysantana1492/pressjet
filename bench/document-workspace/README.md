# Document workspace baseline

Run from the repository root after building the website runtime with
[scripts/build-site-runtime.sh](../../scripts/build-site-runtime.sh). Use the WASM build from the
revision under review.

```sh
node tools/site/measure-workspace.mjs --fixture-dir workspace-fixtures > workspace-metrics.json
```

The report records the Node version, WASM and font digests, source and output digests, byte
counts, render and single-page inspection times, and the Node process peak resident memory.
The module compiles once and the sample measures both a fresh reactor and a reused renderer.
Peak memory is cumulative for the process. Run the command again in a new process for another
sample.

| Entry | Expected outcome |
| --- | --- |
| Invoice with a total wider than its A5 page | Inspect page 1 and find `outside_page`. At 300 points the same total fits and the finding disappears. Changing inspection scope does not change the generated PDF. |
| Service agreement with 0, 19 or 199 annexes | 1, 20 or 200 pages. Every annex starts on its own page. A one-page inspection yields the same PDF as inspection of every page. |
| Intake form with one named field | One page with an AcroForm. Use a test copy rotated 90 degrees to check field appearance and displayed coordinates. The [form reader harness](../../scripts/check-pdf-readers.py) also exercises named fields and their appearance in two readers. |

To prepare the rotated reader fixture from the baseline, use PyMuPDF to open
`workspace-fixtures/intake-form.pdf`, set page 1 rotation to 90, and save it as a test copy.
The expected page rotation, field name and widget value are `90`, `applicant` and `Ada`.
Use the [document processing inspector](../../tools/document-workspace/processing.md) to record
the rotated page and its form value, and render it with Poppler for a visual check. Measure guided signing separately against an agreement plus a rotated
annex using the [signing harness](../../scripts/check-native-signing.py), which tracks the
revision and digest accepted by each participant.

## Browser sample

On a Core i7-1265U Linux host with Chrome 157.0.8103.38, a local site checked the first visible
page and a jump from page 3 to the last page using a generated contract. The desktop viewport
was 1280 px wide and the narrow viewport was 390 px. Each size used a first render and a repeat
in the same context. Browser launch was outside the timer.

| Pages | Desktop first visible page | Narrow viewport first visible page | Desktop jump | Narrow viewport jump |
| --- | --- | --- | --- | --- |
| 1 | 219–332 ms | 223–317 ms | | |
| 20 | 215–224 ms | 213–214 ms | 118–148 ms | 93–120 ms |
| 200 | 353–361 ms | 222–241 ms | 113–115 ms | 108–117 ms |

Browser timings include UI automation and the loopback server. Use several runs for a
performance comparison. For an observational pilot, record whether the participant corrects
the total, finds the relevant annex and locates the rotated field without assistance. Record
time to locate the first issue and edits to the wrong element. Use desktop keyboard, pointer
and touch separately.
