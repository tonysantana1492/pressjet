"""Generate reference pages from the sources that define them, so they cannot drift.

- sdks/<language>.md from each SDK's README.md,
- cli.md from the help text compiled into the pressjet binary,
- agents/mcp-tools.md from the MCP tool catalog,
- api/reference.md and cloud/api-reference.md from the OpenAPI contracts.
"""

import os
import re
from pathlib import Path

import yaml
from mkdocs.structure.files import File

ROOT = Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs"

SDKS = {
    "typescript": "TypeScript and JavaScript SDK",
    "python": "Python SDK",
    "go": "Go SDK",
    "php": "PHP SDK",
    "wasm": "WebAssembly renderer for browsers and edge workers",
}
_KNOWN = set()
REDACT = {
    "pressjet redact plan": "Find what to redact and write a plan you can review",
    "pressjet redact preview": "Write a copy with the planned areas marked for review",
    "pressjet redact apply": "Apply a reviewed plan and write the redacted PDF",
    "pressjet redact batch": "Apply several plans listed in a manifest",
    "pressjet redact <input.pdf>": "Redact the rectangles listed in a JSON file",
}
UNPUBLISHED = {"product-delivery", "legal", "documentation-audit.md"}
LINK = re.compile(r"(!?\[[^\]]*\]\()([^)\s]+)(\))")


def _relink(markdown, source_dir, page_dir):
    """Make the README's relative links relative to the generated page."""

    def fix(match):
        url = match.group(2)
        if re.match(r"[a-z][a-z0-9+.-]*:|#|/", url):
            return match.group(0)
        path, hash_, fragment = url.partition("#")
        target = (source_dir / path).resolve()
        if target.is_relative_to(DOCS) and target.relative_to(DOCS).parts[0] in UNPUBLISHED:
            repo_path = target.relative_to(ROOT).as_posix()
            return f"{match.group(1)}https://github.com/tonysantana1492/pressjet/blob/main/{repo_path}{hash_}{fragment}{match.group(3)}"
        if target.is_dir() and target.is_relative_to(DOCS):
            target = next((target / name for name in ("index.md", "README.md") if (target / name).is_file()), target)
        relative = Path(os.path.relpath(target, page_dir)).as_posix()
        return f"{match.group(1)}{relative}{hash_}{fragment}{match.group(3)}"

    return LINK.sub(fix, markdown)


def sdk_page(language):
    readme = ROOT / "sdks" / language / "README.md"
    body = readme.read_text(encoding="utf-8").split("\n", 1)[1]
    intro = (
        f"# {SDKS[language]}\n\n"
        f"This page is the SDK's README, published from "
        f"[`sdks/{language}`](https://github.com/tonysantana1492/pressjet/tree/main/sdks/{language}). [All SDKs](../sdks.md)\n"
    )
    return intro + _relink(body, readme.parent, DOCS / "sdks")


def cli_page():
    main = (ROOT / "crates/pressjet-server/src/main.rs").read_text(encoding="utf-8")
    help_text = re.search(r'const HELP: &str = "(.*?)";', main, re.S)[1].replace('\\"', '"')
    signatures = (ROOT / "crates/pressjet-server/src/signatures.rs").read_text(encoding="utf-8")
    usage = re.search(r'const USAGE: &str = "\\\n(.*?)";', signatures, re.S)[1]
    rows = []
    for line in help_text.splitlines():
        command = re.match(r"  (pressjet [^\s].*?)(?:\s{2,}(\S.*))?$", line)
        if command:
            name, about = command[1].strip(), (command[2] or "").strip()
            joined = re.match(r"(pressjet .*?[\]>]) ([A-Z].*)$", name)
            if not about and joined:
                name, about = joined[1], joined[2]
            for prefix, text in REDACT.items():
                if not about and name.startswith(prefix):
                    about = text
            rows.append((name, about))
    table = ["| Command | What it does |", "| --- | --- |"]
    table += [f"| `{name.replace('|', '&#124;')}` | {about} |" for name, about in rows]
    return (
        "# CLI reference\n\n"
        "The `pressjet` binary renders, checks and inspects documents, works with existing PDFs,\n"
        "signs and validates signatures, issues keys and runs the HTTP server, the signing server\n"
        "and the MCP server. Install it with `curl -fsSL https://pressjet.dev/install.sh | sh` or\n"
        "from the [install guide](beta.md). This page is generated from the help text the binary\n"
        "prints with `pressjet --help`.\n\n"
        "## Commands\n\n" + "\n".join(table) + "\n\n"
        "## Full help\n\n```text\n" + help_text.strip() + "\n```\n\n"
        "## Signatures\n\n```text\n" + usage.strip() + "\n```\n\n"
        "The HTTP server reads its settings from `PRESSJET_*` environment variables; see the\n"
        "[server configuration](guides/server-configuration.md).\n"
    )


