# Security, privacy and compliance

Control public verification, access codes, retention and backups, keep a tamper-evident audit chain with SIEM export, and turn on regulated records. Part of [PressJet Cloud](../cloud.md).

## Workspace settings and public verification

Workspace administrators can set a signing name, upload a PNG logo, select the accent color
and edit the allowed origins for embedded signing. App URLs in the operator-managed grant
also apply. The configured signing name appears on signing notification emails.

Public verification is off by default. Enabling it applies to agreements sent while it is
enabled. Turn it off to stop matching documents from the workspace. At `/verify`, the
browser computes the PDF's SHA-256 digest and sends the digest for an exact match.
The response contains a boolean. For trust-chain or evidence verification, use the
independent verification flow below.

Set a signed-file retention period from seven days to ten years, or leave it blank to
keep files indefinitely. The policy is fixed when an agreement is sent and starts when
the signed PDF is published. After the deadline the worker removes signed PDFs,
completion evidence and intermediate certificate revisions. Reports and tracking keep
the delivery status and fingerprints. Download records that need longer retention
before the deadline.
## Workspace security and privacy

The enterprise controls are deployed in this order.

1. Apply the signing schema through the normal service startup. Existing Cloud envelopes, memberships and sessions retain their current policies until a workspace opts in or a member enrolls.
2. Enroll the workspace administrator at `/workspace/security`. PressJet accepts authenticator app codes and issues ten one-time recovery codes. Store the recovery codes outside the browser. Keep the signing link secret in the existing deployment secret store and include it in disaster recovery. The authenticator derives its secret from that key and a per-member salt. A link-secret rotation also invalidates existing authenticator setup keys and active private recipient codes. Plan account recovery before rotation.
3. Enable mandatory verification for workspace members if desired. Members enroll after signing in through their existing email or OAuth provider. An enrolled member verifies on each new panel session. Authenticator steps cannot be reused, recovery codes are single-use, and failed attempts are limited per member in PostgreSQL. Admin policy changes and access to recipient privacy data require verification within five minutes. Existing service integration keys still use their configured team administration grants.
4. Enable verification again at the point of signing, approving, witnessing or declining if the workspace needs it. The policy is retained on new Cloud agreements. All participants recording a decision must use an email code or private code. The second challenge is bound to the SHA-256 of the exact submitted decision, and the receipt carries the decision meaning and hash. The signed PDF and CMS evidence remain the records of the agreement.
5. Use `/workspace/privacy` to export recipient records by exact email, place a retention hold, review requests, or schedule cleanup. The scope is structured Cloud recipient data in one workspace. It covers the current recipient record, decision metadata, personal certificate staging data, access sessions and recipient event attributes for eligible envelopes. A request has a seven-day cancellation window. A hold freezes scheduled signed artifact expiry and blocks recipient erasure. A completed agreement stays ineligible until the signed artifacts have expired. Open and finalizing envelopes are protected. Holds applied after files have expired cannot restore them. Source PDFs, draft values, external copies, provider or mail records, backups and records unrelated to Cloud recipients have their own retention. Review request status and use the workspace security audit for administrative actions.

Upgrade the HTTP, mail and signing workers before enabling these policies. Protected invitations carry a version prefix that older signing binaries refuse, and the legacy panel grant view filters MFA-protected members. Endpoint availability can still differ during a rolling restart. Keep the upgraded workers serving any agreements that use the new controls.

### Private codes and shared mailboxes

For a private signing code generate 24 random bytes as 32 base64url characters and deliver it separately to its intended signer. Send its lowercase SHA-256 as `accessCodeSha256` with `auth: "external_code"`. PressJet sends the ordinary invitation independently and never emails the code. Sender-integrations should generate a new code per person and agreement. The panel can generate these codes on the sender's device before submission.

Shared mailboxes using email OTP still require different expected names and sequential stages. With a distinct private code and expected name for each signer, shared-mailbox signers can also sign in parallel. Published templates can select `external_code` for a role and supply its hash and expected name in each recipient assignment. CSV fields use `recipient.<role>`, `recipientName.<role>`, and `recipientCodeSha256.<role>`. The fixed recipients in a public form use secret-free template assignments. A pending external-code recipient's email can be corrected by submitting a new code hash with reassignment. Separately provide the replacement to that person.

### Archiving signatures made with personal certificates

Set `PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL` on signing workers to `B-T`, `B-LT` or `B-LTA` to archive completed agreements with participant certificates. The default is `B-B`. Use a configured RFC 3161 authority and, for the long-term profiles, the trust anchors and allowlisted revocation hosts required by `PRESSJET_CLOUD_SEAL_LEVEL`. Workers append document timestamps and the requested validation material. Each participant's original revision bytes and receipt hashes are preserved. The signed evidence reports the archive profile and the actual final PDF digest. Run the configured level on all signing workers for the deployment. A provider error leaves the agreement queued for retry. A PAdES profile describes the validation material included with a signature. The participants' certificate providers determine the level of identity assurance.

### Scheduled encrypted backups

