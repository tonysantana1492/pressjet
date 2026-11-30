# 11 · Certify a document and communicate allowed edits

An issuing team needs a recipient's PDF reader to identify the issuer and indicate whether a later edit was allowed. Extend the existing signing path behind an explicit opt-in.

1. Obtain the recipient's validation workflow and define the first supported policy as a final document with no subsequent edits allowed. Use a dedicated test certificate and public trust anchor for the fixtures. Keep certificate trust, signature integrity and allowed-edit status distinct in the result.
2. Reuse key loading and signing infrastructure. Add a certification option to signing with an explicit edit policy. Create the signature and catalog references required for a certification signature and its document modification permissions. Refuse conflicting existing signatures or policies in the initial slice. Preserve ordinary approval signing.
3. Produce an original, a certified copy, a tampered copy and a copy with an incremental page edit. Read each with an independent validator and the recipient's viewer. Document how the test trust anchor affects the displayed result.
4. Consider policies allowing field filling and later approval signatures after the field workflow passes 09. Treat trusted timestamping and long-term validation as separate milestones with their own key, clock and availability requirements.

**Acceptance.** The clean copy validates against the configured trust anchor. Tampering and disallowed incremental edits are detected under the supported policy. An unknown issuer yields a distinct trust result. Confirm that keys and input bytes stay out of logs. Publish the supported policy and tested reader versions. Keep certification in preview until the recipient can reproduce the validation.

[Fillable fields](09-pdf-fields.md) · [Release baseline](01-release-baseline.md)