def mcp_page():
    tools = (ROOT / "crates/pressjet-server/src/mcp/tools.rs").read_text(encoding="utf-8")
    found = re.findall(r'add\(\s*"([a-z_]+)",\s*"([^"]+)",\s*"([^"]+)"', tools)
    rows = ["| Tool | What it does |", "| --- | --- |"]
    rows += [f"| `{name}` ({title}) | {about} |" for name, title, about in found]
    return (
        "# MCP tools\n\n"
        "PressJet's MCP server gives AI agents tools to check, render, preview, merge and sign PDFs.\n"
        "Run it locally over standard input and output with `pressjet mcp --workspace <dir>`, or use\n"
        "the authenticated `POST /mcp` endpoint of a PressJet server. `sign_pdf` is listed only when\n"
        "a signing certificate is configured. This page is generated from the server's tool catalog.\n\n"
        + "\n".join(rows)
        + "\n\nOver standard input and output, tools read and write files in the workspace. Over HTTP,\n"
        "they take the document, template and data as JSON and return PDFs as\n"
        "`pressjet://artifacts/…` resources. [Connect an agent](README.md)\n"
    )


def _schema_type(schema):
    if not isinstance(schema, dict):
        return ""
    if "$ref" in schema:
        ref = schema["$ref"]
        name = ref.rsplit("/", 1)[-1]
        if ref.startswith("#/components/schemas/") and name in _KNOWN:
            return f"[{name}](#{name.lower()})"
        if ".json" in ref:
            return f"[{name}](/docs/spec/{ref.split('#', 1)[0].rsplit('/', 1)[-1]})"
        return name
    if "const" in schema:
        return f"`{schema['const']}`"
    if "enum" in schema:
        return " · ".join(f"`{value}`" for value in schema["enum"][:8])
    kind = schema.get("type", "")
    if kind == "array":
        return f"array of {_schema_type(schema.get('items', {}))}"
    if isinstance(kind, list):
        return " or ".join(kind)
    for key in ("oneOf", "anyOf"):
        if key in schema:
            return " or ".join(filter(None, (_schema_type(item) for item in schema[key])))
    return kind or "object"


def _one_line(text):
    return " ".join(str(text or "").split()).replace("|", "\\|")


