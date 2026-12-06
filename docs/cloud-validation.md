# PressJet Cloud deployment validation and evidence

A record to fill in for each PressJet Cloud environment and release when your organization must qualify and validate its signing system, for example under 21 CFR Part 11 or a SOC 2 audit.

Copy this record for each environment and release under review. Choose the applications, agreement
types and workspaces in scope. Use synthetic agreements for qualification runs. Store resulting
records in the access-controlled location agreed with the system owner.

| Record | Value to capture |
| --- | --- |
| Scope | Environments, organizations, agreement types and exclusions |
| Build | Release tag, commit and digest of server and worker binaries |
| Configuration | Database version, backup policy, identity and email providers, TSA, certificate trust bundle and integration key scopes |
| Test execution | Tester, date, scenario, expected result, observed result, evidence link and deviation ID |
| Approval | System owner, quality or security reviewer, unresolved deviations and release decision |

## Regulated electronic records

Map the checks below to the obligations that apply to your electronic records and to your
approved procedures. Review identification, training, retention and signature use with the quality
owner. The completed checks support system validation in the actual operating environment.
[21 CFR Part 11](https://www.ecfr.gov/current/title-21/chapter-I/subchapter-A/part-11)

| Check | Evidence to retain |
| --- | --- |
| Enable required regulated records in a test workspace. Attempt regular sends through direct API, draft, bulk and public-form paths. | Screenshots or sanitized HTTP results for blocked sends and a valid regulated send |
| Enroll an authorized signer, require identity and decision verification, and attempt signing with a wrong credential and a stale session. | Enrollment and revocation procedure, rejected attempts and signed receipt with name, time and signature meaning |
| Send under consent version A, publish B, and complete both an existing envelope and a new envelope. | Exact consent text and version in both signed receipt bundles |
| Download final PDFs and agreement evidence and use the offline verifier against a trusted certificate chain. Alter a test copy and verify rejection. | Verifier reports for the original and altered copies, release and trust identifiers |
| Export audit history, put a test agreement on hold, and exercise access, retention and restore. | Audit export and chain verification, restore report, retrieval time and retention approval |

## Operating evidence for controls review

Assign owners and collection frequency for the controls in your scope. Use the applicable Trust
Services Criteria and the system description as agreed with the auditor. Retain complementary
controls from infrastructure, identity and email providers separately where applicable.
[AICPA SOC 2 description criteria](https://www.aicpa-cima.com/resources/download/get-description-criteria-for-your-organizations-soc-2-r-report)

| Control activity | Sample evidence and trigger |
| --- | --- |
| Access approval and termination | Approved role change, MFA enforcement, rejected cross-workspace access and revoked integration key after each access change |
| Release approval and change management | Reviewed PR, successful checks, artifact digests, configuration change and rollback record for each release |
| Backup and recovery | Scheduled backup results and a timed restore with artifact and audit integrity checks on the approved schedule |
| Detection and response | Alert, incident timeline, audit and webhook delivery records, remediation and tabletop notes for each exercise or incident |
| Provider oversight | Configured trust and certificate renewal, identity and mail service assurance, and the assigned owner and review date |

## Release and restore record

Record the starting version and schema, backup location, restore point, deployed artifact identity,
and the server and worker health checks. Exercise signup, an agreement with multiple recipients,
artifact publication, webhook delivery and offline verification with test data. Keep the operator's
rollback instructions alongside the backup and record the actual outcome. Schedule failed checks
for correction with an owner and review date.
