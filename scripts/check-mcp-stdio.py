"""Exercise the actual stdio binary and independently inspect its files with Poppler."""
import base64
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(sys.argv[1]).resolve()
MODERN = "2026-07-28"
LEGACY = "2025-11-25"
META = {"io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientCapabilities": {}}


def verify(workspace, modern):
    env = os.environ.copy()
    env["PRESSJET_SIGNING_P12_BASE64"] = base64.b64encode(
        (ROOT / "spec/fixtures/test-signer.p12").read_bytes()).decode() if modern else ""
    env["PRESSJET_SIGNING_P12_PASSPHRASE"] = "pressjet-test"
    with subprocess.Popen([BINARY, "mcp", "--workspace", workspace], env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as server:
        seq = 0

        def send(message):
            server.stdin.write(json.dumps(message) + "\n")
            server.stdin.flush()

        def rpc(method, params=None, *, metadata=None):
            nonlocal seq
            seq += 1
            params = dict(params or {})
            if modern:
                params["_meta"] = META if metadata is None else metadata
            send({"jsonrpc": "2.0", "method": method, "id": seq, "params": params})
            result = json.loads(server.stdout.readline())
            assert result["jsonrpc"] == "2.0" and result["id"] == seq, result
            if modern and "result" in result:
                assert result["result"]["resultType"] == "complete", result
            return result

        def call(name, args, *, fails=False):
            result = rpc("tools/call", {"name": name, "arguments": args})["result"]
            assert result.get("isError", False) == fails, result
            if not fails:
                assert len(json.dumps(result)) < 16384
                return result["structuredContent"]

        try:
            if modern:
                assert rpc("server/discover")["result"]["supportedVersions"] == [MODERN, LEGACY]
                bad = rpc("ping", metadata={**META, "io.modelcontextprotocol/protocolVersion": "unknown"})
                assert bad["error"]["code"] == -32022 and MODERN in bad["error"]["data"]["supported"]
                assert rpc("tools/list", metadata={})["error"]["code"] == -32602
            else:
                assert "error" in rpc("tools/list")
                init = rpc("initialize", {"protocolVersion": LEGACY, "capabilities": {},
                                          "clientInfo": {"name": "pressjet-test", "version": "1"}})
                assert init["result"]["protocolVersion"] == LEGACY
                send({"jsonrpc": "2.0", "method": "notifications/initialized"})
            listing = rpc("tools/list")["result"]
            if modern:
                assert listing["ttlMs"] >= 0 and listing["cacheScope"] == "private"
            tools = {tool["name"] for tool in listing["tools"]}
            expected = {"check_document", "render_document", "merge_pdfs", "preview_pages", "authoring_guide"}
            assert tools == (expected | {"sign_pdf"} if modern else expected)
            assert "pagination" in call("authoring_guide", {})["topics"]
            assert call("authoring_guide", {"topic": "pagination"})["text"].startswith("## Pagination")
            assert rpc("tools/call", {"name": "missing"})["error"]["code"] == -32602

            source = {"template": "input/invoice.template.json", "data": "input/invoice.data.json"}
            report = call("check_document", source)
            assert report["ok"] and report["pageCount"] == 2, report
            assert call("check_document", {"document": "defects.json"})["diagnostics"]
            pdf = Path(call("render_document", source)["path"])
            assert pdf.parent == workspace and pdf.stat().st_mode & 0o077 == 0
            extracted = subprocess.check_output(["pdftotext", "-layout", pdf, "-"], text=True)
            data = json.loads((workspace / source["data"]).read_text())
            assert len(extracted.rstrip("\f").split("\f")) == 2
            assert re.findall(r"(Inspection \d+)\s+(\$[\d,.]+)", extracted) == [
                (row["description"], row["amount"]) for row in data["items"]]
            assert f'Total {data["total"]}' in extracted.split("\f")[-2]
            page = call("preview_pages", {"pdf": str(pdf), "firstPage": 2, "scale": 0.5})
            assert page["pageCount"] == 2 and [p["page"] for p in page["pages"]] == [2]
            assert Path(page["pages"][0]["path"]).read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
            merged = call("merge_pdfs", {"pdfs": [str(pdf), str(pdf)]})
            assert re.search(r"^Pages:\s+4$", subprocess.check_output(["pdfinfo", merged["path"]], text=True), re.M)
            if modern:
                signed = call("sign_pdf", {"pdf": str(pdf), "signature": {"name": "Test", "reason": "CI",
                                                                          "signingTime": "2026-11-29T12:00:00Z"}})
                signature = subprocess.check_output(["pdfsig", signed["path"]], text=True)
                assert "Signature is Valid" in signature, signature

            existing = set(workspace.iterdir())
            for args in [{"document": "../outside"}, {"document": "link"}, {**source, "other": True},
                         {"template": source["template"]}, {"document": "pipe"}, {"document": "large.json"}]:
                call("render_document", args, fails=True)
            call("preview_pages", {"pdf": str(pdf), "firstPage": 3}, fails=True)
            assert existing == set(workspace.iterdir())

            # Two tool calls may be outstanding while a ping is serviced by the reader.
            ids = ["first", "second", "ping"]
            for ident in ids:
                params = {"_meta": META} if modern else {}
                method = "ping" if ident == "ping" else "tools/call"
                if method == "tools/call":
                    params.update(name="check_document", arguments=source)
                send({"jsonrpc": "2.0", "id": ident, "method": method, "params": params})
            replies = [json.loads(server.stdout.readline()) for _ in ids]
            assert {reply["id"] for reply in replies} == set(ids)
            for reply in replies:
                if reply["id"] != "ping":
                    assert reply["result"]["structuredContent"]["pageCount"] == 2

            server.stdin.write("invalid\n" + " " * 65537 + "\n")
            server.stdin.flush()
            assert json.loads(server.stdout.readline())["error"]["code"] == -32700
            assert json.loads(server.stdout.readline())["error"]["code"] == -32600
            assert "result" in rpc("ping")
        finally:
            server.stdin.close()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
                raise
        assert server.returncode == 0 and not server.stdout.read()


with TemporaryDirectory() as temp:
    # On macOS the temporary folder is reached through the /var -> /private/var link; the server
    # reports resolved paths.
    folder = Path(temp).resolve()
    shutil.copytree(ROOT / "docs/agents/examples", folder / "input")
    shutil.copyfile(ROOT / "spec/fixtures/defects.document.json", folder / "defects.json")
    (folder / "link").symlink_to(ROOT / "spec/fixtures/invoice.document.json")
    os.mkfifo(folder / "pipe")
    with (folder / "large.json").open("wb") as sparse:
        sparse.truncate(32 * 1024 * 1024 + 1)
    for modern in (True, False):
        verify(folder, modern)
print("Both MCP revisions verified over stdio, including the multipage invoice and signed PDF.")
