#!/usr/bin/env python3
"""Verify a workspace's audit chain and forward new entries to a collector via stdout."""
import argparse
import fcntl
import hashlib
import json
import os
import sys
from pathlib import Path
import tempfile
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

GENESIS = "0" * 64


class NoRedirects(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def verified_entries(page, project, position, previous):
    if page["project"] != project:
        raise ValueError("Workspace mismatch")
    collected = []
    for envelope in page["entries"]:
        entry = envelope["entry"]
        record = json.loads(entry)
        position += 1
        if (envelope["position"] != position or record["position"] != position
                or envelope["previousSha256"] != previous or record["project"] != project):
            raise ValueError("Audit cursor or previous hash does not match")
        expected = hashlib.sha256(bytes.fromhex(previous) + entry.encode("utf-8")).hexdigest()
        if envelope["sha256"] != expected:
            raise ValueError("Audit entry hash does not match")
        previous = expected
        collected.append({**record, "sha256":expected, "previousSha256":envelope["previousSha256"]})
    if page["after"] != position:
        raise ValueError("Audit cursor advanced without entries")
    checkpoint = page["checkpoint"]
    if checkpoint["position"] < position or (checkpoint["position"] == position and checkpoint["sha256"] != previous):
        raise ValueError("Audit checkpoint does not match")
    if checkpoint["position"] > position and not collected:
        raise ValueError("Audit chain has missing entries")
    return position, previous, collected


def save(path, state):
    with tempfile.NamedTemporaryFile(mode="w", dir=path.parent, prefix=path.name + ".", delete=False) as file:
        name = Path(file.name)
        try:
            json.dump(state, file)
            file.flush()
            os.fsync(file.fileno())
            name.replace(path)
        finally:
            name.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--origin", required=True)
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--checkpoint", required=True, type=Path)
    options = parser.parse_args()
    origin = urlsplit(options.origin)
    if (origin.username or origin.password or origin.query or origin.fragment
            or origin.path not in ("", "/") or not origin.hostname
            or (origin.scheme != "https" and not (
                origin.scheme == "http" and origin.hostname in ("127.0.0.1", "::1", "localhost")))):
        parser.error("Supply the HTTPS panel origin or a loopback HTTP test origin")
    key = os.getenv("PRESSJET_AUDIT_API_KEY")
    if not key:
        parser.error("Set PRESSJET_AUDIT_API_KEY")
    endpoint = options.origin.rstrip("/") + "/cloud/v1/security/audit"
    opener = build_opener(NoRedirects())
    try:
        fd = os.open(str(options.checkpoint) + ".lock", os.O_CREAT | os.O_WRONLY, 0o600)
        with os.fdopen(fd, "w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            state = json.loads(options.checkpoint.read_bytes()) if options.checkpoint.exists() else {
                "project":options.workspace, "position":0, "sha256":GENESIS,
            }
            if state["project"] != options.workspace:
                raise ValueError("Checkpoint belongs to a different workspace")
            while True:
                request = Request(endpoint + "?after=" + str(state["position"]),
                                  headers={"Authorization":"Bearer " + key})
                with opener.open(request, timeout=20) as response:
                    page = json.load(response)
                position, previous, entries = verified_entries(
                    page, options.workspace, state["position"], state["sha256"])
                for entry in entries:
                    print(json.dumps(entry, ensure_ascii=False))
                if entries:
                    sys.stdout.flush()
                    state = {"project":options.workspace, "position":position, "sha256":previous}
                    save(options.checkpoint, state)
                if position == page["checkpoint"]["position"]:
                    return
    except (OSError, KeyError, ValueError, HTTPError, URLError) as error:
        parser.exit(1, f"Audit export failed: {error}\n")


if __name__ == "__main__":
    main()
