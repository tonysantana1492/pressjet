"""Synchronize public release references while keeping source and published versions separate."""
from dataclasses import dataclass
import json
from pathlib import Path
import re
import subprocess
import tomllib

MANIFEST = "release.json"
CATALOG = "docs/capabilities.json"
VERSION = r"(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)"
RELEASE_VERSION = re.compile(rf"({VERSION})(?:-beta\.([1-9]\d*))?")
DIGEST = re.compile(r"sha256:[0-9a-f]{64}")
REFERENCE = re.compile(
    rf"(?<![\w.])(?:beta[ _]\d+|v?{VERSION}-beta\.\d+|{VERSION}b\d+|v?{VERSION})(?![\w])",
    re.I,
)

# These files describe what users can install from the published channels.
INSTALL_FILES = (
    "README.md",
    "deploy/docker-compose.yml",
    "deploy/helm/pressjet/Chart.yaml",
    "deploy/helm/pressjet/README.md",
    "deploy/kubernetes-scaled.yaml",
    "deploy/kubernetes.yaml",
    "deploy/vercel-signing-demo/Dockerfile",
    "docs/beta.md",
    "docs/faq.json",
    "docs/guides/browser.md",
    "docs/guides/rust.md",
    "docs/guides/template-registry.md",
    "docs/http-api.md",
    "docs/migrate-to-pressjet.md",
    "docs/quickstart.md",
    "docs/release-notes.md",
    "docs/self-hosting.md",
    "docs/signing.md",
    "examples/signing/own-database/README.md",
    "plugins/claude-code/.claude-plugin/plugin.json",
    "plugins/claude-code/skills/pressjet-pdf/scripts/resolve-cli.sh",
    "skills/pressjet-pdf/scripts/resolve-cli.sh",
    "web/beta.html",
    "web/get-started.md",
    "web/get-started/index.html",
    "web/index.html",
    "web/install.sh",
)
# Package READMEs are shipped with the SDK being built, even before it is public.
PACKAGE_READMES = (
    "crates/pressjet-engine/README.md",
    "crates/pressjet/README.md",
    "sdks/go/README.md",
    "sdks/php/README.md",
    "sdks/python/README.md",
    "sdks/typescript/README.md",
    "sdks/wasm/README.md",
)
# Evidence tied to a specific older release, with the surrounding lines still audited.
HISTORICAL_LINES = {
    "README.md": ("Real PDFs from PressJet Beta 9.", "PressJet 0.2.1 ran in adaptive mode", "bench/results/adaptive-0.2.1/"),
    "web/index.html": ("Benchmarks · 0.2.1 adaptive",),
    "docs/self-hosting.md": ("PressJet 0.2.1 with adaptive reuse", "bench/results/adaptive-0.2.1/"),
    "docs/html.md": (
        "compared 0.2.1 and", "6 of 11** on 0.2.1", "Pages on 0.2.1", "62.5% of words on 0.2.1",
    ),
    "docs/comparison.md": ("PressJet Beta 6 had the lower observed",),
    "docs/examples/index.md": ("by PressJet Beta 9 with its built-in fonts",),
    "docs/performance.md": (
        "bench/results/adaptive-0.2.1/", "PressJet 0.2.1 rendered a 500-item invoice",
        "used the 0.2.1 Linux x86_64", "On December 20, PressJet 0.2.1",
        "Published Beta 6 and Forme HTML 0.34.1", "1.56 s in Beta 12.",
        "static 0.1.1 Linux x86_64 musl binary", "Static 0.1.1 reached",
        "Static 0.1.1 rendered", "static 0.1.1 served", "Static 0.1.1 generated",
        "With 0.1.1, one FIFO worker", "PressJet 0.1.1 and Forme HTML 0.34.1",
        "PressJet WASM 0.1.1 and 100.1 ms", "On December 19, PressJet 0.1.1",
    ),
    "web/benchmarks/index.html": (
        "bench/results/adaptive-0.2.1", "used the 0.2.1 Linux x86_64", "PressJet 0.2.1 generated 500",
        "On December 20, 0.2.1 adaptive", "PressJet 0.2.1 alternated", "Worker count and reservation used 0.2.1",
        "candidate configuration on 0.2.1",
        "static 0.1.1 Linux x86_64 musl binary", "PressJet 0.1.1 generated 500",
        "On December 19, the static 0.1.1 release", "PressJet 0.1.1 alternated",
        "Worker count and reservation used 0.1.1", "candidate configuration on 0.1.1",
    ),
    "docs/typography.md": ("[Beta 9 text implementation]",),
    "docs/vs/forme.md": ("Paired trials with PressJet Beta 6 and Forme HTML 0.34.1",),
    "web/install.sh": ("macOS binaries start with v0.1.0-beta.9.",),
}


@dataclass(frozen=True)
class Version:
    number: str

    def __post_init__(self):
        if not RELEASE_VERSION.fullmatch(self.number):
            raise ValueError(f"Expected a PressJet release version, got {self.number}")

    @property
    def tag(self):
        return "v" + self.number

    @property
    def label(self):
        beta = self.number.partition("-beta.")[2]
        return f"Beta {beta}" if beta else self.number

    @property
    def python(self):
        return self.number.replace("-beta.", "b")


def versions(root):
    manifest = json.loads((root / MANIFEST).read_text())
    if set(manifest) != {"version", "image_digest", "helm_chart_version"}:
        raise ValueError(f"{MANIFEST} must contain version, image_digest and helm_chart_version")
    if not DIGEST.fullmatch(manifest["image_digest"]):
        raise ValueError(f"{MANIFEST} needs the published OCI image digest")
    if not re.fullmatch(VERSION, manifest["helm_chart_version"]):
        raise ValueError(f"{MANIFEST} needs the Helm chart's own version")
    build = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    return manifest, Version(manifest["version"]), Version(build)


