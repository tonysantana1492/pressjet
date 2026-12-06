"""Publish the template catalog in templates/ as docs pages.

- catalog/index.md lists every template by category with its preview,
- catalog/<slug>.md shows one template: previews, downloads, fields, render commands,
  the template source and the sample data,
- catalog/<slug>/ serves template.json, data.json, sample.pdf and the previews.
"""

import json
from pathlib import Path

from mkdocs.structure.files import File

ROOT = Path(__file__).resolve().parents[2]
CATALOG = ROOT / "templates"
CATEGORIES = ["Billing and finance", "Business documents", "Reports", "Logistics", "Certificates and events"]
DOWNLOADS = ["template.json", "data.json", "sample.pdf"]


def entries():
    for folder in sorted(p for p in CATALOG.iterdir() if p.is_dir() and not p.name.startswith("_")):
        if (folder / "meta.json").is_file() and (folder / "sample.pdf").is_file():
            meta = json.loads((folder / "meta.json").read_text(encoding="utf-8"))
            yield folder, meta


def kind(value):
    if isinstance(value, list):
        keys = sorted({key for item in value if isinstance(item, dict) for key in item})
        return "list of {" + ", ".join(keys) + "}" if keys else "list"
    if isinstance(value, (int, float)):
        return "number"
    if isinstance(value, str) and value.startswith("asset:"):
        return "image (base64 PNG or JPEG)"
    return "text"


def page(folder, meta):
    slug = folder.name
    source = json.loads((folder / "data.source.json").read_text(encoding="utf-8"))
    previews = sorted(folder.glob("preview-*.png"))
    images = "\n".join(
        f'<img src="../{slug}/{p.name}" alt="{meta["title"]}, page {i}" loading="lazy">'
        for i, p in enumerate(previews, 1)
    )
    fields = ["| Field | Type | Description |", "| --- | --- | --- |"]
    described = meta.get("fields", {})
    for key, value in source.items():
        fields.append(f"| `{key}` | {kind(value)} | {described.get(key, '')} |")
    features = "\n".join(f"- {feature}" for feature in meta["features"])
    template = (folder / "template.json").read_text(encoding="utf-8").strip()
    data = (folder / "data.source.json").read_text(encoding="utf-8").strip()
    downloads = " · ".join(f"[{name}]({slug}/{name}){{ download }}" for name in DOWNLOADS)
    return f"""---
description: "{meta['description']}"
---

# {meta['title']}

{meta['description']}

<div class="pj-template-pages" markdown>
{images}
</div>

| Category | Page size | Download |
| --- | --- | --- |
| {meta['category']} | {meta['size']} | {downloads} |

{features}

## Render it

Download `template.json` and `data.json`, then:

=== "CLI"

    ```bash
    pressjet template render template.json data.json {slug}.pdf
    ```

=== "curl"

    Store the template on your server as `{slug}` ([template registry](../guides/template-registry.md)), then send only the data:

    ```bash
    curl --fail-with-body http://127.0.0.1:8080/v1/templates/{slug}/render \\
      -H "Authorization: Bearer $PRESSJET_API_KEY" -H "Content-Type: application/json" \\
      -d "{{\\"version\\": 1, \\"data\\": $(cat data.json)}}" -o {slug}.pdf
    ```

=== "Node.js"

    ```js
    import {{ Pressjet }} from "pressjet";
    import {{ readFile }} from "node:fs/promises";

    const pressjet = new Pressjet({{ apiKey: process.env.PRESSJET_API_KEY }});
    const data = JSON.parse(await readFile("data.json", "utf8"));
    const pdf = await pressjet.renderTemplate("{slug}", data);
    ```

=== "Python"

    ```python
    import json, os
    import pressjet

    with pressjet.Client(api_key=os.environ["PRESSJET_API_KEY"]) as client:
        pdf = client.render_template("{slug}", json.load(open("data.json")))
    ```

=== "Go"

    ```go
    pdf, err := client.RenderTemplate(ctx, "{slug}", data)
    ```

=== "PHP"

    ```php
    $pdf = $pressjet->renderTemplate('{slug}', json_decode(file_get_contents('data.json'), true));
    ```

## Fields

`data.json` holds these fields. Images are base64 PNG or JPEG; format amounts and dates as the
text you want printed. [Template syntax](../template-syntax.md)

{chr(10).join(fields)}

## Template

<details markdown>
<summary>template.json</summary>

```json
{template}
```

</details>

## Sample data

The sample data below names each image as `asset:<file>`; the downloadable `data.json` has the
images embedded.

<details markdown>
<summary>data.source.json</summary>

```json
{data}
```

</details>

[All templates](index.md) · [Templates overview](../templates.md)
"""


def index(items):
    lines = [
        "---",
        'description: "Free PDF templates for invoices, receipts, quotes, statements, contracts, letters, reports, '
        'dashboards, shipping labels, certificates, tickets and badges, ready to render with PressJet."',
        "---",
        "",
        "# Template catalog",
        "",
        f"{len(items)} ready-to-use PDF templates in a neutral gray design, with red kept for what needs attention, images,",
        "QR codes and barcodes, tables and charts. Each one has a preview, the template and sample data",
        "to download, a description of its fields, and the commands to render it from the CLI, your",
        "server or any SDK. Render them as they are, or change the logo, fonts and accents to fit your",
        "brand. [How templates work](../templates.md)",
        "",
    ]
    for category in CATEGORIES:
        group = [(folder, meta) for folder, meta in items if meta["category"] == category]
        if not group:
            continue
        lines += [f"## {category}", "", '<div class="pj-cards pj-cards--sheets" markdown>']
        for folder, meta in group:
            preview = f"{folder.name}/preview-1.png"
            lines.append(
                f'<a class="pj-card pj-card--sheet" href="{folder.name}/"><img src="{preview}" alt="{meta["title"]} preview" loading="lazy">'
                f'<small>{meta["size"]}</small><b>{meta["title"]}</b><span>{meta["description"]}</span></a>'
            )
        lines += ["</div>", ""]
    lines += [
        "All templates are Apache 2.0 and live in the repository's `templates/` folder. The sample",
        "data is fictional.",
    ]
    return "\n".join(lines) + "\n"


def on_config(config, **kwargs):
    """Under Templates, list the catalog by category in the sidebar, each template by name."""
    items = list(entries())
    for section in config["nav"]:
        pages = section.get("Templates") if isinstance(section, dict) else None
        if not isinstance(pages, list):
            continue
        at = next(i for i, page in enumerate(pages) if page == {"Template catalog": "catalog/index.md"})
        groups = []
        for category in CATEGORIES:
            group = [{meta["title"]: f"catalog/{folder.name}.md"} for folder, meta in items if meta["category"] == category]
            if group:
                groups.append({category: group})
        pages[at + 1:at + 1] = groups
    return config


def on_files(files, *, config, **kwargs):
    items = list(entries())
    files.append(File.generated(config, "catalog/index.md", content=index(items)))
    for folder, meta in items:
        files.append(File.generated(config, f"catalog/{folder.name}.md", content=page(folder, meta)))
        for name in DOWNLOADS + sorted(p.name for p in folder.glob("preview-*.png")):
            files.append(File.generated(config, f"catalog/{folder.name}/{name}", abs_src_path=str(folder / name)))
    return files
