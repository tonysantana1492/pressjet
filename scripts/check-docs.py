"""Validate the documentation catalog and render its Markdown table.

    python3 scripts/check-docs.py          # CI check
    python3 scripts/check-docs.py --write  # after editing docs/capabilities.json
"""
import argparse
import json
import re
import subprocess
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CATALOG = ROOT / "docs/capabilities.json"
PAGE = ROOT / "docs/capabilities.md"
SURFACES = ("HTTP", "HTTP SDKs", "CLI", "Rust", "WASM", "MCP")
BEGIN = "<!-- BEGIN GENERATED CAPABILITIES -->"
END = "<!-- END GENERATED CAPABILITIES -->"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def display(values):
    return ", ".join(values) or "—"


def render(data):
    lines = [
        "| Capability | Main interfaces | Published availability | Evidence |",
        "| --- | --- | --- | --- |",
    ]
    for row in data["features"]:
        links = [f"[source](../{path})" for path in row["source"]]
        links += [f"[check](../{path})" for path in row["checks"]]
        availability = display([f"{channel} ({scope})" for channel, scope in row["published"].items()])
        lines.append(f'| {row["name"]} | {display(row["surfaces"])} | {availability} | {" · ".join(links)} |')
    return "\n".join(lines)


def validate(data):
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]
    spec = (ROOT / "spec/openapi.yaml").read_text()
    routes = set(re.findall(r"^  (/[\w/{\}-]+):$", spec, re.M))
    require(data["sourceVersion"] == workspace["version"], "Update catalog sourceVersion for the workspace release")
    mkdocs = (ROOT / "mkdocs.yml").read_text()
    version = re.search(r"^  published_version: (\S+)$", mkdocs, re.M)
    require(version and "v" + version[1] == data["githubTag"], "Catalog GitHub tag differs from the site version")
    require(data["schemaVersion"] == 1, "Unsupported catalog schema")
    ids = set()
    for row in data["features"]:
        slug = row["id"]
        require(re.fullmatch(r"[a-z][a-z0-9-]+", slug) and slug not in ids, f"Invalid or duplicate id: {slug}")
        ids.add(slug)
        require(set(row["surfaces"]) <= set(SURFACES), f"{slug}: invalid interface")
        require(set(row["published"]) <= set(data["channels"]), f"{slug}: unknown published channel")
        require(row["source"] and row["checks"] and row["notes"], f"{slug}: provide source, checks and scope")
        for path in row["source"] + row["checks"]:
            target = (ROOT / path).resolve()
            require(target.is_relative_to(ROOT) and target.is_file(), f"{slug}: missing evidence: {path}")
        require(set(row["openapi"]) <= routes, f"{slug}: missing OpenAPI path")
        require(not row["openapi"] or "HTTP" in row["surfaces"], f"{slug}: label OpenAPI operations as HTTP")
    return len(ids)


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
    data = json.loads(CATALOG.read_text())
    count = validate(data)
    original = PAGE.read_text()
    before, marker, remainder = original.partition(BEGIN)
    _, end, after = remainder.partition(END)
    require(marker and end, "Missing generated table markers")
    updated = f"{before}{BEGIN}\n\n{render(data)}\n\n{END}{after}"
    if args.write:
        PAGE.write_text(updated)
    else:
        require(updated == original, "Refresh the capability matrix with python3 scripts/check-docs.py --write")
    print(f"Checked {count} capabilities and their repository evidence.", flush=True)
    if args.binary:
        run_examples(args.binary)


if __name__ == "__main__":
    main()
