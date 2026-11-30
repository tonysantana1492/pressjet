# 12 · Extend archival and accessibility output

Pick the next profile from a receiving system's written requirement. Preserve current PDF/A-2b and PDF/UA-1 behavior. Each new profile gets its own fixtures, validator evidence and release decision.

| Candidate | Pilot document | Evidence to collect |
| --- | --- | --- |
| PDF/A-3 | Invoice with the recipient's required structured attachment | Exact requested level, embedded file relationship, MIME type, metadata consistency, extraction of the identical attachment and recipient acceptance. |
| PDF/A-4f | Dossier with an associated source file | PDF version, metadata, file association, fonts, color handling and acceptance by the recipient's archive. |
| PDF/UA-2 | Multilingual report with headings, links, figures and a table | Logical structure and reading order, language changes, alternative text, table relationships, keyboard navigation and a human assistive-technology review. |

1. Select one profile and obtain the applicable normative text, validator support for that exact profile and a pilot document with publication rights. Pin the validator version and document any clauses requiring manual checks.
2. Map each requirement to the writer, schema or validation layer responsible. Define the explicit profile value, required input and actionable errors. Refuse unsupported combinations, including features introduced by other specs. Apply only changes required for the selected profile.
3. Create one passing fixture per feature and deliberately failing fixtures for missing metadata, unavailable glyphs or broken structure as applicable. Validate through native and HTML entry points wherever support is claimed. Save machine reports and a signed-off human checklist with the release evidence.
4. Run the existing profiles and default output through 01. Publish exact levels, validator versions, reader coverage and known limitations. A metadata flag alone cannot establish compliance.

**Release decision.** A named recipient accepts the pilot file. The independent validator reports success for the selected level and every mandatory human check has a recorded outcome. An outstanding requirement keeps that exact profile experimental. Deliver additional levels through separate changes.

[Release baseline](01-release-baseline.md) · [Text layout](03-text-layout.md)
