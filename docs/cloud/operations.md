# Deploy, verify and recover

Validate a deployment, verify completed envelopes independently, and roll out upgrades with a recovery plan. Part of [PressJet Cloud](../cloud.md).

## Validate a deployment

Run the signing API and sealing worker with access to the same persistent PostgreSQL
database. Run the mail worker too when using SMTP. Serve the panel at a fixed HTTPS origin
through the reverse proxy and set `PRESSJET_SIGNING_PANEL_ORIGIN` to that origin. Keep the
signing link key, service certificate and provider credentials in the deployment's secret
configuration. Keep OIDC and Stripe invoicing settings unset until the corresponding
provider accounts are ready.

Use a test workspace to sign in with the configured OIDC client, send an agreement to
two signers, and verify the final PDF and evidence offline. With a rate configured for that
workspace's organization, compare the ledger and local subtotal with the Stripe test draft.
Exercise a quota with concurrent sends and confirm that the completed agreements remain
downloadable. Repeat after restarting the signing and sealing processes against the same database.
## Verify a completed envelope independently

Provide the final PDFs in envelope order and a trusted public PEM certificate. To verify the
exact source revision bytes as well, supply all of the originals in the same order.

```sh
python3 scripts/verify_signing_agreement.py final-1.pdf evidence.p7m \
  --document final-2.pdf --trust-anchor root.pem \
  --original original-1.pdf --original-document original-2.pdf \
  --certificate completion-certificate.pdf
```

The verifier checks the CMS manifest, the final PDF hashes, the review hash and the
receipt references between stages. For the service seal, it checks the sealing certificate
on the final PDFs and proof. For individual certificate signatures, pass each issuing
root with `--signer-trust-anchor`. The verifier checks each recorded signature against
its PDF revision and keeps the service trust anchor for the evidence and completion certificate.
## Production rollout and recovery

Run the API, sealing worker and SMTP worker as separate services against the same PostgreSQL
database. Replicas use PostgreSQL claims and durable intent keys for retry and recovery.
Provide a loopback PostgreSQL endpoint or a Unix socket on each signing host. With a remote
database, terminate the secured database connection at a local proxy and manage its
credentials outside the application. Use a single consistent link secret and trusted
HTTPS panel origin across replicas. Treat workers with access to the PKCS#12 key as
signing infrastructure and scope access to that service separately.

| Variable | Default | Effect |
| --- | --- | --- |
| `PRESSJET_SIGNING_DB_CONNECTIONS` | 12 | Maximum connections per API, mail or sealing process |
| `PRESSJET_SIGNING_RUNTIME_THREADS` | 2 | Async runtime threads per process |
| `PRESSJET_CLOUD_COMMAND_SLOTS` | 1 | Concurrent generation and batch jobs per API process, up to the configured render workers and half the connection budget |
| `PRESSJET_WORKERS` | Available processors | Rendering and sealing worker subprocesses per process |

Budget database connections across all replicas. Increase concurrency with a representative
batch and watch oldest pending work, latency and error rate before changing worker capacity.
Keep the application version, environment configuration and externally protected signing
secrets associated with every encrypted database snapshot.

Use PostgreSQL tools that match the installed server version. The helper creates a
consistent database snapshot and restores it into a fresh database. Point
`PRESSJET_SIGNING_DATABASE_URL` at the primary for backup and the empty target for restore.

```sh
scripts/pressjet-cloud-db backup pressjet-cloud.dump
scripts/pressjet-cloud-db restore pressjet-cloud.dump
```

For a restore drill, use a private target with a test SMTP sink. Verify that the restored
workspace can read a completed agreement, download and independently verify each PDF
and evidence file, and finish a previously queued test envelope exactly once. Replace
the running installation only after the drill passes and the former workers have stopped.
