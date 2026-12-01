# PressJet Beta 6 and Forme HTML 0.34.1

The published PressJet packages and Forme 0.34.1 ran on a shared development machine. The
[runner](../../competitors/forme/README.md) measures each scenario independently. Warm p50 times
below are sample medians in milliseconds. The native CLI timings include process startup and
output file writes.

| Fixture and runtime | PressJet p50 | Forme p50 |
| --- | ---: | ---: |
| 1-line invoice, native CLI | 26.33 | 20.59 |
| 500-line invoice, native CLI | 199.66 | 396.30 |
| 500-line invoice, Node/WASM | 70.58 | 309.69 |
| Contract, Node/WASM | 8.33 | 21.37 |
| 500-line invoice, Chrome | 77.00 | 336.30 |
| PDF/UA-2 report, Chrome | 57.70 | 59.70 |
| Anvil public template, Node/WASM | 62.58 | 31.08 |
| Sparksuite public template, Node/WASM | 113.92 | 72.05 |

For the 500-line invoice in Node/WASM, the median paired Forme/PressJet ratio was 4.17, with a
bootstrap interval of 3.80 to 4.97 over five rounds. The Chrome PDF/UA-2 paired interval covered
parity. Both outputs passed veraPDF. Each public-template comparison used three rounds. The Anvil
paired median favored Forme, and the Sparksuite paired median was near parity despite the pooled
medians above. These short runs establish reproduction cases for optimization.

The PressJet release omitted the SVG logo in the report. The visual check excluded that fixture
from the published-version speed comparison. The candidate at `c06e22e` passed the logo and
swatch checks on every page in Node and Chrome. In the short Chrome verification, the warm
sample median for the SVG report was 11.0 ms for PressJet and 14.2 ms for Forme over six samples
per engine. The candidate still trailed Forme on Anvil in the short Node verification.
[Candidate Chrome observations](candidate-chrome.jsonl) · [Candidate Node observations](candidate-node.jsonl)

At an offered 12 requests per second in the mixed Node lane, both engines returned 90 validated
PDFs. PressJet delivered a median of 11.78 PDFs/s across three runs and Forme delivered 5.27.
The Forme trials also had 1.23 s p95 client arrival lag, so these trials describe the behavior
on this shared host and do not establish a capacity limit.

Raw data: [native CLI](native-cli.jsonl), [Node/WASM](node-wasm.jsonl), [Chrome](chrome.jsonl),
[mixed Node load](mixed-node.jsonl) and [public templates](public-templates-node.jsonl).
