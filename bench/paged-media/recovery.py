#!/usr/bin/env python3
"""Check that page, heap and timeout limits leave the HTTP worker pool usable."""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import time
from urllib.error import HTTPError
from urllib.request import Request, urlopen

from scale import fixture


def check(binary, mode, tuning, html, log):
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    url = f"http://127.0.0.1:{port}"
    env = {key: value for key, value in os.environ.items() if not key.startswith("PRESSJET_")}
    env.update(PRESSJET_AUTH="disabled", PRESSJET_HOST="127.0.0.1", PRESSJET_PORT=str(port),
               PRESSJET_MAX_NODES="250000", PRESSJET_MAX_PAGES="2000",
               PRESSJET_WORKERS="1", PRESSJET_CACHE_BYTES="0")
    env.update(tuning)

    def render(body):
        request = Request(url + "/v1/html", json.dumps({"version": 1, "html": body}).encode(),
                          headers={"Content-Type": "application/json"})
        try:
            with urlopen(request, timeout=20) as response:
                return response.status, "pdf" if response.read().startswith(b"%PDF-") else "invalid"
        except HTTPError as error:
            result = json.load(error)
            return error.code, result.get("code", result.get("type", ""))

    with log.open("wb") as output:
        server = subprocess.Popen([binary, "serve"], env=env, stdout=output, stderr=output)
        try:
            for _ in range(80):
                try:
                    with urlopen(url + "/health", timeout=1):
                        break
                except OSError:
                    if server.poll() is not None:
                        raise RuntimeError(f"Server exited. See {log}")
                    time.sleep(0.1)
            assert render("<h1>Warmup</h1>") == (200, "pdf")
            denied = render(html)
            recovered = render("<h1>Recovered</h1>")
        finally:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
    assert recovered == (200, "pdf"), (mode, denied, recovered)
    expected = {"page": (422,), "heap": (422, 502), "timeout": (504,)}
    assert denied[0] in expected[mode], (mode, denied)
    return {"probe": mode, "over_budget_status": denied[0], "problem": denied[1],
            "next_request": recovered[0]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda value: Path(value).resolve())
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    small = "".join(fixture(100, 500, 200))
    large = "".join(fixture(1000, 10000, 5000))
    cases = (("page", {"PRESSJET_MAX_PAGES": "20"}, small),
             ("heap", {"PRESSJET_WORKER_HEAP_MB": "64"}, large),
             ("timeout", {"PRESSJET_TIMEOUT_MS": "100"}, large))
    with (args.output / "recovery.jsonl").open("w") as report:
        for mode, tuning, source in cases:
            result = json.dumps(check(args.binary, mode, tuning, source, args.output / f"{mode}.log"))
            print(result, flush=True)
            print(result, file=report, flush=True)


if __name__ == "__main__":
    main()
