"""Validate the capability catalog and regenerate every page built from it.

    python3 scripts/check-docs.py          # CI check
    python3 scripts/check-docs.py --write  # after editing docs/capabilities.json or mkdocs.yml nav

docs/capabilities.json is the single source for the list of what PressJet does. This script
renders it into docs/capabilities.md, docs/features.md, the README feature block, llms.txt and
the home page's structured data, and fails when any of them is stale.
"""
import argparse
import json
import re
import subprocess
import tempfile
import tomllib
from pathlib import Path

from published_release import release_outputs, stale_references

ROOT = Path(__file__).resolve().parent.parent
CATALOG = ROOT / "docs/capabilities.json"
DOCS = ROOT / "docs"
WEB = ROOT / "web"
SITE = "https://pressjet.dev"
SURFACES = ("HTTP", "HTTP SDKs", "CLI", "Rust", "WASM", "MCP", "Web")
# Pages that tools/docs hooks generate at build time from other sources.
GENERATED = {
    "changelog.md", "upgrade.md", "cli.md", "agents/mcp-tools.md", "api/reference.md",
    "cloud/api-reference.md", "guides/vscode.md", "guides/claude-code-plugin.md",
    "guides/local-console.md", "guides/helm.md", "sdks/typescript.md", "sdks/python.md",
    "sdks/go.md", "sdks/php.md", "sdks/wasm.md", "catalog/index.md",
}


def page_exists(path):
    page = path.partition("#")[0]
    return page in GENERATED or (DOCS / page).is_file()


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def display(values):
    return ", ".join(values) or "—"


def docs_url(path):
    """Public URL of a docs source path such as guides/charts.md#limits."""
    page, _, anchor = path.partition("#")
    stem = page.removesuffix(".md")
    stem = "" if stem in ("index", "README") else stem.removesuffix("/index").removesuffix("/README")
    route = stem + "/" if stem else ""
    return f"{SITE}/docs/{route}" + (f"#{anchor}" if anchor else "")


def grouped(data):
    for group in data["groups"]:
        yield group, [row for row in data["features"] if row["group"] == group]


def nav(mkdocs):
    """(group, title, path) for every Markdown page in the mkdocs.yml nav, in order."""
    block = mkdocs.split("\nnav:\n", 1)[1]
    block = re.split(r"\n[a-z_]+:", block, maxsplit=1)[0]
    pages, group = [], ""
    for line in block.splitlines():
        if heading := re.fullmatch(r"  - ([^:]+):", line):
            group = heading[1]
        elif (item := re.fullmatch(r"      - (.+): (\S+\.md)", line)) and "://" not in item[2]:
            pages.append((group, item[1].strip('"'), item[2]))
    return pages


def catalog():
    """(slug, meta) for every built template in templates/, sorted by category order then slug."""
    root = ROOT / "templates"
    order = ["Billing and finance", "Business documents", "Reports", "Logistics", "Certificates and events"]
    items = []
    for folder in sorted(p for p in root.iterdir() if p.is_dir() and not p.name.startswith("_")):
        if (folder / "meta.json").is_file() and (folder / "sample.pdf").is_file():
            items.append((folder.name, json.loads((folder / "meta.json").read_text())))
    return sorted(items, key=lambda item: (order.index(item[1]["category"]), item[0]))


# ---------------------------------------------------------------- validation


def published_label(data):
    version = data["githubTag"].removeprefix("v")
    _, sep, beta = version.partition("-beta.")
    return f"Beta {beta}" if sep else version


