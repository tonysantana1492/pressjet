# Local document workspace pilots

## Protect and sign

The signature pilot uses PressJet to create an AES-256 password-protected PDF and adds a
PAdES baseline signature as an incremental revision. It verifies the copy with the opening
password and supplied trust roots before publishing it. Use separate owner and opening
passwords and a PKCS#12 signing identity.

```sh
python3 -m venv .venv-document-workspace
.venv-document-workspace/bin/pip install -r tools/document-workspace/requirements-signatures.txt
.venv-document-workspace/bin/python tools/document-workspace/protected_pdf.py protect \
  source.pdf protected.pdf --identity signer.p12 --trust roots.pem --allow print
```

The script prompts on the terminal. For automation use `--owner-password-file`,
`--opening-password-file` and `--identity-password-file` with private files. Both the new
PDF and any HTML report use new paths. The `--allow` option is repeatable. The reader
enforces permissions for the opening password. The owner password has full access.
Share the opening password separately from the PDF.

The pilot handles unsigned PDFs up to 8 MiB. PressJet performs encryption before signing.
The incremental writer preserves every encrypted source byte and keeps the same encryption
settings. The pilot signs at baseline level and uses offline certificate validation against
the supplied roots. It does not fetch revocation data. The normal signing endpoints retain
their documented input requirements.

## Review signatures

```sh
.venv-document-workspace/bin/python tools/document-workspace/protected_pdf.py review \
  protected.pdf --trust roots.pem --report-html review.html
```

Review accepts an encrypted or unencrypted PDF up to 16 MiB and prints a JSON report for its
exact digest. The optional HTML report shows byte integrity, certificate trust, signature
coverage and changes after signing separately. Keep reports with their original PDFs.
The rendered HTML is self-contained and can be opened locally.

Exit 0 means all signatures passed and at least one exists. Exit 1 indicates an
unsigned, indeterminate, or failing result, or an operational error. For an independent
reader check, run Poppler's `pdfinfo` to inspect encryption and permissions and `pdfsig` to
verify the signed revision. Use a disposable fixture when supplying a password to a
reader via command-line arguments.

### Recorded pilot

With a three-page reference PDF, the encrypted revision occupied 7,465 bytes and the
protected signed copy was about 16,237 bytes. The opening password preserved print permission
and restricted copying and editing. pyHanko verified certificate trust and full-file
coverage with the test root. Poppler reopened the same encrypted copy and independently
verified the signed byte ranges. A wrong opening password failed and changing a signed
header byte invalidated the signature.

[Incremental-writer API](https://docs.pyhanko.eu/en/v0.37.0/api-docs/pyhanko.pdf_utils.html#pyhanko.pdf_utils.incremental_writer.IncrementalPdfFileWriter.encrypt)
