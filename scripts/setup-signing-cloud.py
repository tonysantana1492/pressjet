#!/usr/bin/env python3
"""Prepare or run a local PressJet Cloud installation with private, persistent settings."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shutil
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]


def private(path, value):
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as stream:
        stream.write(value)


def initialize(options):
    path = options.directory.resolve()
    if path.exists() or not path.parent.is_dir():
        raise SystemExit("Choose a new setup directory under an existing parent.")
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", options.workspace):
        raise SystemExit("Use a workspace ID of 1 to 64 lowercase letters, digits, underscores or hyphens.")
    if not (1 <= options.port <= 65535 and 1 <= options.db_port <= 65535 and options.port != options.db_port):
        raise SystemExit("Choose distinct valid ports for the panel and PostgreSQL.")
    origin = options.origin or f"http://127.0.0.1:{options.port}"
    url = urlsplit(origin)
    if (url.scheme, url.hostname) != ("http", "127.0.0.1") and (url.scheme != "https" or not url.hostname):
        raise SystemExit("Use an HTTPS panel origin or the loopback address for a local test.")
    if url.path or url.query or url.fragment or url.username is not None:
        raise SystemExit("Enter an origin without a path, query or credentials.")
    if url.scheme == "https" and not options.signing_p12:
        raise SystemExit("Provide your deployment seal with --signing-p12 for an HTTPS installation.")
    seal = (options.signing_p12 or ROOT / "spec/fixtures/test-signer.p12").read_bytes()
    password = os.environ.get("PRESSJET_SIGNING_P12_PASSPHRASE") if options.signing_p12 else "pressjet-test"
    if not password:
        raise SystemExit("Set PRESSJET_SIGNING_P12_PASSPHRASE in the initializer environment.")
    database_password = secrets.token_hex(24)
    key = "pj_sk_" + secrets.token_urlsafe(32)
    path.mkdir(mode=0o700)
    try:
        templates = path / "templates"
        templates.mkdir(mode=0o700)
        shutil.copyfile(ROOT / "examples/signing/servicio.template.json", templates / "servicio.template.json")
        common = {
            "PRESSJET_SIGNING_DATABASE_URL": (
                f"host=127.0.0.1 port={options.db_port} user=pressjet dbname=pressjet_cloud password={database_password}"
            ),
            "PRESSJET_SIGNING_LINK_SECRET": secrets.token_urlsafe(32),
            "PRESSJET_WORKERS": "2",
        }
        api = common | {
            "PRESSJET_PORT": str(options.port),
            "PRESSJET_SIGNING_PANEL_ORIGIN": origin,
            "PRESSJET_SIGNING_ORIGIN": origin,
            "PRESSJET_TEMPLATE_DIR": str(templates),
            "PRESSJET_API_KEYS_FILE": str(path / "keys.json"),
            "PRESSJET_SIGNING_PROJECTS": json.dumps({"bootstrap": {
                "project": options.workspace, "templates": ["servicio"], "teamAdmin": True,
                "organizationAdmin": True,
            }}),
        }
        worker = common | {
            "PRESSJET_SIGNING_P12_BASE64": base64.b64encode(seal).decode("ascii"),
            "PRESSJET_SIGNING_P12_PASSPHRASE": password,
        }
        private(path / "keys.json", json.dumps({"keys": [{
            "id": "bootstrap", "hash": "sha256:" + hashlib.sha256(key.encode()).hexdigest()
        }]}, indent=2) + "\n")
        private(path / "owner.key", key + "\n")
        private(path / "postgres.env",
                f"POSTGRES_USER=pressjet\nPOSTGRES_DB=pressjet_cloud\nPOSTGRES_PASSWORD={database_password}\n")
        private(path / "installation.json", json.dumps({
            "origin": origin, "databasePort": options.db_port, "serve": api, "worker": worker,
        }, indent=2) + "\n")
    except (OSError, ValueError):
        shutil.rmtree(path)
        raise
    print(f"Private installation files created in {path}")
    print(f"Start PostgreSQL on loopback port {options.db_port} with postgres.env and a persistent volume.")
    print(f"Run this script's start command for serve and worker. Open {origin}, then use owner.key to enter the panel.")
    print("See docs/cloud.md for reverse proxy, SMTP, backup and release steps.")


def start(options):
    record = json.loads((options.directory / "installation.json").read_text())
    binary = shutil.which(options.binary)
    if binary is None:
        raise SystemExit("Install PressJet or pass the executable path with --binary.")
    mode = options.mode
    environment = os.environ | record["serve" if mode == "mail" else mode]
    if mode == "mail" and environment.get("PRESSJET_SIGNING_EMAIL") != "smtp":
        raise SystemExit("Configure SMTP in the current environment before starting the mail worker.")
    os.execve(binary, [binary, "signing", mode], environment)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    init = commands.add_parser("init")
    init.add_argument("directory", type=Path)
    init.add_argument("--workspace", default="workspace")
    init.add_argument("--port", type=int, default=8091)
    init.add_argument("--db-port", type=int, default=55432)
    init.add_argument("--origin")
    init.add_argument("--signing-p12", type=Path)
    run = commands.add_parser("start")
    run.add_argument("directory", type=Path)
    run.add_argument("mode", choices=("serve", "worker", "mail"))
    run.add_argument("--binary", default="pressjet")
    arguments = parser.parse_args()
    (initialize if arguments.command == "init" else start)(arguments)