def validate(data):
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]
    spec = (ROOT / "spec/openapi.yaml").read_text()
    routes = set(re.findall(r"^  (/[\w/{\}-]+):$", spec, re.M))
    require(data["sourceVersion"] == workspace["version"], "Update catalog sourceVersion for the workspace release")
    require(published_label(data) in data["channels"], "Add the current release to the catalog channels")
    require(data["schemaVersion"] == 1, "Unsupported catalog schema")
    require(data["groups"] and len(set(data["groups"])) == len(data["groups"]), "List each group once")
    ids = set()
    for row in data["features"]:
        slug = row["id"]
        require(re.fullmatch(r"[a-z][a-z0-9-]+", slug) and slug not in ids, f"Invalid or duplicate id: {slug}")
        ids.add(slug)
        require(row["group"] in data["groups"], f"{slug}: unknown group")
        description = row["description"]
        require(40 <= len(description) <= 420 and description.endswith("."), f"{slug}: write a one- or two-sentence description")
        require("pilot" not in (row["name"] + description).lower(), f"{slug}: shipped features are Beta, not pilot")
        require(page_exists(row["docs"]), f"{slug}: missing guide: {row['docs']}")
        if site := row.get("site"):
            require((WEB / site.strip("/") / "index.html").is_file(), f"{slug}: missing site page: {site}")
        require(set(row["surfaces"]) <= set(SURFACES), f"{slug}: invalid interface")
        require(set(row["published"]) <= set(data["channels"]), f"{slug}: unknown published channel")
        require(row["source"] and row["checks"] and row["notes"], f"{slug}: provide source, checks and scope")
        for path in row["source"] + row["checks"]:
            target = (ROOT / path).resolve()
            require(target.is_relative_to(ROOT) and target.is_file(), f"{slug}: missing evidence: {path}")
        require(set(row["openapi"]) <= routes, f"{slug}: missing OpenAPI path")
        require(not row["openapi"] or "HTTP" in row["surfaces"], f"{slug}: label OpenAPI operations as HTTP")
    require(all(any(r["group"] == g for r in data["features"]) for g in data["groups"]), "Every group needs a capability")
    return len(ids)


# ---------------------------------------------------------------- renderers


def capability_table(data):
    lines = []
    for group, rows in grouped(data):
        lines += [f"### {group}", "", "| Capability | What it does | Interfaces | Guide |", "| --- | --- | --- | --- |"]
        for row in rows:
            guide = f"[Guide]({row['docs']})"
            if site := row.get("site"):
                guide += f" · [Open]({SITE}{site})"
            lines.append(f"| {row['name']} | {row['description']} | {display(row['surfaces'])} | {guide} |")
        lines.append("")
    return "\n".join(lines).rstrip()


def evidence_table(data):
    lines = [
        "| Capability | Current release | Scope and limits | Evidence |",
        "| --- | --- | --- | --- |",
    ]
    channel = published_label(data)
    for row in data["features"]:
        links = [f"[source](../{path})" for path in row["source"]]
        links += [f"[check](../{path})" for path in row["checks"]]
        scope = row["published"].get(channel)
        availability = f"{channel} ({scope})" if scope else "—"
        lines.append(f'| {row["name"]} | {availability} | {row["notes"]} | {" · ".join(links)} |')
    return "\n".join(lines)


def features_page(data):
    count = len(data["features"])
    lines = [
        "# Everything PressJet does",
        "",
        "PressJet is self-hosted PDF infrastructure written in Rust. It renders PDFs from JSON or HTML",
        "with print CSS, fills reusable templates with data, edits and secures existing PDFs, produces",
        "accessible, archival and e-invoice PDFs, signs them with PAdES certificates, and runs",
        "multi-signer electronic signature workflows. It runs as a CLI, an HTTP server you deploy,",
        "a Rust library, or WebAssembly in the browser and at the edge, with SDKs for TypeScript,",
        "Python, Go, PHP and Rust and an MCP server for AI agents. It is free to self-host.",
        "",
        f"This page lists all {count} capabilities, each with the guide that explains it. The",
        "[capability matrix](capabilities.md) shows the interfaces that expose each one, and the",
        "[machine-readable catalog](capabilities.json) has the same list for programs.",
        "",
    ]
    for group, rows in grouped(data):
        lines += [f"## {group}", ""]
        for row in rows:
            lines.append(f"- **[{row['name']}]({row['docs']})**. {row['description']}")
        lines.append("")
    lines += [
        "## What PressJet does not do",
        "",
        "PressJet does not run JavaScript in documents, load web pages by URL, or convert Office files.",
        "It does not convert existing PDFs to PDF/A or PDF/UA; it generates conforming PDFs. Signing",
        "invitations are sent by email (SMTP), not SMS, and the signing pages are in English. PressJet",
        "is self-hosted: there is no hosted PressJet service yet. See [compatibility](compatibility.md)",
        "for the CSS and runtime boundaries.",
    ]
    return "\n".join(lines) + "\n"


def readme_block(data):
    lines = [
        f"PressJet has {len(data['features'])} capabilities in {len(data['groups'])} areas. "
        "[Everything PressJet does](docs/features.md) describes each one.",
        "",
    ]
    for group, rows in grouped(data):
        lines.append(f"- **{group}**")
        lines.extend(f"  - [{row['name']}](docs/{row['docs']})" for row in rows)
    return "\n".join(lines)


