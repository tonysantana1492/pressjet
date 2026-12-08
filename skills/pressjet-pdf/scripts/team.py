"""Run operator-defined reports in one private project, through a scheduled CLI or stdio MCP."""
import argparse
import asyncio
import fcntl
import hashlib
import http.client
import importlib.metadata
import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import urlsplit

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from pj_inputs import MAX_BYTES, config, keys

NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,99}")
DIGEST = re.compile("[0-9a-f]{64}")


def snapshot(root, filename, target, limit):
    """Open a single regular file relative to the fixed project. Never follow links."""
    if not isinstance(filename, str) or not NAME.fullmatch(filename):
        raise ValueError("Choose a file name inside the project")
    digest = hashlib.sha256()
    fd = os.open(root / filename, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    with os.fdopen(fd, "rb") as source, target.open("xb") as dest:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > limit:
            raise ValueError("Expected a bounded, unlinked regular file")
        while data := source.read(1024**2):
            if dest.tell() + len(data) > limit:
                raise ValueError("File exceeds snapshot limit")
            dest.write(data)
            digest.update(data)
        if info.st_mtime_ns != os.fstat(fd).st_mtime_ns or dest.tell() != info.st_size:
            raise ValueError("Source changed while taking snapshot. Retry.")
    return digest.hexdigest()


def digest_file(path):
    digest = hashlib.sha256()
    if path.is_symlink() or not path.is_file() or path.stat().st_nlink != 1:
        raise ValueError("Invalid cache artifact")
    with path.open("rb") as stream:
        while chunk := stream.read(1024**2):
            digest.update(chunk)
    return digest.hexdigest()


def artifacts(folder):
    return {p.name: digest_file(p) for p in folder.iterdir() if p.name != "manifest.json"}


def cached(folder, identity):
    private(folder)
    manifest = folder / "manifest.json"
    if manifest.is_symlink() or not manifest.is_file() or manifest.stat().st_size > 65536:
        return False
    try:
        stored = json.loads(manifest.read_bytes())
        expected = stored.pop("artifacts")
        stored.pop("job", None)
        return (stored == identity and "report.pdf" in expected and expected == artifacts(folder))
    except (ValueError, KeyError, TypeError, AttributeError):
        return False


def private(path):
    path.mkdir(mode=0o700, exist_ok=True)
    info = path.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError("Expected a private project state directory")
    return path


def check_run(cancel, deadline):
    if cancel.exists():
        raise ValueError("Report cancelled")
    if time.monotonic() >= deadline:
        raise ValueError("Report deadline reached")


def execute(command, work, cancel, deadline):
    env = {name: os.environ[name] for name in ("PATH", "HOME", "LANG", "PRESSJET_BINARY")
           if name in os.environ}
    env.update(TMPDIR=str(work), OPENBLAS_NUM_THREADS="1", POLARS_MAX_THREADS="2",
               OMP_NUM_THREADS="1")
    if sys.platform == "linux":
        # The helper sets limits before loading optional readers. Avoid preexec_fn in MCP threads.
        wrapper = """import resource, runpy, sys
for kind, cap in [(resource.RLIMIT_AS, 6 << 30), (resource.RLIMIT_FSIZE, 2 << 30),
                  (resource.RLIMIT_CPU, int(sys.argv[1]))]:
    _, hard = resource.getrlimit(kind)
    limit = cap if hard == resource.RLIM_INFINITY else min(cap, hard)
    resource.setrlimit(kind, (limit, limit))
sys.argv = sys.argv[2:]
runpy.run_path(sys.argv[0], run_name="__main__")
"""
        command = [*command[:2], "-c", wrapper, str(max(1, int(deadline-time.monotonic())+1)),
                   *command[2:]]
    with (work / "log").open("wb") as log:
        with subprocess.Popen(command, env=env, cwd=work, start_new_session=True,
                              stdout=log, stderr=log, stdin=subprocess.DEVNULL) as child:
            try:
                while child.poll() is None:
                    check_run(cancel, deadline)
                    time.sleep(0.1)
            finally:
                if child.poll() is None:
                    os.killpg(child.pid, signal.SIGKILL)
            if child.returncode:
                raise ValueError("Report failed. Validate the recipe and data with the local CLI.")


def durable(url, token, output, cancel, deadline):
    """Only the compiled, checked layout crosses the project boundary."""
    from pypdf import PdfReader
    endpoint = urlsplit(url)
    if (endpoint.path not in ("", "/") or not endpoint.hostname or endpoint.username
            or endpoint.query or endpoint.fragment):
        raise ValueError("Expected a jobs origin")
    if endpoint.scheme == "https":
        connection = http.client.HTTPSConnection
    elif endpoint.scheme == "http" and endpoint.hostname in ("127.0.0.1", "::1", "localhost"):
        connection = http.client.HTTPConnection
    else:
        raise ValueError("Use HTTPS or loopback for durable jobs")
    key = os.environ.get("PRESSJET_API_KEY")
    if not key:
        raise ValueError("Missing project API key")

    def request(path, body=None, limit=65536):
        check_run(cancel, deadline)
        headers = {"Authorization": "Bearer " + key}
        if body:
            headers.update({"Idempotency-Key": token, "Content-Type": "application/json"})
        client = connection(endpoint.hostname, endpoint.port, timeout=min(10, deadline-time.monotonic()))
        try:
            client.request("POST" if body else "GET", path, body, headers)
            response = client.getresponse()
            if response.status not in (200, 202):
                raise ValueError(f"Jobs API returned {response.status}")
            data = response.read(limit+1)
            if len(data) > limit:
                raise ValueError("Oversized response from jobs API")
            return data
        finally:
            client.close()

    layout = json.loads((output / "document.json").read_bytes())
    body = json.dumps({"version": 1, "layout": layout}, sort_keys=True,
                      separators=(",", ":")).encode()
    job = json.loads(request("/v1/generate/jobs", body))["id"]
    if not re.fullmatch(r"[A-Za-z0-9_-]{32}", job):
        raise ValueError("Invalid job id")
    path = "/v1/jobs/" + job
    while True:
        state = json.loads(request(path))["status"]
        if state == "succeeded":
            break
        if state not in ("queued", "running"):
            raise ValueError("Remote render failed")
        time.sleep(0.4)
    remote = output / "remote.pdf"
    remote.write_bytes(request(path + "/pdf", limit=32*1024**2))
    def pages(file):
        return [" ".join(page.extract_text().split()) for page in PdfReader(file).pages]
    local = output / "report.pdf"
    expected = pages(local)
    if not expected or not all(expected) or pages(remote) != expected:
        raise ValueError("Remote PDF disagrees with the checked local report")
    remote.replace(local)
    return job


class Project:
    def __init__(self, args):
        self.root = args.workspace.resolve(strict=True)
        self.state = private(self.root / ".pressjet-analytics")
        self.cli = str(Path(args.cli).absolute())
        self.url = args.jobs_url
        self.timeout = args.timeout
        self.days = args.days
        with tempfile.TemporaryDirectory(dir=self.state) as tmp:
            manifest = Path(tmp) / "reports.json"
            snapshot(self.root, "reports.json", manifest, 65536)
            data = config(manifest)
        keys(data, ("version", "reports"), ("reports",))
        self.reports = data["reports"]
        if not isinstance(self.reports, dict) or not 1 <= len(self.reports) <= 100:
            raise ValueError("Specify 1 to 100 reports")
        for name, spec in self.reports.items():
            if not NAME.fullmatch(name):
                raise ValueError("Invalid report name")
            keys(spec, ("input", "recipe", "lookup", "hourUTC"), ("input", "recipe"))
            hour = spec.get("hourUTC", 0)
            if type(hour) is not int or not 0 <= hour <= 23:
                raise ValueError("Invalid UTC hour")
            for field in ("input", "recipe", "lookup"):
                if field in spec and (not isinstance(spec[field], str) or not NAME.fullmatch(spec[field])):
                    raise ValueError("Manifest paths must be single file names")
        with Path(self.cli).open("rb") as binary:
            self.binary_digest = hashlib.file_digest(binary, "sha256").hexdigest()
        self.version = subprocess.check_output([self.cli, "--version"], timeout=10, text=True).strip()

    def folder(self, name):
        if name not in self.reports:
            raise ValueError("Unknown report")
        return private(self.state / name)

    def cancel(self, name):
        folder = self.folder(name)
        os.close(os.open(folder / "cancel", os.O_WRONLY | os.O_CREAT | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600))
        return {"status": "cancellationRequested"}

    def run(self, name, *, expire_only=False):
        folder = self.folder(name)
        fd = os.open(folder / "lock", os.O_WRONLY | os.O_CREAT | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
        with os.fdopen(fd, "a") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return {"status": "busy"}
            for stale in folder.glob("pending-*"):
                shutil.rmtree(stale)
            for item in folder.iterdir():
                if DIGEST.fullmatch(item.name) and item.stat().st_mtime < time.time()-86400*self.days:
                    shutil.rmtree(item)
            if expire_only:
                return {"status": "expiredChecked"}
            cancel = folder / "cancel"
            cancel.unlink(missing_ok=True)
            stage = Path(tempfile.mkdtemp(dir=folder, prefix="pending-"))
            try:
                return self.build(name, stage, cancel, time.monotonic()+self.timeout)
            finally:
                shutil.rmtree(stage)

    def build(self, name, work, cancel, deadline):
        spec = self.reports[name]
        identity = {"project": str(self.root), "report": name, "renderer": self.version,
                    "origin": self.url, "python": sys.version, "inputs": {}}
        # Team mode takes the native binary with its embedded fonts, not a package launcher.
        identity["binaryAndFonts"] = self.binary_digest
        if self.url:
            key = os.environ.get("PRESSJET_API_KEY")
            if not key:
                raise ValueError("Missing project API key")
            identity["credentialHash"] = hashlib.sha256(key.encode()).hexdigest()
        for package in ("duckdb", "polars", "scipy", "openpyxl", "numpy"):
            try:
                identity[package] = importlib.metadata.version(package)
            except importlib.metadata.PackageNotFoundError:
                pass
        for path in sorted(HERE.glob("*.py")):
            identity[path.name] = hashlib.sha256(path.read_bytes()).hexdigest()
        for field in ("input", "recipe", "lookup"):
            if field in spec:
                suffix = Path(spec[field]).suffix.lower()
                target = work / (field + suffix)
                identity["inputs"][field] = [suffix, snapshot(self.root, spec[field], target,
                                                            65536 if field == "recipe" else MAX_BYTES)]
        token = hashlib.sha256(json.dumps(identity, sort_keys=True).encode()).hexdigest()
        destination = work.parent / token
        check_run(cancel, deadline)
        if destination.is_symlink():
            raise ValueError("Invalid cache path")
        if destination.exists() and cached(destination, identity):
            return {"status": "cached", "directory": str(destination.relative_to(self.root))}
        if destination.exists():
            shutil.rmtree(destination)

        def staged(field):
            return work / (field + identity["inputs"][field][0])
        output = work / "result"
        command = [sys.executable, "-I", HERE / "analyze.py", staged("input"), "--recipe",
                   staged("recipe"), "--out", output, "--cli", self.cli]
        if "lookup" in spec:
            command.extend(["--lookup", staged("lookup")])
        execute(command, work, cancel, deadline)
        if self.url:
            identity["job"] = durable(self.url, token, output, cancel, deadline)
        identity["artifacts"] = artifacts(output)
        (output / "manifest.json").write_text(json.dumps(identity, indent=2))
        check_run(cancel, deadline)
        output.rename(destination)
        return {"status": "completed", "directory": str(destination.relative_to(self.root))}


def serve(project):
    from mcp.server.mcpserver import MCPServer
    server = MCPServer("PressJet Analytics")

    @server.tool()
    async def list_reports() -> list[str]:
        """List approved report names in this project."""
        return sorted(project.reports)

    @server.tool()
    async def run_report(name: str) -> dict:
        """Build one approved report and return its workspace-relative output directory."""
        if name not in project.reports:
            return {"status": "unknownReport"}
        return await asyncio.to_thread(project.run, name)

    @server.tool()
    async def cancel_report(name: str) -> dict:
        """Request cancellation of an active local build."""
        if name not in project.reports:
            return {"status": "unknownReport"}
        return project.cancel(name)

    server.run(transport="stdio")


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["run", "batch", "due", "cancel", "expire", "mcp"])
    parser.add_argument("--workspace", type=Path, required=True)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--name")
    parser.add_argument("--days", type=int, default=30)
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--jobs-url")
    args = parser.parse_args()
    if args.timeout < 1 or args.days < 1:
        parser.error("Provide positive timeout and retention")
    project = Project(args)
    if args.action == "mcp":
        serve(project)
        return
    if args.action in ("run", "cancel"):
        print(json.dumps(project.run(args.name) if args.action == "run" else project.cancel(args.name)))
        return
    hour = datetime.now(timezone.utc).hour
    failed = False
    for name, spec in project.reports.items():
        if args.action == "due" and spec.get("hourUTC") != hour:
            continue
        try:
            result = project.run(name, expire_only=args.action == "expire")
        except (OSError, ValueError, http.client.HTTPException) as exc:
            result = {"status": "failed", "reason": str(exc)}
            failed = True
        print(json.dumps({"name": name, **result}))
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
