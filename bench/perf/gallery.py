"""Replay local gallery examples through a disposable single-worker HTTP server.

From the repository root, after building sdks/typescript, pass the Docker
container name and its loopback origin. The server must use the two keys in
GALLERY_KEYS (comma separated), one worker, and no response cache.
"""
import argparse
import concurrent.futures
import hashlib
import http.client
import json
import os
from pathlib import Path
import statistics
import subprocess
import threading
import time
from urllib.parse import urlsplit

EXPAND = r"""
const fs = require("fs");
const {expandTemplate} = require("./sdks/typescript/dist/cjs/template.js");
const read = path => JSON.parse(fs.readFileSync(path));
function emit(name, template, data) {
    console.log(JSON.stringify([name, {version:1, layout:expandTemplate(template, data)}]));
}
for (const name of fs.readdirSync("templates").sort()) {
    const path = "templates/" + name + "/";
    if (fs.existsSync(path + "template.json"))
        emit(name, read(path + "template.json"), read(path + "data.json"));
}
const template = read("docs/agents/examples/invoice.template.json");
const data = read("docs/agents/examples/invoice.data.json");
for (let i = 0; i < 2000; i++) {
    const n = 1 + i % 6;
    const items = data.items.slice(0,n).map((item,j) => ({
        description:item.description + " / " + (10000+i),
        amount:"$" + (20+i%71+j) + ".00"
    }));
    emit("service-"+i, {...template}, {items,number:"INV-"+(10000+i),
        customer:["Café Sol","Müller","Northside","Peña"][i%4]+" "+(i+1),
        total:"$"+(n*(20+i%71)+n*(n-1)/2)+".00"});
}
"""


def corpus():
    expanded = subprocess.check_output(["node", "-e", EXPAND])
    gallery, invoices = [], []
    for line in expanded.splitlines():
        name, document = json.loads(line)
        body = json.dumps(document, ensure_ascii=False, separators=(",", ":")).encode()
        (invoices if name.startswith("service-") and name[8:].isdigit() else gallery).append(body)
    if len(invoices) != 2000 or not gallery:
        raise ValueError("incomplete corpus")
    return gallery, invoices


def measure(container, origin, cases, keys, samples_dir):
    pid = subprocess.check_output(["docker", "inspect", "-f", "{{.State.Pid}}", container], text=True).strip()
    group = Path("/sys/fs/cgroup") / Path(f"/proc/{pid}/cgroup").read_text().strip().split("0::/")[1]
    address = urlsplit(origin)
    local = threading.local()
    large = {}

    def request(job):
        index, body = job
        if not hasattr(local, "conn"):
            local.conn = http.client.HTTPConnection(address.hostname, address.port, timeout=60)
        start = time.perf_counter()
        local.conn.request("POST", "/v1/generate", body, {
            "Content-Type": "application/json", "Authorization": "Bearer " + keys[index % len(keys)]})
        response = local.conn.getresponse()
        pdf = response.read()
        latency = (time.perf_counter() - start) * 1000
        if response.status != 200 or not pdf.startswith(b"%PDF-") or not pdf.rstrip().endswith(b"%%EOF"):
            raise ValueError((index, response.status, pdf[:150]))
        digest = hashlib.sha256(pdf).digest()
        if len(body) >= 8192:
            large.setdefault(digest, pdf)
        return latency, digest

    samples = []
    stop = threading.Event()

    def sample():
        while True:
            stats = dict(line.split() for line in (group / "memory.stat").read_text().splitlines())
            samples.append((int(stats["anon"]), int((group / "memory.current").read_text())))
            if stop.wait(.01):
                return

    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        list(pool.map(request, enumerate(cases[:16])))
        monitor = threading.Thread(target=sample)
        monitor.start()
        try:
            start = time.perf_counter()
            timings, hashes = zip(*pool.map(request, enumerate(cases)))
            elapsed = time.perf_counter() - start
        finally:
            stop.set()
            monitor.join()
    # Retain every distinct large output for independent text and pixel checks.
    # Even the reference renderer can emit multiple encodings of a chart.
    variants = {}
    small = []
    for body, digest in zip(cases, hashes):
        if len(body) < 8192:
            small.append(digest)
        else:
            variants.setdefault(hashlib.sha256(body).hexdigest(), set()).add(digest.hex())
    if len(set(small)) != len(small):
        raise ValueError("duplicate service invoice")
    for digest, pdf in large.items():
        (samples_dir / (digest.hex() + ".pdf")).write_bytes(pdf)
    variants = {key: sorted(values) for key, values in variants.items()}
    return dict(variants=variants, small_sha256=hashlib.sha256(b"".join(small)).hexdigest(),
                count=len(cases), distinct=len(set(hashes)), below_8192=sum(len(b) < 8192 for b in cases),
                pdf_s=round(len(cases) / elapsed, 2), p50_ms=round(statistics.median(timings), 3),
                p95_ms=round(sorted(timings)[(len(cases)*95-1)//100], 3),
                anon_bytes=max(x for x, _ in samples), current_bytes=max(y for _, y in samples),
                sha256=hashlib.sha256(b"".join(hashes)).hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("container")
    parser.add_argument("origin")
    parser.add_argument("build")
    parser.add_argument("samples", type=Path)
    args = parser.parse_args()
    args.samples.mkdir(parents=True, exist_ok=True)
    tokens = os.environ["GALLERY_KEYS"].split(",")
    if len(set(tokens)) != 2 or len(tokens) != 2:
        parser.error("expected two distinct keys")
    gallery, invoices = corpus()
    mixed = [gallery[(i // 10) % len(gallery)] if i % 10 == 0 else doc for i, doc in enumerate(invoices)]
    for name, jobs, keys in [("service", invoices, tokens[:1]), ("gallery", gallery * 8, tokens),
                             ("mixed", mixed, tokens), ("service-again", invoices, tokens[:1])]:
        print(json.dumps(dict(build=args.build, case=name, **measure(args.container, args.origin, jobs, keys, args.samples))),
              flush=True)
