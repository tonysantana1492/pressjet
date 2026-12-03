"""Check that the artifacts built from a release tag will identify themselves consistently."""
import json
from pathlib import Path
import re
import sys
import tomllib

root = Path(__file__).resolve().parents[1]
cargo = tomllib.loads((root / "Cargo.toml").read_text())
workspace = cargo["workspace"]
if len(sys.argv) > 2:
    sys.exit("Usage: check-release.py [vVERSION]")
tag = sys.argv[1] if len(sys.argv) == 2 else "v" + workspace["package"]["version"]
match = re.fullmatch(r"v(\d+\.\d+\.\d+)(?:-beta\.([1-9]\d*))?", tag)
if not match:
    sys.exit(f"Unsupported release tag: {tag}")
version = tag[1:]
py_version = match[1] + ("b" + match[2] if match[2] else "")
wasm_lock = json.loads((root / "sdks/wasm/package-lock.json").read_text())
cargo_lock = tomllib.loads((root / "Cargo.lock").read_text())
locked = {p["name"]: p["version"] for p in cargo_lock["package"] if "source" not in p}
members = [tomllib.loads((root / member / "Cargo.toml").read_text())["package"]["name"]
           for member in workspace["members"]]
mcp = json.loads((root / "server.json").read_text())
checks = {
    "Cargo.lock": all(locked.get(name) == version for name in members),
    "Cargo path dependencies": all(dep["version"] == version for dep in workspace["dependencies"].values()
                                   if isinstance(dep, dict) and "path" in dep),
    "WASM package lock": wasm_lock["version"] == wasm_lock["packages"][""]["version"] == version,
    "MCP registry manifest": mcp["version"] == version and all(
        p["version"] == (py_version if p["registryType"] == "pypi" else version) for p in mcp["packages"]
    ),
    "Cargo": cargo["workspace"]["package"]["version"] == version,
    "Node": json.loads((root / "sdks/typescript/package.json").read_text())["version"] == version,
    "WASM": json.loads((root / "sdks/wasm/package.json").read_text())["version"] == version,
    "TypeScript": f'VERSION = "{version}"' in (root / "sdks/typescript/src/version.ts").read_text(),
    "Go": f'Version = "{version}"' in (root / "sdks/go/doc.go").read_text(),
    "PHP": f"VERSION = '{version}'" in (root / "sdks/php/src/Client.php").read_text(),
    "Python": f'__version__ = "{py_version}"' in (root / "sdks/python/src/pressjet/_version.py").read_text(),
}
if not all(checks.values()):
    sys.exit(f"{tag} differs from " + ", ".join(name for name, ok in checks.items() if not ok))
