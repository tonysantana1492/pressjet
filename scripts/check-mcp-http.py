"""Launch the built HTTP server, exercise MCP, and inspect downloaded files with Poppler."""
import base64
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import selectors
import time
import subprocess
import sys
import tempfile
from urllib.error import HTTPError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(sys.argv[1]).resolve()
MODERN, LEGACY = "2026-07-28", "2025-11-25"
EXAMPLES = ROOT / "docs/agents/examples"
SOURCE = {k: json.loads((EXAMPLES / f"invoice.{k}.json").read_text()) for k in ("template", "data")}
KEY = "pj_sk_" + "a" * 40
OTHER = "pj_sk_" + "b" * 40
BROWSER = "pj_pk_" + "c" * 40
ORIGIN = "https://app.example.com"


def key(name, secret, **options):
    digest = hashlib.sha256(secret.encode()).hexdigest()
    return {"id": name, "hash": "sha256:" + digest, "kind": "publishable" if secret == BROWSER else "secret", **options}


def request(url, method, body=None, *, credential=KEY, headers=None, status=200):
    fields = {"Accept": "application/json, text/event-stream", "Content-Type": "application/json"}
    if credential:
        fields["Authorization"] = f"Bearer {credential}"
    req = Request(url, None if body is None else json.dumps(body).encode(), method=method,
                  headers={**fields, **(headers or {})})
    try:
        response = urlopen(req, timeout=15)
    except HTTPError as error:
        response = error
    with response:
        data = response.read()
        assert response.status == status, (method, url, response.status, data[:200])
        return data


def verify(url, folder, modern):
    endpoint = url + "/mcp"

    def rpc(method, params=None, *, notification=False, headers=None, **options):
        params = dict(params or {})
        fields = {}
        if modern:
            params["_meta"] = {"io.modelcontextprotocol/protocolVersion": MODERN,
                               "io.modelcontextprotocol/clientCapabilities": {}}
            fields.update({"Mcp-Method": method, "Mcp-Protocol-Version": MODERN})
            if method in ("tools/call", "resources/read"):
                fields["Mcp-Name"] = params.get("name", params.get("uri"))
        elif method != "initialize":
            fields["Mcp-Protocol-Version"] = LEGACY
        message = {"jsonrpc": "2.0", "method": method, "params": params}
        if not notification:
            message["id"] = 7
        raw = request(endpoint, "POST", message, headers={**fields, **(headers or {})}, **options)
        return json.loads(raw) if raw else None

    def call(name, arguments):
        reply = rpc("tools/call", {"name": name, "arguments": arguments})["result"]
        assert not reply.get("isError"), reply
        assert len(json.dumps(reply)) < 16384
        return reply

    if modern:
        assert rpc("server/discover")["result"]["supportedVersions"] == [MODERN, LEGACY]
        assert rpc("ping", headers={"Mcp-Method": "other"}, status=400)["error"]["code"] == -32020
        assert rpc("missing", status=404)["error"]["code"] == -32601
    else:
        init = rpc("initialize", {"protocolVersion": LEGACY, "capabilities": {},
                                  "clientInfo": {"name": "pressjet-test", "version": "1"}})
        assert init["result"]["protocolVersion"] == LEGACY
        assert rpc("notifications/initialized", notification=True, status=202) is None
    tools = {t["name"] for t in rpc("tools/list")["result"]["tools"]}
    assert tools == {"check_document","render_document","preview_pages","merge_pdfs","sign_pdf","authoring_guide"}
    report = call("check_document", SOURCE)["structuredContent"]
    assert report["ok"] and report["pageCount"] == 2
    assert "pagination" in call("authoring_guide", {})["structuredContent"]["topics"]
    malformed = rpc("tools/call", {"name":"render_document", "arguments":[]}, status=400)
    assert malformed["id"] == 7 and malformed["error"]["code"] == -32602
    rpc("ping", headers={"Accept":"application/json;q=0, text/event-stream"}, status=406)
    rendered = call("render_document", SOURCE)
    pdf = rendered["structuredContent"]
    assert rendered["content"][0]["type"] == "resource_link" and rendered["content"][0]["uri"] == pdf["uri"]
    assert request(url + pdf["downloadPath"], "HEAD") == b""
    output = folder / "invoice.pdf"
    output.write_bytes(request(url + pdf["downloadPath"], "GET"))
    assert len(output.read_bytes()) == pdf["bytes"]
    resource = rpc("resources/read", {"uri": pdf["uri"]})["result"]["contents"][0]
    assert base64.b64decode(resource["blob"], validate=True) == output.read_bytes()
    text = subprocess.check_output(["pdftotext", "-layout", output, "-"], text=True)
    assert len(text.rstrip("\f").split("\f")) == 2
    assert re.findall(r"(Inspection \d+)\s+(\$[\d,.]+)", text) == [
        (row["description"],row["amount"]) for row in SOURCE["data"]["items"]]
    assert "Total $600.00" in text.split("\f")[-2]
    preview = call("preview_pages", {"pdf":pdf["uri"], "firstPage":2, "scale":0.5})
    page = preview["structuredContent"]["pages"][0]
    assert page["page"] == 2 and preview["structuredContent"]["pageCount"] == 2
    assert request(url + page["downloadPath"], "GET").startswith(b"\x89PNG\r\n\x1a\n")
    merged = call("merge_pdfs", {"pdfs":[pdf["uri"],pdf["uri"]]})["structuredContent"]
    output.write_bytes(request(url + merged["downloadPath"], "GET"))
    assert re.search(r"^Pages:\s+4$", subprocess.check_output(["pdfinfo",output], text=True), re.M)
    # Compare a resource spanning several streaming base64 chunks to the raw download.
    large = call("merge_pdfs", {"pdfs":[pdf["uri"]]*16})["structuredContent"]
    raw = request(url + large["downloadPath"], "GET")
    assert len(raw) > 48 * 1024
    encoded = rpc("resources/read", {"uri":large["uri"]})["result"]["contents"][0]["blob"]
    assert base64.b64decode(encoded, validate=True) == raw
    signed = call("sign_pdf", {"pdf":pdf["uri"], "signature":{"name":"Test","reason":"CI",
        "signingTime":datetime.now(timezone.utc).isoformat(timespec="seconds")}})
    output.write_bytes(request(url + signed["structuredContent"]["downloadPath"], "GET"))
    assert "Signature is Valid" in subprocess.check_output(["pdfsig",output], text=True)

    request(url + pdf["downloadPath"], "GET", credential=None, status=401)
    request(url + pdf["downloadPath"], "GET", credential=OTHER, status=404)
    assert "error" in rpc("resources/read", {"uri":pdf["uri"]}, credential=OTHER)
    assert rpc("tools/call", {"name":"preview_pages","arguments":{"pdf":pdf["uri"]}}, credential=OTHER)["result"]["isError"]
    assert rpc("tools/call", {"name":"render_document","arguments":{"document":"invoice.json"}})["result"]["isError"]
    rpc("tools/list", credential=BROWSER, status=403)
    limited = rpc("tools/list", credential=BROWSER, headers={"Origin":ORIGIN})
    assert {t["name"] for t in limited["result"]["tools"]} == {"authoring_guide", "check_document"}
    rpc("tools/call", {"name":"render_document","arguments":SOURCE}, credential=BROWSER, headers={"Origin":ORIGIN}, status=403)
    rpc("tools/list", headers={"Origin":"https://unknown.example.com"}, status=403)
    request(endpoint, "OPTIONS", credential=None, headers={"Origin":ORIGIN}, status=204)
    request(endpoint, "OPTIONS", credential=None, headers={"Origin":"https://unknown.example.com"}, status=403)
    request(endpoint, "GET", status=405)