LLMS_HEAD = """# PressJet

> PressJet is self-hosted PDF infrastructure written in Rust. It renders PDFs from JSON or HTML with
> print CSS, fills reusable templates with data, merges, stamps, redacts, encrypts and fills forms
> in existing PDFs, produces PDF/A, PDF/UA and Factur-X files, signs PDFs with PAdES B-B to B-LTA,
> and runs multi-signer electronic signature workflows (PressJet Sign, PressJet Cloud and the
> Signing API). It runs as a CLI, an HTTP server, a Rust library or WebAssembly, with SDKs for
> TypeScript, Python, Go, PHP and Rust and an MCP server for AI agents. Free to self-host.

Source version: {version}. See [release notes](https://pressjet.dev/docs/release-notes/) for
installable versions by channel. Install with `curl -fsSL https://pressjet.dev/install.sh | sh`, which also connects the
CLI to Claude Code, Codex and Cursor. An AI agent asked to make a PDF should read the
[Agent Skill](https://raw.githubusercontent.com/tonysantana1492/pressjet/main/skills/pressjet-pdf/SKILL.md)
or run `pressjet guide`, write the document as JSON, run `pressjet render doc.json -o out.pdf` and
act on the report it prints.
"""

CONTRACTS = [
    ("Document schema", "spec/document.schema.json", "JSON Schema 2020-12 for native documents"),
    ("Template schema", "spec/template.schema.json", "JSON Schema for reusable templates"),
    ("Flow schema", "spec/flow.schema.json", "JSON Schema for fixed-page drawing"),
    ("Layout report schema", "spec/check.schema.json", "Findings from /v1/check and pressjet check"),
    ("Inspection schema", "spec/inspection.schema.json", "Box tree, fonts and page breaks"),
    ("HTTP API", "spec/openapi.yaml", "OpenAPI 3.1 for the rendering, PDF and Signing API routes"),
    ("PressJet Cloud API", "spec/cloud.openapi.yaml", "OpenAPI 3.1 for /cloud/v1"),
]

SITE_PAGES = [
    ("Home", "/", "What PressJet is, benchmarks and how to start"),
    ("Features", "/features/", "Feature cards with examples"),
    ("Use cases", "/use-cases/", "Invoices, contracts, labels, statements and forms"),
    ("Signing", "/signing/", "Electronic signature workflows"),
    ("Digital signatures", "/digital-signatures/", "PAdES signing, validation and encryption"),
    ("HTML to PDF", "/html-to-pdf/", "Print HTML and CSS without a browser"),
    ("Benchmarks", "/benchmarks/", "Measured against Gotenberg, Browserless, WeasyPrint, Dompdf, jsPDF and react-pdf"),
    ("Get started", "/get-started/", "Install the CLI, server or an SDK"),
    ("Agent setup playbook", "/get-started.md", "Steps a coding agent follows to install and connect PressJet"),
    ("Blog", "/blog/", "Integration guides and case studies"),
    ("Pricing and license", "/pricing/", "Free to self-host; FSL-1.1-ALv2 converting to Apache 2.0, SDKs Apache 2.0"),
    ("Compare", "/compare/", "PressJet against Forme, Gotenberg, headless Chrome, WeasyPrint, react-pdf, DocRaptor, Docusign and SignuDoc"),
    ("Browser tools", "/tools/", "Playground, packet builder, redaction and benchmarks"),
    ("FAQ", "/faq/", "Short answers about templates, signing, standards, licensing and hosting"),
    ("Templates", "/templates/", "Reusable PDF templates, the catalog, AI-assisted authoring and the template registry"),
]


