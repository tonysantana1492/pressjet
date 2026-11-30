# 05 · Render a named template over HTTP and Docker

A billing service sends invoice data to a known template ID. The operator owns the template files. Reuse the existing GHCR image, server queue, native v1 template expansion and documented key permissions.

## Proposed HTTP contract

`POST /v1/templates/{id}/render` takes JSON such as `{"version":1,"data":{"number":"INV-42"}}`. The keys inside `data` belong to the selected template. Success returns `200 application/pdf` and a `PressJet-Template-Digest` header with the SHA-256 digest of the loaded template bytes. Require exactly two envelope keys, `version` and `data`. The latter must be a JSON object.

1. Add optional `PRESSJET_TEMPLATE_DIR`. At startup load files named `<id>.template.json` from that one directory into an immutable registry. IDs match `^[a-z0-9][a-z0-9-]{0,63}$`. Reject symlinks, duplicates and invalid templates. Bound the file count, total bytes and per-file bytes with documented limits before allocation. A bad configured mount fails startup with a useful ID. An unset directory leaves the ordinary server usable.
2. Authenticate and authorize before looking up an ID. Add a named permission for rendering templates and document how existing secret all-operation keys inherit it. Keep publishable keys excluded by default. Run expansion under the same request deadline and budgets as rendering. Use the existing workers, rate limits and problem response envelope.
3. Return 400 for an invalid envelope, 401/403 for key errors, 404 for an unknown ID, 413 for an oversize request, 422 for unrenderable data or expansion limits, and the existing busy/timeout codes under load. Put IDs and request IDs in logs. Omit customer data. Update OpenAPI, the self-host guide and an SDK example.
4. Add a Compose example mounting `./templates:/srv/templates:ro`, binding the HTTP port to loopback and taking the key from the environment. Pin the versioned GHCR image that first contains the route. Show the invoice file, matching data file, authenticated curl request, health check and expected page count. Replace templates by restarting with a new mount. Pin the previous image digest and mount revision together for rollback.

**Acceptance.** Render the existing two-page invoice over HTTP and compare it to CLI output with the same font catalog. Exercise invalid IDs, encoded separators, unreadable mounts, missing fields, concurrent tenants and restart after file replacement. Verify the output in an unprivileged read-only container on AMD64 and ARM64. Verify existing HTTP operations with the directory configured and unset.

**Optional Docker Hub mirror.** If a pilot's registry allowlist prevents pulling from GHCR, mirror the tested version by digest after verifying ownership of the destination namespace. Copy the multi-architecture index and its referenced images, verify signatures or attestations at the destination, and run the same invoice smoke test from a clean pull on each architecture. Add the second pull command to the guide only after both pass. Keep GHCR as the release source.

[Template guide](../agents/templates.md) · [Self-hosting](../self-hosting.md) · [Current HTTP contract](../../spec/openapi.yaml)