def listening_address(stream):
    # Key-file reload notifications may precede the listener announcement.
    # Read chunks directly so buffered lines cannot get stuck behind select().
    deadline = time.monotonic() + 30
    started = bytearray()
    with selectors.DefaultSelector() as selector:
        selector.register(stream, selectors.EVENT_READ)
        while (remaining := deadline - time.monotonic()) > 0:
            if not selector.select(remaining):
                break
            chunk = os.read(stream.fileno(), 4096)
            if not chunk:
                break
            started.extend(chunk)
            address = re.search(rb"listening on (127\.0\.0\.1:\d+)(?=\s)", started)
            if address:
                return address[1].decode("ascii")
            if len(started) > 65536:
                break
    raise AssertionError(f"Missing listener announcement: {started[-4096:]!r}")


with tempfile.TemporaryDirectory() as temp:
    # Resolved, because on macOS the temporary folder /var/... is a link to /private/var/...
    folder = Path(temp).resolve()
    keyfile = folder / "keys.json"
    # A key-file key signs only when its operations list `sign`.
    every = ["generate","draw","merge","preview","rasterize","sign","html","check","verify","template-render"]
    keyfile.write_text(json.dumps({"keys":[key("writer",KEY,operations=every),key("other",OTHER),
        key("browser", BROWSER, operations=["check"], allowedOrigins=[ORIGIN])]}))
    env = {k:v for k,v in os.environ.items() if not k.startswith("PRESSJET_")}
    env.update(PRESSJET_HOST="127.0.0.1",PRESSJET_PORT="0",PRESSJET_API_KEYS_FILE=str(keyfile),
               PRESSJET_WORKERS="1",PRESSJET_ACCESS_LOG="false",PRESSJET_SIGNING_P12_PASSPHRASE="pressjet-test",
               PRESSJET_SIGNING_P12_BASE64=base64.b64encode((ROOT/"spec/fixtures/test-signer.p12").read_bytes()).decode())
    with subprocess.Popen([BINARY,"serve"],env=env,stderr=subprocess.PIPE,text=True,start_new_session=True) as server:
        try:
            address = listening_address(server.stderr)
            for modern in (True, False):
                verify("http://" + address, folder, modern)
        finally:
            os.killpg(server.pid, signal.SIGTERM)
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(server.pid, signal.SIGKILL)
                server.wait()
                raise
print("HTTP MCP verified across both revisions, six tools, artifact downloads and credential isolation.")