def llms_txt(data, mkdocs):
    lines = [LLMS_HEAD.format(version=data["sourceVersion"])]
    lines += ["## Capabilities", ""]
    for _, rows in grouped(data):
        for row in rows:
            lines.append(f"- [{row['name']}]({docs_url(row['docs'])}): {row['description']}")
    lines += ["", "## Documentation", ""]
    lines.append(f"- [Everything PressJet does]({docs_url('features.md')}): Every capability in one page")
    lines.append(f"- [Full documentation as one text file]({SITE}/docs/llms-full.txt): Every page below, in Markdown")
    current = None
    for group, title, path in nav(mkdocs):
        if path == "features.md":
            continue
        if group != current:
            lines += ["", f"### {group}", ""]
            current = group
        lines.append(f"- [{title}]({docs_url(path)})")
    templates = catalog()
    if templates:
        lines += ["", "## Template catalog", ""]
        lines.append(f"- [All {len(templates)} templates]({SITE}/docs/catalog/): Previews, downloads, fields and render commands")
        for slug, meta in templates:
            lines.append(f"- [{meta['title']}]({SITE}/docs/catalog/{slug}/): {meta['description']}")
    lines += ["", "## Machine-readable contracts", ""]
    lines.append(f"- [Capability catalog]({SITE}/docs/capabilities.json): Every capability with interfaces, guides, source files, checks and OpenAPI paths")
    for name, path, about in CONTRACTS:
        lines.append(f"- [{name}]({SITE}/docs/{path}): {about}")
    lines += ["", "## Website and browser tools", ""]
    for name, path, about in SITE_PAGES:
        lines.append(f"- [{name}]({SITE}{path}): {about}")
    for row in data["features"]:
        if row["group"] == "Tools" and row.get("site"):
            lines.append(f"- [{row['name']}]({SITE}{row['site']}): {row['description']}")
    lines += [
        "",
        "## Optional",
        "",
        f"- [Changelog]({docs_url('changelog.md')}): Every change, newest first",
        "- [Source code](https://github.com/tonysantana1492/pressjet): Rust workspace, SDKs and site",
        "- [Discussions](https://github.com/tonysantana1492/pressjet/discussions): Questions and ideas",
        "- [Issues](https://github.com/tonysantana1492/pressjet/issues): Bug reports",
    ]
    return "\n".join(lines) + "\n"


HOME_DESCRIPTION = (
    "Self-hosted PDF infrastructure in Rust: render JSON or HTML to PDF, fill reusable templates, "
    "merge, stamp, redact, encrypt and fill forms, produce PDF/A, PDF/UA and Factur-X, sign with "
    "PAdES and run multi-signer e-signature workflows. SDKs for TypeScript, Python, Go, PHP and Rust; "
    "WebAssembly; MCP."
)


def home_page(data, original):
    features = json.dumps([row["name"] for row in data["features"]], ensure_ascii=False, indent=2)
    features = features.replace("\n", "\n            ")
    updated, count = re.subn(r'"featureList": \[.*?\]', lambda _: f'"featureList": {features}', original, count=1, flags=re.S)
    require(count == 1, "web/index.html: missing SoftwareApplication featureList")
    updated, count = re.subn(
        r'("@id": "https://pressjet.dev/#software",\s*"name": "PressJet",\s*"url": "https://pressjet.dev/",\s*"description": )"[^"]*"',
        lambda m: m[1] + json.dumps(HOME_DESCRIPTION), updated, count=1)
    require(count == 1, "web/index.html: missing SoftwareApplication description")
    updated, count = re.subn(r'("softwareVersion": )"[^"]+"',
                             lambda m: m[1] + json.dumps(data["githubTag"].removeprefix("v")),
                             updated, count=1)
    require(count == 1, "web/index.html: missing SoftwareApplication softwareVersion")
    updated, count = re.subn(r'(<a id="current-release"[^>]*>)[^<]*(</a>)',
                             lambda m: m[1] + published_label(data) + m[2], updated, count=1)
    require(count == 1, "web/index.html: missing current release link")
    return updated


# ---------------------------------------------------------------- FAQ


def faq_markdown(faq):
    lines = [
        "# Frequently asked questions",
        "",
        "Short answers about what PressJet does and does not do. Each one links to the guide with the",
        "details. The [FAQ page on pressjet.dev](https://pressjet.dev/faq/) has the same answers.",
        "",
    ]
    for item in faq["questions"]:
        lines += [f"## {item['q']}", "", item["a"], "", f"[Read more]({item['more']})", ""]
    return "\n".join(lines)


def faq_html(faq):
    import html
    out = []
    for item in faq["questions"]:
        more = docs_url(item["more"]).removeprefix(SITE)
        out.append(
            f'        <article class="faq-item"><h2 class="h3">{html.escape(item["q"])}</h2>'
            f'<p>{html.escape(item["a"])}</p><a class="card-action" href="..{more}">Read more →</a></article>'
        )
    return "\n".join(out)


def faq_jsonld(faq):
    data = {
        "@context": "https://schema.org",
        "@type": "FAQPage",
        "mainEntity": [
            {"@type": "Question", "name": item["q"], "acceptedAnswer": {"@type": "Answer", "text": item["a"]}}
            for item in faq["questions"]
        ],
    }
    body = json.dumps(data, ensure_ascii=False, indent=2).replace("\n", "\n    ")
    return f'    <script type="application/ld+json">\n    {body}\n    </script>'


