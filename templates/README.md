# PressJet template catalog

Ready-to-use templates for the documents businesses send every day. Each folder is one template:
download `template.json` and `data.json`, render them with `pressjet template render`, store the
template on your server and send only the data, or open it in the visual builder. The catalog is
published at [pressjet.dev/docs/catalog](https://pressjet.dev/docs/catalog/).

| File | What it is |
| --- | --- |
| `template.json` | The v1 template: layout plus `field` and `each` bindings |
| `data.json` | Sample data with every image embedded, ready to render |
| `data.source.json` | The same data with `asset:<file>` in place of each image, easier to read and edit |
| `meta.json` | Title, category, page size, features and a description of each field |
| `sample.pdf`, `preview-*.png` | The template rendered with the sample data |

```sh
pressjet template render invoice-standard/template.json invoice-standard/data.json invoice.pdf
```

## Design rules

All templates share one neutral system, so any of them fits a brand by changing a logo and,
if wanted, one accent.

- **Color.** Grays, with red only where something needs attention: ink `#111111`, text `#262626`,
  secondary `#5c5c5c`, muted `#8c8c8c`, rule `#cfcfcf`, hairline `#e5e5e5`, panel `#f2f2f2` to
  `#f5f5f5`, panel dark `#ebebeb`. No black bands: headers and totals sit on a light gray panel.
  Red is rare: `#c8102e` for a priority service band, and an intensity scale `#7a0a1c`, `#c8102e`,
  `#e5606f`, `#f4b3bb` for one chart. Charts otherwise use
  `#111111`, `#5c5c5c`, `#9e9e9e` and `#cfcfcf`. Images are grayscale.
- **Type.** Helvetica for business documents, Archivo for reports and titles, Times-Roman for
  letters, contracts and certificates, Courier for receipts and codes. Body 9 to 10 pt, labels
  7 to 7.5 pt in capitals with `letterSpacing` 0.6 to 0.8, amounts with
  `fontVariantNumeric: "tabular-nums"`.
- **Tables.** A view with role `table`, a header row with role `row` and `fixed: true` so it repeats
  on every page, one row per record with `wrap: false`, cells with role `cell` or `headerCell`.
  Header: 7.5 pt capitals in `#5c5c5c` above a 1 pt `#111111` rule; rows: 6 pt vertical padding and
  a 0.5 pt `#e5e5e5` rule; numbers right-aligned.
- **Pages.** A fixed footer with `pageNumberText` on every multi-page document; `keepTogether` on
  blocks that must not split; generous margins (40 to 56 pt on A4 and Letter).
- **Data.** Applications supply display strings for dates, amounts and identifiers. Images are
  base64 PNG or JPEG in the data. Barcodes and charts bind to data fields.

## Build

`python3 templates/_tools/build.py --binary <pressjet>` regenerates `data.json`, checks every
template with no layout warnings, and renders `sample.pdf` and the previews (needs Poppler's
`pdftoppm`). `--check` only verifies, without rendering, and runs in CI.
`templates/_tools/make_assets.py` draws the sample assets in `_assets/`: simple geometric logo marks,
plain image placeholders where your photos go, and pen-stroke signatures.
