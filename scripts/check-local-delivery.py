#!/usr/bin/env python3
"""Exercise the shipped CLI preview and local HTTP workflows."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import tempfile
import time
from urllib.error import HTTPError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
EXAMPLES = ROOT / "docs" / "agents" / "examples"
TEMPLATE = EXAMPLES / "invoice.template.json"
DATA = EXAMPLES / "invoice.data.json"


@contextlib.contextmanager
def launch(command, *, environment=None, cwd=None, origin_marker=None):
    with subprocess.Popen(command, env={**os.environ, **(environment or {})}, cwd=cwd,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as proc:
        try:
            if origin_marker:
                for line in proc.stderr:
                    if origin_marker in line:
                        yield "http://" + line.split(origin_marker, 1)[1].split()[0] + "/"
                        break
                else:
                    raise RuntimeError("Local worker did not report its address")
            else:
                yield proc.stdout.readline().strip().rstrip("/") + "/"
        finally:
            proc.terminate()
            proc.wait(timeout=30)


def fetch(url, *, key=None, method=None, body=None, expected=200):
    headers = {"Content-Type": "application/json"}
    if key:
        headers["Authorization"] = "Bearer " + key
    post = json.dumps(body).encode() if body is not None else None
    try:
        response = urlopen(Request(url, data=post, headers=headers, method=method), timeout=25)
    except HTTPError as error:
        response = error
    with response:
        content = response.read()
        assert response.status == expected, (url, response.status, content[:300])
        return dict(response.headers.items()), content


def poll(origin, condition, *, source=False):
    deadline = time.monotonic() + 20
    state = None
    while time.monotonic() < deadline:
        _, body = fetch(origin + ("status?source=1" if source else "status"))
        state = json.loads(body)
        if condition(state):
            return state
        time.sleep(0.1)
    raise AssertionError(state)


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("binary", type=Path)
    binary = str(args.parse_args().binary.resolve())
    key = secrets.token_hex(24)
    data = json.loads(DATA.read_bytes())
    expected = subprocess.check_output([binary, "template", "render", TEMPLATE, DATA, "-"])
    with launch([binary, "serve"], environment={
        "PRESSJET_HOST": "127.0.0.1", "PRESSJET_PORT": "0", "PRESSJET_WORKERS": "1",
        "PRESSJET_API_KEY": key, "PRESSJET_TEMPLATE_DIR": str(EXAMPLES),
    }, origin_marker=" listening on ") as origin:
        endpoint = origin + "v1/templates/invoice/render"
        headers, pdf = fetch(endpoint, key=key, body={"version": 1, "data": data})
        assert pdf == expected
        assert headers["pressjet-template-digest"] == hashlib.sha256(TEMPLATE.read_bytes()).hexdigest()
        fetch(endpoint, body={"version": 1, "data": data}, expected=401)
        fetch(endpoint, key=key, body={"version": 1, "data": []}, expected=400)
        fetch(endpoint, key=key, body={"version": 1, "data": {}}, expected=422)
        fetch(origin + "v1/templates/nope/render", key=key, body={}, expected=404)
        fetch(origin + "v1/templates/invoice%2fother/render", key=key, body={}, expected=404)
    print("HTTP invoice matched the CLI byte for byte")

    with tempfile.TemporaryDirectory(prefix="pressjet-local-check-") as path:
        folder = Path(path)
        template, values = folder / "invoice.template.json", folder / "invoice.data.json"
        template.write_bytes(TEMPLATE.read_bytes())
        values.write_bytes(DATA.read_bytes())
        with launch([binary, "dev", template, "--data", values], cwd=folder) as origin:
            initial = poll(origin, lambda state: state["pdfRevision"] is not None)
            fetch(origin, expected=200)
            fetch(origin.split("/", 3)[0] + "//" + origin.split("/")[2] + "/status", expected=404)
            _, pdf = fetch(origin + f"pdf/{initial['pdfRevision']}")
            assert pdf == expected
            values.write_text("{")
            invalid = poll(origin, lambda state: state["error"] is not None)
            assert invalid["pdfRevision"] == initial["pdfRevision"]
            values.write_bytes(DATA.read_bytes())
            repaired = poll(origin, lambda state: state["error"] is None and state["revision"] > invalid["revision"])
            assert repaired["pdfRevision"] > initial["pdfRevision"]
        print("CLI preview kept the last valid revision and recovered after repair")

        layout = folder / "anonymous.json"
        paragraph = {"type": "text", "properties": {}, "children": ["Repeated"]}
        contents = {"type": "document", "properties": {"title": "😀"}, "children": [
            {"type": "page", "properties": {}, "children": [paragraph, paragraph]},
        ]}
        layout.write_bytes(json.dumps({"version": 1, "layout": contents}, ensure_ascii=False, indent=2)
                           .replace("\n", "\r\n").encode())
        with launch([binary, "dev", layout, "--json"], cwd=folder) as origin:
            state = poll(origin, lambda state: state["pdfRevision"] is not None, source=True)
            assert state["source"]["sha256"] == hashlib.sha256(layout.read_bytes()).hexdigest()
            assert state["source"]["pointerPrefix"] == "/layout"
            first, second = state["source"]["fragments"]
            assert json.loads(fetch(origin + "status")[1])["source"] is None
            assert first["pointer"] == "/children/0/children/0"
            assert second["pointer"] == "/children/0/children/1"
            assert first["page"] == second["page"] == 1 and first["y"] < second["y"]
            layout.write_text("{")
            stale = poll(origin, lambda state: state["error"] is not None, source=True)
            assert stale["source"] is None and stale["pdfRevision"] == state["pdfRevision"]
        print("JSON preview traced duplicate anonymous declarations and identified stale revisions")

        console = ROOT / "services" / "local-console" / "app.py"
        settings = {"PRESSJET_BINARY": binary, "PRESSJET_CONSOLE_KEY": key,
                    "PRESSJET_CONSOLE_PORT": "0", "PRESSJET_CONSOLE_DB": str(folder / "console.sqlite3")}
        with launch(["python3", console], environment=settings) as origin:
            for project in ("billing", "other"):
                fetch(origin + "projects", key=key, body={"id": project}, expected=201)
            _, credential = fetch(origin + "projects/billing/keys", key=key, method="POST", expected=201)
            credential = json.loads(credential)
            target = origin + "projects/billing/templates/invoice"
            _, activated = fetch(target, key=key, body={"template": json.loads(TEMPLATE.read_bytes()), "sample": data})
            revision = json.loads(activated)["digest"]
            fetch(target, key=key, body={"template": {}, "sample": data}, expected=422)
            fetch(target, key=key, body={"digest": revision})
            render = origin + "render/billing/invoice"
            _, pdf = fetch(render, key=credential["key"], body=data)
            assert pdf == expected
            fetch(origin + "render/other/invoice", key=credential["key"], body=data, expected=401)
            fetch(render, key=credential["key"], body={}, expected=422)
            fetch(origin + "projects/billing/keys/" + credential["id"], key=key, method="DELETE")
            fetch(render, key=credential["key"], body=data, expected=401)
            _, active_key = fetch(origin + "projects/billing/keys", key=key, method="POST", expected=201)
            active_key = json.loads(active_key)["key"]
            backup = folder / "backup" / "restore.sqlite3"
            backup.parent.mkdir()
            with contextlib.closing(sqlite3.connect(settings["PRESSJET_CONSOLE_DB"])) as source:
                with contextlib.closing(sqlite3.connect(backup)) as destination:
                    source.backup(destination)
                    assert destination.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        with launch(["python3", console], environment=settings) as origin:
            _, log = fetch(origin + "projects/billing/usage", key=key)
            counters = json.loads(log)
            assert (counters["attempted"], counters["succeeded"], counters["failed"]) == (2, 1, 1)
        with launch(["python3", console], environment=settings | {"PRESSJET_CONSOLE_DB": str(backup)}) as origin:
            _, log = fetch(origin + "projects/billing/usage", key=key)
            assert json.loads(log) == counters
            fetch(origin + "render/billing/invoice", key=credential["key"], body=data, expected=401)
            fetch(origin + "render/other/invoice", key=active_key, body=data, expected=401)
            target = origin + "render/billing/invoice"
            headers, restored = fetch(target, key=active_key, body=data)
            assert restored == expected
            repeated, same_pdf = fetch(target, key=active_key, body=data)
            assert same_pdf == expected
            assert repeated["X-Request-Id"] != headers["X-Request-Id"]
            with contextlib.closing(sqlite3.connect(backup)) as database:
                database.execute(
                    "CREATE TRIGGER refused_usage BEFORE INSERT ON usage "
                    "BEGIN SELECT RAISE(ABORT, 'test write failure'); END"
                )
                database.commit()
            failed_write, pdf = fetch(target, key=active_key, body=data)
            assert pdf == expected and failed_write["X-PressJet-Usage"] == "incomplete"
            _, log = fetch(origin + "projects/billing/usage", key=key)
            assert json.loads(log)["attempted"] == counters["attempted"] + 2
        print("SQLite recovery preserved revisions, credentials and usage; a failed write was reported")


if __name__ == "__main__":
    main()