def site_catalog():
    """The /templates/ catalog: one group per category, each card a whole page on a gray mat."""
    import html
    groups = {}
    for slug, meta in catalog():
        groups.setdefault(meta["category"], []).append((slug, meta))
    blocks = []
    for category, items in groups.items():
        cards = []
        for slug, meta in items:
            title = html.escape(meta["title"])
            cards.append(
                f'            <a class="catalog-card" href="../docs/catalog/{slug}/">'
                f'<span class="sheet"><img src="../docs/catalog/{slug}/preview-1.png" alt="{title} template preview" loading="lazy" /></span>'
                f'<b>{title}</b><span class="size">{html.escape(meta["size"])}</span></a>'
            )
        blocks.append(
            f'        <div class="catalog-group">\n'
            f'          <h3 class="catalog-group__title">{html.escape(category)} <span>{len(items)}</span></h3>\n'
            f'          <div class="catalog-grid">\n' + "\n".join(cards) + "\n          </div>\n        </div>"
        )
    return "\n".join(blocks)


# ---------------------------------------------------------------- outputs


def between(original, name, body, path):
    begin, end = f"<!-- BEGIN GENERATED {name} -->", f"<!-- END GENERATED {name} -->"
    before, marker, remainder = original.partition(begin)
    _, closing, after = remainder.partition(end)
    require(marker and closing, f"{path}: missing {name} markers")
    return f"{before}{begin}\n\n{body}\n\n{end}{after}"


def outputs(data):
    mkdocs = (ROOT / "mkdocs.yml").read_text()
    matrix = DOCS / "capabilities.md"
    readme = ROOT / "README.md"
    home = WEB / "index.html"
    text = between(matrix.read_text(), "CAPABILITIES", capability_table(data), matrix)
    text = between(text, "EVIDENCE", evidence_table(data), matrix)
    faq = json.loads((DOCS / "faq.json").read_text())
    require(all(item["q"].endswith("?") and item["a"] and page_exists(item["more"])
                for item in faq["questions"]), "docs/faq.json: each question needs an answer and an existing guide")
    page = WEB / "faq/index.html"
    faq_page = between(page.read_text(), "FAQ", faq_html(faq), page)
    faq_page = between(faq_page, "FAQ-JSONLD", faq_jsonld(faq), page)
    return {
        DOCS / "faq.md": faq_markdown(faq) + "\n",
        page: faq_page,
        matrix: text,
        DOCS / "features.md": features_page(data),
        readme: between(readme.read_text(), "FEATURES", readme_block(data), readme),
        ROOT / "llms.txt": llms_txt(data, mkdocs),
        home: home_page(data, home.read_text()),
        WEB / "templates/index.html": between((WEB / "templates/index.html").read_text(), "CATALOG", site_catalog(), "web/templates/index.html"),
    }


def run_examples(binary):
    binary = binary.resolve()
    layout = ROOT / "docs/examples/files/hello.document.json"
    examples = ROOT / "docs/agents/examples"
    template = examples / "invoice.template.json"
    data = examples / "invoice.data.json"

    with tempfile.TemporaryDirectory(prefix="pressjet-docs-") as directory:
        hello = Path(directory) / "hello.pdf"
        rendered_template = Path(directory) / "template.pdf"
        commands = [
            ["check", layout],
            ["render", layout, "-o", hello],
            ["template", "check", template, data],
            ["template", "render", template, data, rendered_template],
        ]
        for command in commands:
            subprocess.run([binary, *command], check=True, timeout=30)
        for output in (hello, rendered_template):
            with output.open("rb") as pdf:
                require(pdf.read(5) == b"%PDF-", f"Example did not write a PDF: {output.name}")
    print("Rendered the native JSON quickstart and template example.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--binary", type=Path, help="Run documented examples through this CLI")
    args = parser.parse_args()
    def sync(generated):
        stale = []
        for path, text in generated.items():
            if path.is_file() and path.read_text() == text:
                continue
            if args.write:
                path.write_text(text)
            else:
                stale.append(path.relative_to(ROOT).as_posix())
        require(not stale, f"Regenerate {', '.join(stale)} with python3 scripts/check-docs.py --write")

    sync(release_outputs(ROOT))
    data = json.loads(CATALOG.read_text())
    count = validate(data)
    sync(outputs(data))
    stale = list(stale_references(ROOT))
    require(not stale, "Outdated public release references:\n" + "\n".join(stale))
    print(f"Checked {count} capabilities and the pages generated from them.", flush=True)
    if args.binary:
        run_examples(args.binary)


if __name__ == "__main__":
    main()
