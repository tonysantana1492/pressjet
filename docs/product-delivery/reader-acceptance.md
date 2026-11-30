# Reader and recipient acceptance

Use the release candidate to generate synthetic fixtures, with the Python reader packages
listed in the PDF interoperability CI job and OpenSSL and Poppler available on PATH.

```sh
python3 scripts/check-pdf-readers.py target/release/pressjet --artifacts /tmp/pressjet-recipient-fixtures
python3 bench/pdf-profiles/check-native.py target/release/pressjet --check-readers \
  --artifacts /tmp/pressjet-recipient-fixtures
```

The output folder contains public test material. The root certificate is a temporary fixture
trust anchor. Use it only in a dedicated test profile. Regenerate the fixture if the certificate
has expired.

| Fixture | Expected verification |
| --- | --- |
| `fields.pdf` | The account name is required, the checkbox is off and the reference is read-only. |
| `edited.pdf`, `edited-pdfium.pdf` | The account name and selected checkbox survive saving in one reader and reopening in the other. |
| `certified.pdf` | The byte range and certification policy validate. The certificate chain is trusted when using the fixture root. |
| `changed-bytes.pdf` | Signature integrity fails. |
| `appended-page.pdf` | Cryptographic integrity of the original revision passes and the certification policy rejects the appended page. |
| `ua2-native.pdf` | Bookmarks with identical titles go to separate pages and internal links jump in both directions. |
| `ua2-html.pdf` | The external link, headings, list and table can be reached in the expected reading order. |

The automated check edits and saves the form in MuPDF and PDFium, then reopens the result
in both readers to verify field values, labels and flags. PDFium also checks the rendered changes. Poppler checks signature integrity and pyHanko checks
both trust and the certification policy. Final recipient acceptance uses the receiving site's
actual document intake, reader, signing trust and assistive technology settings.
[Poppler tools](https://poppler.freedesktop.org/) · [pyHanko validation](https://docs.pyhanko.eu/en/latest/lib-guide/validation/)