def openapi_page(spec_path, title, intro):
    spec = yaml.safe_load(spec_path.read_text(encoding="utf-8"))
    components = spec.get("components", {})
    _KNOWN.clear()
    _KNOWN.update(components.get("schemas", {}))
    out = [f"# {title}", "", intro, "", f"[Download the OpenAPI file](/docs/spec/{spec_path.name})", ""]
    groups = {}
    for path, item in spec["paths"].items():
        for method, operation in item.items():
            if method not in {"get", "post", "put", "patch", "delete"}:
                continue
            group = path.split("/")[2] if path.count("/") > 1 else path.strip("/")
            groups.setdefault(group, []).append((method.upper(), path, operation))
    out += ["## Operations", "", "| Method and path | Summary |", "| --- | --- |"]
    for group in groups.values():
        for method, path, operation in group:
            anchor = re.sub(r"[^a-z0-9]+", "-", f"{method} {path}".lower()).strip("-")
            out.append(f"| [`{method} {path}`](#{anchor}) | {_one_line(operation.get('summary'))} |")
    out.append("")
    for group, operations in groups.items():
        out += [f"## {group}", ""]
        for method, path, operation in operations:
            anchor = re.sub(r"[^a-z0-9]+", "-", f"{method} {path}".lower()).strip("-")
            out += [f"### `{method} {path}` {{ #{anchor} }}", ""]
            if operation.get("summary"):
                out += [f"**{_one_line(operation['summary'])}**", ""]
            if operation.get("description"):
                out += [str(operation["description"]).strip(), ""]
            parameters = []
            for parameter in operation.get("parameters", []) + item_parameters(spec, path):
                if "$ref" in parameter:
                    parameter = components.get("parameters", {}).get(parameter["$ref"].rsplit("/", 1)[-1], {})
                if parameter:
                    parameters.append(parameter)
            if parameters:
                out += ["| Parameter | In | Type | Description |", "| --- | --- | --- | --- |"]
                for parameter in parameters:
                    required = " (required)" if parameter.get("required") else ""
                    out.append(
                        f"| `{parameter.get('name')}`{required} | {parameter.get('in')} | "
                        f"{_schema_type(parameter.get('schema', {}))} | {_one_line(parameter.get('description'))} |"
                    )
                out.append("")
            body = operation.get("requestBody", {})
            for media, content in (body.get("content") or {}).items():
                schema = content.get("schema", {})
                out += [f"Request body ({media}): {_schema_type(schema)}", ""]
                properties = schema.get("properties", {}) if isinstance(schema, dict) else {}
                if properties:
                    required = set(schema.get("required", []))
                    out += ["| Field | Type | Description |", "| --- | --- | --- |"]
                    for prop, value in properties.items():
                        mark = " (required)" if prop in required else ""
                        about = value.get("description") if isinstance(value, dict) else ""
                        out.append(f"| `{prop}`{mark} | {_schema_type(value)} | {_one_line(about)} |")
                    out.append("")
            responses = operation.get("responses", {})
            if responses:
                out += ["| Response | Description |", "| --- | --- |"]
                for status, response in responses.items():
                    if "$ref" in response:
                        response = components.get("responses", {}).get(response["$ref"].rsplit("/", 1)[-1], {})
                    out.append(f"| `{status}` | {_one_line(response.get('description'))} |")
                out.append("")
    schemas = components.get("schemas", {})
    if schemas:
        out += ["## Schemas", ""]
        for name, schema in schemas.items():
            out += [f"### {name} {{ #{name.lower()} }}", ""]
            if schema.get("description"):
                out += [_one_line(schema["description"]), ""]
            properties = schema.get("properties", {})
            if properties:
                required = set(schema.get("required", []))
                out += ["| Property | Type | Description |", "| --- | --- | --- |"]
                for prop, value in properties.items():
                    mark = " (required)" if prop in required else ""
                    out.append(f"| `{prop}`{mark} | {_schema_type(value)} | {_one_line(value.get('description') if isinstance(value, dict) else '')} |")
                out.append("")
            elif _schema_type(schema):
                out += [f"Type: {_schema_type(schema)}", ""]
    return "\n".join(out) + "\n"


def item_parameters(spec, path):
    return spec["paths"][path].get("parameters", [])


README_PAGES = {
    "guides/vscode.md": ("tools/vscode/README.md", "VS Code live preview"),
    "guides/claude-code-plugin.md": ("plugins/claude-code/README.md", "Claude Code plugin"),
    "guides/local-console.md": ("services/local-console/README.md", "Local console"),
    "guides/helm.md": ("deploy/helm/pressjet/README.md", "Helm chart for Kubernetes"),
}


def readme_page(page, source, title):
    readme = ROOT / source
    body = readme.read_text(encoding="utf-8").split("\n", 1)[1]
    folder = source.rsplit("/", 1)[0]
    intro = (
        f"# {title}\n\n"
        f"Published from [`{folder}`](https://github.com/tonysantana1492/pressjet/tree/main/{folder}).\n"
    )
    return intro + _relink(body, readme.parent, (DOCS / page).parent)


