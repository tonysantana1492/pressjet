# Template registry: store, version and roll back templates

Store your templates on the PressJet server so applications send only data. The server
renders a stored template by its ID, returns the digest of the exact template it used, and
can render it one record at a time, in the background or for thousands of records. There are
two ways to store templates:

| | Template directory | Versioned revisions |
| --- | --- | --- |
| Where templates live | Files in a read-only directory you mount | PostgreSQL, per project |
| How you change one | Replace the file and restart | Upload a revision, then activate it; no restart |
| Roll back | Restart with the previous files | Activate an earlier revision |
| Preview before activating | Render it locally with the CLI | `POST …/templates/preview` returns PNG pages |
| Who can render it | Any secret key with `template-render` | Keys of the project that owns it |
| Needs | `PRESSJET_TEMPLATE_DIR` | [Multi-tenancy mode](tenancy.md) (`PRESSJET_AUTH=postgres`) |

Both are rendered the same way: `POST /v1/templates/{id}/render`, the template jobs and batch
routes, render tickets, and every SDK's `renderTemplate`. Template IDs use lowercase letters,
digits and hyphens, start with a letter or digit, and have up to 64 characters.

## Store templates in a directory

Put each template in a file named `<id>.template.json` and point `PRESSJET_TEMPLATE_DIR` at the
directory. At startup the server loads up to 128 templates, each up to 1 MiB and 16 MiB in total,
and refuses to start if one does not compile.

```bash
mkdir templates
cp invoice.template.json templates/invoice.template.json
docker run --rm -p 127.0.0.1:8080:8080 -e PRESSJET_API_KEY \
  -e PRESSJET_TEMPLATE_DIR=/templates -v "$PWD/templates:/templates:ro" \
  ghcr.io/tonysantana1492/pressjet:0.1.0-beta.10
```

```bash
curl --fail-with-body http://127.0.0.1:8080/v1/templates/invoice/render \
  -H "Authorization: Bearer $PRESSJET_API_KEY" -H "Content-Type: application/json" \
  -d "{\"version\": 1, \"data\": $(cat invoice.data.json)}" -o invoice.pdf -D headers.txt
grep -i pressjet-template-digest headers.txt
```

The `PressJet-Template-Digest` response header is the SHA-256 of the template that rendered the
PDF, so you can record which version produced each document. `GET /v1/info` lists
`template-render` among the server's operations when the registry is on. The
[Compose example](../../deploy/templates.compose.yml) and the [Helm chart](../../deploy/helm/pressjet/README.md)
mount a template directory for you.

## Version templates with revisions

In [multi-tenancy mode](tenancy.md), each project keeps its own templates in PostgreSQL, managed
through the admin API with the admin token. A revision is validated when you upload it, stays
inactive until you activate it, and the 20 newest revisions plus the active one are kept.

**1. Upload a revision.** The body is the template JSON, up to 1 MiB. A template that does not
compile is refused with `422 invalid_template` and nothing changes.

```bash
curl --fail-with-body -X PUT \
  "http://127.0.0.1:8080/admin/v1/projects/$PROJECT/templates/invoice" \
  -H "Authorization: Bearer $(cat admin-token)" -H "Content-Type: application/json" \
  --data-binary @invoice.template.json
```

**2. Preview it with sample data.** The draft is checked and rendered to PNG pages; nothing is
stored and the project's usage is not charged.

```bash
curl --fail-with-body -X POST \
  "http://127.0.0.1:8080/admin/v1/projects/$PROJECT/templates/preview" \
  -H "Authorization: Bearer $(cat admin-token)" -H "Content-Type: application/json" \
  -d "{\"template\": $(cat invoice.template.json), \"data\": $(cat invoice.data.json)}"
```

**3. Activate it.** Every replica renders the new revision within 5 seconds. Upload and activate
in one call with `?activate=true`.

```bash
curl --fail-with-body -X POST \
  "http://127.0.0.1:8080/admin/v1/projects/$PROJECT/templates/invoice/activate" \
  -H "Authorization: Bearer $(cat admin-token)" -H "Content-Type: application/json" -d '{}'
```

**4. Roll back.** List the revisions and activate an earlier one by number.

```bash
curl "http://127.0.0.1:8080/admin/v1/projects/$PROJECT/templates/invoice" \
  -H "Authorization: Bearer $(cat admin-token)"
curl -X POST "http://127.0.0.1:8080/admin/v1/projects/$PROJECT/templates/invoice/activate" \
  -H "Authorization: Bearer $(cat admin-token)" -H "Content-Type: application/json" \
  -d '{"revision": 2}'
```

A plan's `maxTemplates` limits how many templates a project has. The
[local console](../self-hosting.md#try-the-local-console) offers the same steps in a browser:
edit a revision, preview it with sample data and activate it.

## Render a stored template

| Need | Route | SDK |
| --- | --- | --- |
| One PDF now | `POST /v1/templates/{id}/render` | `renderTemplate(id, data)` |
| One PDF kept on the server | The same route with `"store": true` | `documents.renderTemplate(id, data)` |
| One PDF in the background | `POST /v1/templates/{id}/jobs` | HTTP |
| Up to 10,000 PDFs, or one merged PDF | `POST /v1/templates/{id}/batch`, then `GET /v1/batches/{id}` | `batches.render(id, records)` |
| A PDF from a web page without an API key | A render ticket scoped to the template | [Render tickets](render-tickets.md) |

Jobs, batches and saved documents need the [durable jobs](../durable-jobs.md) database. A
publishable browser key cannot render stored templates; use a render ticket.

[Templates overview](../templates.md) · [Syntax reference](../template-syntax.md) · [HTTP API](../http-api.md)