Install PostgreSQL client tools, `age`, GNU coreutils and `flock` on the backup host. Configure the primary backup directory, a separately mounted secondary directory and an `age` public recipient using `PRESSJET_CLOUD_BACKUP_PRIMARY`, `PRESSJET_CLOUD_BACKUP_SECONDARY` and `PRESSJET_CLOUD_BACKUP_RECIPIENT`. Schedule `scripts/pressjet-cloud-backup daily` from the database host with the same PostgreSQL connection settings. The examples in [deploy/cloud-backup](../../deploy/cloud-backup) run daily and catch up after downtime. Install both units, set the script location in the unit, create the dedicated `pressjet-backup` account, and provide the environment file for that deployment before enabling the timer. Give the account read access to PostgreSQL and write access to the backup destinations. Configure the scheduler to alert on a failed job. Keep the age recovery key on the recovery host.

The job publishes one encrypted snapshot per UTC day per pair of destinations. It validates the checksums in both locations and retries a missing replica using the already-published primary. It needs separate filesystems and fails if they resolve to the same device. Give the backup process exclusive write access to its destinations. Apply retention through the storage service, retain multiple dated snapshots, and monitor replica freshness. Take the database connection, signing link secret, signing identity, and provider configuration into account when recovering the deployment.

For a recovery drill, configure `PRESSJET_CLOUD_BACKUP_IDENTITY_FILE` on an isolated host and point `PRESSJET_SIGNING_DATABASE_URL` at a fresh database. Run `scripts/pressjet-cloud-backup restore /path/to/destination/YYYY-MM-DD` and verify agreement counts and document hashes before opening service traffic. Production directories, backup recipient, provider credentials and authority trust material are deployment settings.
## Enterprise records and provider assurance

### Audit chain and SIEM export

The security, team, panel sign-in and Cloud agreement events written after this migration also enter a separate linked log for each workspace. Each row links the preceding digest to its canonical UTF-8 JSON. The log contains actor and target identifiers and event outcomes. Recipient email, names, credentials and field values remain in the operational records outside the audit chain. Pre-migration events are still available through their original feeds.

Create a secret key with an empty `operations` array and `signVerificationCodes` set to `false` for the collector. Set `PRESSJET_CLOUD_AUDIT_READERS` on the HTTP service to a JSON map from that key ID to its workspace ID. Leave the collector key outside `PRESSJET_SIGNING_PROJECTS` so it has access only to the audit feed. Run `scripts/pressjet-cloud-audit.py --origin https://your-panel --workspace WORKSPACE_ID --checkpoint /var/lib/pressjet/audit.json` periodically with `PRESSJET_AUDIT_API_KEY` set. The script emits verified records as newline-delimited JSON, saves a checkpoint after printing, and resumes from that position. Deduplicate by workspace and position when delivering to a SIEM. Keep checkpoints in independent storage to spot missing history or a replaced chain. Collectors must treat database owners and restore operators as trusted until an external checkpoint commits the log prefix.

### Regulated records

1. Have each signer enroll a workspace account and its authenticator. An independent administrator confirms the member's identity and email from Account security using your documented procedure.
2. Choose the regulated record option when sending. Enter each confirmed address and choose the meaning of the signature. The agreement uses the confirmed names. The recipient signs in with the assigned workspace account to review and enters a fresh authenticator code to confirm the exact decision. An approved decision publishes a receipt with its meaning, time, confirmed member and decision fingerprint.
3. The record stays outside time-based signed-copy deletion and recipient erasure. Changing or withdrawing a confirmation blocks continued signing with that identity. Use the audit export and the downloaded PDF and manifest to inspect the record.
4. Qualify the deployed authentication, SMTP, database, backup and signing services before using them for records subject to 21 CFR Part 11. Use the verification matrix below alongside your own identity-proofing, validation, training and operating procedures.

| Control | Verification |
| --- | --- |
| Individual account bound to a confirmed signing identity | Confirm a second person's account. Exercise missing, foreign and revoked access with the invitation before review. |
| Re-authentication for the exact decision | Attempt to record a decision before entering the authenticator code, then change a field after verification. Both requests are refused. Check the accepted digest against the original decision. |
| Signature meaning, identity and record linkage | Compare the signed PDF, completion certificate and manifest. Verify the recorded decision digest, signer name, purpose and time. |
| Record preservation and audit continuity | Attempt erasure for a completed regulated record. Export two audit pages, alter a record and verify the collector detects it. Restore a backup and compare an independently retained audit checkpoint. |

### Advanced and qualified signing policies

For each approved CSC configuration set `assuranceAnchorsFile` to a PEM bundle of the provider issuers that the deployment is authorized to trust. Use the provider's enrolled signer certificates and hosted authorization. Set `PRESSJET_CLOUD_PERSONAL_ARCHIVE_LEVEL` to at least `B-LT` for advanced signing or `B-LTA` for qualified signing on the HTTP service and signing workers. Configure the RFC 3161 authority, signing and time-stamp trust anchors, and the revocation host allowlist. Senders can select the policy and approved provider per agreement. The worker checks the final archive using its embedded trust and revocation evidence before publication.

The qualified policy checks the signed ETSI statements for qualification, a qualified signature creation device, and electronic-signature certificate type. It requires trust from the approved issuer path plus a matching hosted CSC authorization for the invitation's document digest. Review issuer qualification against the applicable trusted list when approving providers and replacing anchors. The deployment operator confirms how the provider identifies signers. The example test uses a local provider, authority and revocation service.
