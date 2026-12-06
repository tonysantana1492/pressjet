# Local PressJet console

The console has two modes. **Local mode** (below) keeps everything in a SQLite database next to the
console. **Admin mode** manages a real tenancy server; see [Admin mode](#admin-mode).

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

## Admin mode

Set `PRESSJET_ADMIN_URL` (the server's base URL) and `PRESSJET_ADMIN_TOKEN_FILE` (a file holding its
`PRESSJET_ADMIN_TOKEN_FILE` token) and the console manages a server started with
`PRESSJET_AUTH=postgres` instead of its own database. Setting only one of them stops the start;
setting neither keeps local mode unchanged. Nothing is written to disk in this mode.

```sh
export PRESSJET_CONSOLE_KEY="$(openssl rand -hex 32)"
export PRESSJET_ADMIN_URL=http://host.docker.internal:8080   # the server's address, from the container
export PRESSJET_ADMIN_TOKEN_PATH=/path/to/admin-token        # readable by uid 65532
docker compose -f deploy/console.compose.yml up --build -d
```

Open `http://127.0.0.1:8789`, enter the console key, and use the tabs:

- **Organizations** and **Projects**: list and create; **Open** selects a project.
- **Keys**: issue secret or publishable keys and revoke them. The secret appears in one panel,
  once. The console passes it to your browser and keeps no copy; it is not logged, and listing keys
  never returns it. Copy it before you dismiss the panel.
- **Templates**: the revisions of each template with an editor. **Store revision** keeps a draft
  inactive; **Store and activate** also makes it active. A template that does not compile is refused
  with the server's own diagnostic and the active revision keeps rendering. **Preview** renders the
  draft with the sample data and shows its pages.
- **Usage**: operations, pages and bytes per day for a date range.
- **Documents**: the project's saved documents and the status of a batch by its ID.

Documents and batches belong to a project's API key, not to the admin token, so paste a secret key
of the project into the header field. The browser sends it with each of those requests; the console
forwards it as the bearer and keeps nothing. The key decides which project's documents are listed,
whatever project is chosen above. Preview needs no key: it goes through the admin token to
`POST /admin/v1/projects/{project}/templates/preview`, which checks the draft, renders it and stores
nothing, so it changes no template, takes no template slot and is not counted in the project's usage.

`PRESSJET_ADMIN_URL` must be an `https` URL with a host. Plain `http` is accepted only for this
machine (`localhost`, a loopback address or `host.docker.internal`), because the admin token travels
in every request and would cross the network in clear to any other host.

The console is a proxy. The admin token stays in the console process; the browser holds only the
console key. The console forwards a fixed list of admin routes with a fixed list of query names,
bounds request bodies to 1 MiB and server answers to 24 MiB, follows no redirects, and answers each
call with the server's JSON only. The page builds its screens without `innerHTML`, under a
`default-src 'none'` content security policy. Keep the server's `/admin/v1` off the public internet,
as the [tenancy guide](../../docs/guides/tenancy.md) says.

Run `python3 -m unittest services/local-console/test_app.py` to test admin mode against a stub server.
