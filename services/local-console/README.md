# Local PressJet console

Run the console on the same machine as your browser. It issues keys, validates template revisions
and records usage in a local SQLite database. Templates are expanded and rendered by the PressJet
CLI. A project's key is accepted only on that project's render route.

```sh
export PRESSJET_CONSOLE_KEY="$(openssl rand -hex 32)"
docker compose -f deploy/console.compose.yml up --build -d
```

Open `http://127.0.0.1:8789`. Enter the console key and create a project. Activate a template with a
JSON object containing its `template` and `sample` objects. The [gallery](../../docs/agents/examples/)
includes both files. Issue a project key, place it in the credential input and render with sample data.
Copy any new key when it is shown. To rotate a key, issue its replacement before revoking the old ID.

Use the console credential for usage and for restoring an earlier template digest. A rejected
activation leaves the active revision in place. Usage counts cover eligible render requests routed
to an active template. The console removes entries older than seven days when usage is opened.

The Compose volume `console-state` stores the database. Back it up with SQLite's backup API or stop
the service before copying the database file. Restore the copy into a stopped instance and start it
with the console credential. Stop the service and remove the corresponding volume to reset all
projects, template revisions, keys and usage.

Run without Compose by setting `PRESSJET_BINARY` to the candidate executable and
`PRESSJET_CONSOLE_DB` to a writable local path before running `python3 services/local-console/app.py`.

[Local workflow specification](../../docs/product-delivery/07-local-console.md)
