"""Check the packaged Linux worker with reuse disabled and enabled."""
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request


FLAG = "PRESSJET_RENDER_MODE"
OLD = "PRESSJET_EXPERIMENTAL_REUSE"


def run(binary, settings, expected):
    env = {k: v for k, v in os.environ.items() if not k.startswith("PRESSJET_")}
    key = "pj_sk_" + secrets.token_hex(24)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env.update(PRESSJET_API_KEY=key, PRESSJET_HOST="127.0.0.1", PRESSJET_PORT=str(port),
               PRESSJET_WORKERS="1", PRESSJET_CACHE_BYTES="0")
    env.update(settings)
    with tempfile.TemporaryFile() as log:
        process = subprocess.Popen([binary, "serve"], env=env, stderr=log)
        try:
            origin = f"http://127.0.0.1:{port}"
            for _ in range(100):
                if process.poll() is not None:
                    raise RuntimeError("unexpected exit")
                try:
                    with urllib.request.urlopen(origin + "/health", timeout=2):
                        break
                except OSError:
                    time.sleep(.05)
            else:
                raise TimeoutError("server did not become ready")
            data = json.dumps({"version": 1, "layout": json.loads(
                Path("spec/fixtures/invoice.document.json").read_text())}).encode()
            if len(data) >= 8192:
                raise ValueError("fixture exceeds the reuse threshold")
            request = urllib.request.Request(origin + "/v1/generate", data,
                                             {"Content-Type": "application/json", "Authorization": "Bearer " + key})
            with urllib.request.urlopen(request, timeout=5) as result:
                pdf = result.read()
            if not pdf.startswith(b"%PDF-"):
                raise ValueError("missing PDF")
            children = set()
            for path in Path(f"/proc/{process.pid}/task").glob("*/children"):
                children.update(path.read_text().split())
            if len(children) != 1:
                raise RuntimeError("expected one live worker")
            entries = Path(f"/proc/{children.pop()}/environ").read_bytes().split(b"\0")
            if f"{FLAG}={expected}".encode() not in entries:
                raise RuntimeError("worker activation differs from requested mode")
            if "--static-gnu" in sys.argv and b"GLIBC_TUNABLES=glibc.malloc.tcache_count=0" not in entries:
                raise RuntimeError("worker allocator differs from requested mode")
        finally:
            process.terminate()
            process.wait(timeout=10)
        log.seek(0)
        if f"pressjet: {expected} ".encode() not in log.read():
            raise RuntimeError("incorrect startup message")
        return pdf


if __name__ == "__main__":
    binary = sys.argv[1]
    for flag in (FLAG, OLD):
        bad = subprocess.run([binary, "serve"], env={flag: "typo"}, capture_output=True, timeout=5)
        if bad.returncode != 2 or flag.encode() not in bad.stderr:
            raise RuntimeError("invalid value was not rejected")
    cases = [
        ({}, "adaptive"), ({FLAG: "adaptive"}, "adaptive"), ({FLAG: "legacy"}, "legacy"),
        ({OLD: "false"}, "legacy"), ({OLD: "true"}, "adaptive"),
        ({FLAG: "legacy", OLD: "true"}, "legacy"), ({FLAG: "adaptive", OLD: "false"}, "adaptive"),
    ]
    if len({run(binary, settings, expected) for settings, expected in cases}) != 1:
        raise RuntimeError("mode changed PDF output")
    print("Default, explicit and compatibility modes matched. Invalid settings were rejected.")
