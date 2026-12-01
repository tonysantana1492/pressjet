"""Check that the artifacts built from a release tag will identify themselves consistently."""
import json
from pathlib import Path
import re
import sys
import tomllib

root = Path(__file__).resolve().parents[1]
tag = sys.argv[1]
match = re.fullmatch(r"v(\d+\.\d+\.\d+)(?:-beta\.([1-9]\d*))?", tag)
if not match:
    sys.exit(f"Unsupported release tag: {tag}")
version = tag[1:]
py_version = match[1] + ("b" + match[2] if match[2] else "")
cargo = tomllib.loads((root / "Cargo.toml").read_text())
checks = {
    "Cargo": cargo["workspace"]["package"]["version"] == version,
    "Node": json.loads((root / "sdks/typescript/package.json").read_text())["version"] == version,
    "WASM": json.loads((root / "sdks/wasm/package.json").read_text())["version"] == version,
    "TypeScript": f'VERSION = "{version}"' in (root / "sdks/typescript/src/version.ts").read_text(),
    "Go": f'Version = "{version}"' in (root / "sdks/go/doc.go").read_text(),
    "PHP": f"VERSION = '{version}'" in (root / "sdks/php/src/Client.php").read_text(),
    "Python": f'__version__ = "{py_version}"' in (root / "sdks/python/src/pressjet/_version.py").read_text(),
}
if not all(checks.values()):
    sys.exit("Tag differs from " + ", ".join(name for name, ok in checks.items() if not ok))
