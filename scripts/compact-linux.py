#!/usr/bin/env python3
"""Relink a Linux release with frequently used functions on adjacent pages.

Run on x86-64 Linux with glibc 2.36+, Python 3.12+, Rust LLD and Valgrind.
Group code pages and pack relative relocations. Training uses loopback and local data.
"""
import argparse
import http.client
import json
import os
import platform
from pathlib import Path
import secrets
import socket
import struct
import subprocess
import sys
import tarfile
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "bench/fidelity"))
from browser_load import requests


def train(binary, directory):
    # A local invoice exercises the entire HTML pipeline, font selection,
    # table layout, pagination and output without sending data off the host.
    doc = json.loads(requests()[0][1])
    doc["html"] += '<p><input type=checkbox checked><input type=radio></p><pre>One\tTwo</pre>'
    doc["options"] = dict(format="letter", printBackground=True, displayHeaderFooter=True,
                          footerTemplate='Page <span class="pageNumber"></span>',
                          margin=dict(bottom="1in"))
    body = json.dumps(doc).encode()
    env = {k: v for k, v in os.environ.items() if not k.startswith("PRESSJET_")}
    key = secrets.token_hex(32)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env.update(PRESSJET_PORT=str(port), PRESSJET_HOST="127.0.0.1", PRESSJET_API_KEY=key,
               PRESSJET_WORKERS="1", PRESSJET_CACHE_BYTES="0", PRESSJET_RENDER_TIMEOUT_MS="90000")
    def profile(name):
        return ["valgrind", "--quiet", "--tool=callgrind", "--trace-children=no",
                "--compress-strings=no", "--demangle=no",
                f"--callgrind-out-file={directory / name}", str(binary)]

    with subprocess.Popen(profile("http"), env=env, stdout=subprocess.DEVNULL) as server:
        try:
            for _ in range(900):
                if server.poll() is not None:
                    raise RuntimeError("Training service exited")
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=1):
                        break
                except OSError:
                    time.sleep(.1)
            else:
                raise TimeoutError("Training service did not start")
            client = http.client.HTTPConnection("127.0.0.1", port, timeout=100)
            try:
                client.request("POST", "/v1/html", body, {"Content-Type": "application/json",
                                                         "Authorization": "Bearer " + key})
                response = client.getresponse()
                if response.status != 200 or not response.read().startswith(b"%PDF"):
                    raise RuntimeError("Invoice failed in HTTP training")
            finally:
                client.close()
        finally:
            server.terminate()

    # The same unsigned HTML frame as protocol::read_job. Profile separately
    # because the service can kill idle workers before Callgrind flushes.
    frame = struct.pack("<B4QB16xI", 7, 1000, 50000000, 20000, 40000000, 0, len(body))
    pdf = subprocess.check_output(profile("worker") + ["worker"], input=frame + body + bytes(5),
                                  env=env, timeout=120)
    if b"%PDF-" not in pdf[:128]:
        raise RuntimeError("Invoice failed in worker training")

    def symbols(name):
        result = {line[3:] for line in (directory / name).read_text(errors="replace").splitlines()
                  if line.startswith("fn=_R")}
        if not result:
            raise RuntimeError(f"No Rust symbols in {name} profile")
        return result

    return symbols("http"), symbols("worker")


def relink(directory, output, linker):
    arguments = (directory / "response.txt").read_text().splitlines()
    profile = directory / "profile.rsp"
    profile.write_text("\n".join(arg for arg in arguments if arg not in ("-s", "--strip-all")) + "\n")
    binary = directory / "training"
    subprocess.run([*linker, "@profile.rsp", "-o", binary], cwd=directory, check=True)
    http, worker = train(binary, directory)
    # Keep shared code between the two sets so both processes get locality.
    groups = http - worker, http & worker, worker - http
    (directory / "order").write_text("".join(s + "\n" for g in groups for s in sorted(g)))
    subprocess.run([*linker, "@response.txt", "--symbol-ordering-file=order",
                    "--no-warn-symbol-ordering", "-z", "pack-relative-relocs", "-o", output.resolve()], cwd=directory, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/pressjet-compact")
    args = parser.parse_args()
    libc, version = platform.libc_ver()
    if (platform.machine() != "x86_64" or libc != "glibc"
            or tuple(map(int, version.split(".")[:2])) < (2, 36)):
        parser.error("This build requires x86-64 Linux and glibc 2.36 or newer")
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    host = next(line.split()[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
    linker = sysroot / "lib/rustlib" / host / "bin/rust-lld"
    with tempfile.TemporaryDirectory() as temp:
        archive = Path(temp) / "link.tar"
        subprocess.run(["cargo", "rustc", "--locked", "--release", "-p", "pressjet-server",
                        "--bin", "pressjet", "--", f"-Clink-arg=-Wl,--reproduce={archive}"],
                       cwd=ROOT, check=True)
        with tarfile.open(archive) as inputs:
            inputs.extractall(temp, filter="data")
        relink(Path(temp) / "link", args.output, [linker, "-flavor", "gnu"])


if __name__ == "__main__":
    main()