def upgrade_page():
    changelog = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    section = changelog.split("\n## 0.1.0-beta.9\n", 1)[1].split("\n## ", 1)[0]
    items, current = [], None
    for line in section.splitlines():
        if line.startswith("- "):
            current = [line] if line.startswith("- **Breaking:**") else None
            if current:
                items.append(current)
        elif current is not None and line.startswith("  "):
            current.append(line)
        else:
            current = None
    bullets = "\n".join("\n".join(item).replace("- **Breaking:** ", "- ", 1) for item in items)
    bullets = re.sub(r"\]\((?!https?://|#)(docs/)?([^)]+)\)",
                     lambda m: f"]({m[2]})" if m[1] else f"](../{m[2]})", bullets)
    return (
        "# Upgrade PressJet\n\n"
        "## Beta 10 to Beta 11\n\n"
        "Install the [Beta 11 executable or image](beta.md) and update the `pressjet-pdf` skill. "
        "Local CSV, TSV and JSONL reports use Python's standard library. Install packages "
        "for Excel, Parquet or statistical tests when needed.\n\n"
        "Upgrade every worker before submitting native documents with "
        "[the durable jobs API](durable-jobs.md).\n\n"
        "## Beta 9 to Beta 10\n\n"
        "Update to the [Beta 10 server image or executable](beta.md). HTTP clients can keep\n"
        "their current SDK when they connect to an upgraded server. Update the package if it\n"
        "supplies the executable you run.\n\n"
        "For B-LT or B-LTA signing, make sure the PEM file in `PRESSJET_TRUST_ANCHORS` contains\n"
        "anchors for the document signer and the time-stamp authority. Enable\n"
        "`PRESSJET_LOG_FAILURES=true` to log the reason and request ID if completion fails.\n\n"
        "## Beta 7 to Beta 9\n\n"
        "Beta 9 is a drop-in upgrade for most deployments. Read the changes below before upgrading a\n"
        "server, an SDK or a pipeline that parses PressJet's output: each one can change behaviour your\n"
        "code relies on. This list is generated from the entries marked **Breaking** in the\n"
        "[changelog](changelog.md#010-beta9), which also lists everything Beta 9 adds.\n\n"
        "1. Pin the new version of the server image, the CLI and every SDK together.\n"
        "2. Check each change below against your configuration and code.\n"
        "3. Render a sample of your real documents with both versions and compare them, as in\n"
        "   [verify before switching](migrations/verify.md).\n\n"
        f"### Breaking changes in Beta 9 ({len(items)})\n\n" + bullets + "\n"
    )


def on_files(files, *, config, **kwargs):
    pages = {f"sdks/{language}.md": sdk_page(language) for language in SDKS}
    pages["cli.md"] = cli_page()
    pages["agents/mcp-tools.md"] = mcp_page()
    pages["api/reference.md"] = openapi_page(
        ROOT / "spec/openapi.yaml",
        "HTTP API reference",
        "Every route of the PressJet server (`pressjet serve`): rendering, templates, jobs and batches,\n"
        "saved documents, PDF operations, signatures, the Signing API, render tickets, MCP and the admin\n"
        "API. Generated from the OpenAPI 3.1 contract. The [HTTP API overview](../http-api.md) explains\n"
        "authentication, request bodies and errors.",
    )
    pages["cloud/api-reference.md"] = openapi_page(
        ROOT / "spec/cloud.openapi.yaml",
        "PressJet Cloud API reference",
        "Every route of the PressJet Cloud API under `/cloud/v1`, served by `pressjet signing serve`.\n"
        "Generated from its OpenAPI 3.1 contract. [PressJet Cloud guides](../cloud.md)",
    )
    for path, (source, title) in README_PAGES.items():
        pages[path] = readme_page(path, source, title)
    pages["upgrade.md"] = upgrade_page()
    for path, content in pages.items():
        files.append(File.generated(config, path, content=content))
    return files
