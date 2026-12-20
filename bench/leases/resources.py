"""Time, CPU and memory of moving the leases off Gotenberg: the same print HTML through Chromium
(Gotenberg) and through Pressjet, and the native JSON through Pressjet.

Each service runs in its own container with one pinned logical CPU and 1 GiB. One client sends the
requests one after another, alternating the order of the three paths each round, after a warm-up.
CPU time and the sampled memory peak come from the container's cgroup v2 counters; the page count
of each PDF is checked against Chromium's.

    python3 bench/leases/resources.py --binary target/static/release/pressjet --cpu 2
"""

import argparse
import csv
import http.client
import json
import os
import secrets
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from bench import multipart  # noqa: E402
from cgroup_metrics import Sample, container_group  # noqa: E402

LEASES = ["notice", "addendum", "lease10", "lease20", "lease50"]
PATHS = ["gotenberg-html", "pressjet-html", "pressjet-json"]
PRESSJET = ("pj-lease-pressjet", 18990)
GOTENBERG = ("pj-lease-gotenberg", 18991)


def start(cpu: str, binary: Path, key: str, pressjet_image: str, gotenberg_image: str) -> None:
    limits = ["--cpuset-cpus", cpu, "--cpus", "1", "--memory", "1g", "--memory-swap", "1g"]
    subprocess.run(["docker", "rm", "-f", PRESSJET[0], GOTENBERG[0]], capture_output=True)
    subprocess.run(["docker", "run", "-d", "--name", PRESSJET[0], *limits, "-p", f"127.0.0.1:{PRESSJET[1]}:8080",
                    "-e", "PRESSJET_EXPERIMENTAL_REUSE", "-e", f"PRESSJET_API_KEY={key}", "-e", "PRESSJET_CACHE_BYTES=0", "-e", "PRESSJET_WORKERS=1",
                    "-e", "PRESSJET_ACCESS_LOG=false", "-v", f"{binary.resolve()}:/usr/local/bin/pressjet:ro",
                    pressjet_image], check=True, capture_output=True)
    subprocess.run(["docker", "run", "-d", "--name", GOTENBERG[0], *limits, "-p", f"127.0.0.1:{GOTENBERG[1]}:3000",
                    gotenberg_image], check=True, capture_output=True)

    for name, port, path in [(*PRESSJET, "/health"), (*GOTENBERG, "/health")]:
        for _ in range(120):
            try:
                connection = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
                connection.request("GET", path)
                if connection.getresponse().status == 200:
                    break
            except OSError:
                pass
            time.sleep(0.5)
        else:
            raise RuntimeError(f"{name} did not become healthy")


def request(path: str, html: str, native: bytes, key: str) -> tuple[str, int, str, bytes, dict]:
    if path == "gotenberg-html":
        body, content_type = multipart({"index.html": html}, {"preferCssPageSize": "true", "printBackground": "true"})
        return GOTENBERG[0], GOTENBERG[1], "/forms/chromium/convert/html", body, {"Content-Type": content_type}

    headers = {"Authorization": f"Bearer {key}", "Content-Type": "application/json"}

    if path == "pressjet-html":
        return PRESSJET[0], PRESSJET[1], "/v1/html", json.dumps({"version": 1, "html": html}).encode(), headers

    return PRESSJET[0], PRESSJET[1], "/v1/generate", native, headers


def pages(pdf: bytes) -> int:
    with tempfile.NamedTemporaryFile(suffix=".pdf") as file:
        file.write(pdf)
        file.flush()
        info = subprocess.run(["pdfinfo", file.name], capture_output=True, text=True, check=True).stdout

    return int(next(line.split()[-1] for line in info.splitlines() if line.startswith("Pages:")))


def measure(path, html, native, key, groups):
    container, port, target, body, headers = request(path, html, native, key)
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=300)

    with Sample(groups[container]) as sample:
        connection.request("POST", target, body=body, headers=headers)
        response = connection.getresponse()
        data = response.read()

    if response.status != 200:
        raise RuntimeError(f"{path}: HTTP {response.status}: {data[:300]!r}")

    return {"ms": round(sample.elapsed_ms, 2), **sample.metrics(), "pages": pages(data), "bytes": len(data)}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", type=Path, default=Path("target/static/release/pressjet"))
    parser.add_argument("--cpu", default=os.environ.get("BENCH_CPU", "2"), help="the logical CPU both containers share")
    parser.add_argument("--runs", type=int, default=7, help="measured requests per lease and path")
    parser.add_argument("--pressjet-image", default="pressjet:leases-check", help="any Pressjet image; the binary is mounted over its own")
    parser.add_argument("--gotenberg-image", default="pj-gotenberg-archivo:latest", help="Gotenberg 8.39 with Archivo installed")
    parser.add_argument("--out", type=Path, default=HERE / "results")
    options = parser.parse_args()

    key = secrets.token_hex(32)
    work = Path(tempfile.mkdtemp(prefix="pj-lease-resources-"))
    subprocess.run([sys.executable, str(HERE / "build.py"), str(work)], check=True)
    reference_pages = {name: pages((HERE / "reference" / f"{name}.pdf").read_bytes()) for name in LEASES}

    start(options.cpu, options.binary, key, options.pressjet_image, options.gotenberg_image)
    groups = {name: container_group(name) for name in (PRESSJET[0], GOTENBERG[0])}
    rows = []

    try:
        for name in LEASES:
            html = (work / f"{name}.html").read_text(encoding="utf-8")
            native = (work / f"{name}.json").read_bytes()

            for path in PATHS:
                measure(path, html, native, key, groups)

            for run in range(1, options.runs + 1):
                order = PATHS if run % 2 else list(reversed(PATHS))

                for path in order:
                    result = measure(path, html, native, key, groups)
                    rows.append({"lease": name, "path": path, "run": run, "chromiumPages": reference_pages[name], **result})
                    print(f"{name:9} {path:15} #{run}  {result['ms']:9.1f} ms  cpu {result['cpu_ms']:9.1f} ms"
                          f"  peak {result['ram_peak_sampled_mib']:7.1f} MiB  {result['pages']} pages", flush=True)
    finally:
        subprocess.run(["docker", "rm", "-f", PRESSJET[0], GOTENBERG[0]], capture_output=True)

    options.out.mkdir(parents=True, exist_ok=True)

    with open(options.out / "resources.csv", "w", newline="") as file:
        writer = csv.DictWriter(file, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)

    summary = []

    for name in LEASES:
        for path in PATHS:
            cell = [row for row in rows if row["lease"] == name and row["path"] == path]
            times = sorted(row["ms"] for row in cell)
            summary.append({
                "lease": name, "path": path, "pages": cell[0]["pages"], "chromiumPages": cell[0]["chromiumPages"],
                "medianMs": round(statistics.median(times), 2),
                "p95Ms": round(times[min(len(times) - 1, round(0.95 * (len(times) - 1)))], 2),
                "medianCpuMs": round(statistics.median(row["cpu_ms"] for row in cell), 2),
                "medianPeakMiB": round(statistics.median(row["ram_peak_sampled_mib"] for row in cell), 2),
                "medianBytes": int(statistics.median(row["bytes"] for row in cell)),
            })

    with open(options.out / "resources-summary.csv", "w", newline="") as file:
        writer = csv.DictWriter(file, fieldnames=list(summary[0]))
        writer.writeheader()
        writer.writerows(summary)

    print(json.dumps(summary, indent=1))

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
