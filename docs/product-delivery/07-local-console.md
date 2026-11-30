# 07 · Operate the API locally

A developer can try the managed-service workflow on one machine, issue and revoke a test key, inspect a failed render and see usage by project. The deliverable is a loopback-only Compose profile with local persistent storage.

1. Add a local admin service and console to Compose. Use one SQLite volume for project records, hashed keys, template revisions and usage events. Reuse the existing key-file schema and reload mechanism. Apply key-file updates atomically and surface whether the renderer has picked them up. Keep the admin credential distinct from render credentials.
2. Offer project creation, key issue/rotation/revocation and a render console. Display a new key once. Bind each render key to one project and authorize the pair of project and template ID inside the render service, including direct HTTP calls. Bind admin sessions to the projects they can manage. Preview and validate a draft using the v1 expansion path, then activate a versioned snapshot and retain the previous revision for rollback. Exercise the filesystem-backed registry from 05 by switching the mount and restarting, until an atomic registry reload exists.
3. Record one completion event per server request ID with project ID, operation, template digest, status, pages on success, duration and timestamp. Use a unique request ID in storage and idempotent event insertion. Count distinct client retries as separate requests. Show attempted, successful and failed requests separately. Publish the event retention period as a local setting, initially seven days. Exclude input, output PDF and key values from events.
4. Provide a local quick start with sample data, backup/restore for the volume, explicit deletion and a reset procedure. The compose profile binds only to loopback. No cloud accounts, billing credentials or external services are required.

**Acceptance.** Create two projects, render concurrently, rotate and revoke keys, restore a backup and repeat a usage-event delivery. Each project sees only its own templates and results. Counts reconcile after restart. A revoked key is refused after the documented reload interval. Verify that a failed template activation preserves the previous usable revision. If event storage fails, surface incomplete usage in the console and retain working local render access. Record the actual overhead against 01 before enabling event collection by default.

**Later decision.** A separate hosted proposal must establish an operator, demand, service-level target, recovery and privacy requirements, and an approved budget before provisioning anything externally.

[Template service](05-template-service.md) · [Existing key management](../self-hosting.md)