def histories(root, published, source):
    headings = re.findall(r"^## (" + VERSION + r"(?:-beta\.\d+)?)$", (root / "CHANGELOG.md").read_text(), re.M)
    if published.number not in headings:
        raise ValueError(f"{MANIFEST} version {published.number} is missing from CHANGELOG.md")
    return {Version(heading) for heading in headings} | {published, source}


def current_text(path, text):
    if path == "docs/release-notes.md":
        # The lead and registry table are current. Versioned sections are release history.
        head, boundary, history = text.partition("\n## ")
        return head, boundary + history
    return text, ""


def historic(path, line):
    return any(context in line for context in HISTORICAL_LINES.get(path, ()))


def canonical_reference(token, version):
    normalized = token.lower()
    if normalized.startswith(("beta ", "beta_")):
        label = version.label
        if token == token.upper():
            label = label.upper()
        elif token == token.lower():
            label = label.lower()
        return label.replace(" ", "_") if "_" in token else label
    if re.search(r"b\d+$", token):
        return version.python
    return version.tag if token.startswith("v") else version.number


def project_references(line, known):
    for match in REFERENCE.finditer(line):
        token = match.group()
        # Stable versions elsewhere in guides can belong to other dependencies.
        if "-" in token or re.search(r"b\d+$", token) or token.lower().startswith("beta"):
            yield match
        elif token.removeprefix("v") in known:
            yield match


def update_text(path, text, version, known):
    body, history = current_text(path, text)

    def update(line):
        if historic(path, line):
            return line
        for match in reversed(list(project_references(line, known))):
            reference = canonical_reference(match.group(), version)
            # A shields.io badge splits its text on dashes, so it takes the label (Beta_3, 0.1.0).
            if line[:match.start()].endswith("shields.io/badge/Install-"):
                reference = version.label.replace(" ", "_")
            # A pip pin takes the Python spelling (0.1.0b3).
            elif line[:match.start()].endswith("=="):
                reference = version.python
            line = line[:match.start()] + reference + line[match.end():]
        return line

    return "".join(map(update, body.splitlines(keepends=True))) + history


def catalog_text(text, published, source):
    data = json.loads(text)
    previous = Version(data["githubTag"].removeprefix("v")).label
    data["githubTag"] = published.tag
    data["sourceVersion"] = source.number
    data["channels"][published.label] = (
        f"GitHub {published.tag} and matching server image, npm, PyPI {published.python}, crates.io and the Go module"
    )
    for feature in data["features"]:
        availability = feature["published"]
        # Carry forward published interfaces. A new release can override them in the catalog.
        if previous in availability:
            availability.setdefault(published.label, availability[previous])
    return json.dumps(data, ensure_ascii=False, indent=2) + "\n"


def single_replace(text, pattern, replacement, name):
    result, count = re.subn(pattern, replacement, text, flags=re.M)
    if count != 1:
        raise ValueError(f"{name}: expected one release field, found {count}")
    return result


def release_outputs(root):
    manifest, published, source = versions(root)
    known = {v.number for v in histories(root, published, source)}
    outputs = {}
    for names, version in ((INSTALL_FILES, published), (PACKAGE_READMES, source)):
        for name in names:
            path = root / name
            outputs[path] = update_text(name, path.read_text(), version, known)

    path = root / "deploy/helm/pressjet/Chart.yaml"
    outputs[path] = single_replace(outputs[path], r"^version: .+$",
                                   f'version: {manifest["helm_chart_version"]}', path.name)
    path = root / "deploy/vercel-signing-demo/Dockerfile"
    outputs[path] = single_replace(outputs[path], r"(?<=@)sha256:[0-9a-f]{64}(?= AS pressjet$)",
                                   manifest["image_digest"], path.name)
    path = root / "docs/release-notes.md"
    availability = published.label + (" prerelease" if "-beta." in published.number else "")
    outputs[path] = single_replace(
        outputs[path], r"^(\| GitHub binary and SDK archives, skill ZIP and release OCI image \| )[^|]+(\|)",
        lambda match: f"{match[1]}{availability} {match[2]}", path.name)
    path = root / CATALOG
    outputs[path] = catalog_text(path.read_text(), published, source)
    return outputs


def stale_references(root):
    """Catch old versions added outside generated fields in public pages and guides."""
    _, published, source = versions(root)
    known = {v.number for v in histories(root, published, source)}
    paths = subprocess.check_output(
        ["git", "ls-files", "-z", "--", "README.md", "docs", "web", "deploy", "examples", "plugins", "skills",
         *PACKAGE_READMES],
        cwd=root, text=True).split("\0")
    web_code = {".css", ".js", ".jsx", ".mjs", ".ts", ".tsx"}
    public_text = {".md", ".html", ".sh", ".json", ".yaml", ".yml"} | web_code
    for name in paths:
        path = root / name
        if (path.suffix not in public_text
                or name in {CATALOG, "docs/agents/plan.md", "docs/documentation-audit.md"}
                or not path.is_file()
                or name.startswith(("docs/legal/", "docs/product-delivery/", "docs/examples/files/"))
                or (name.startswith("web/assets/") and path.suffix not in web_code)):
            continue
        text, _ = current_text(name, path.read_text())
        version = source if name in PACKAGE_READMES else published
        for number, line in enumerate(text.splitlines(), 1):
            if historic(name, line):
                continue
            for match in project_references(line, known):
                token = match.group()
                if token != canonical_reference(token, version):
                    yield f"{name}:{number}: {token} should be {canonical_reference(token, version)}"
