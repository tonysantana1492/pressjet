"""Linux RSS and latency gate. Each concurrency level starts a fresh server."""
import argparse
from pathlib import Path
from browser_load import measure, requests


def replay(folder):
    """Read a local corpus without logging or rewriting any request."""
    bodies = [path.read_bytes() for path in sorted(folder.glob("*.json"))]
    if len(set(bodies)) < 16:
        raise ValueError("Provide at least 16 distinct /v1/html request bodies")
    return [(False, bodies[i % len(bodies)]) for i in range(200)]


def main(binary, folder):
    jobs = replay(folder) if folder else requests()
    failed = False
    print("| Clients | Peak MiB | After MiB | Idle 30s MiB | Sequential p50 ms | PDFs/s |")
    print("|---:|---:|---:|---:|---:|---:|")
    for clients in (1, 2, 4, 8, 16):
        result = measure(binary, jobs, 5, memory=True, clients=clients, idle=30)
        peak, after, idle, latency, rate = (result[key] for key in (
            "peak_rss_mib", "after_rss_mib", "idle_rss_mib", "single_p50", "docs_s"))
        print(f"| {clients} | {peak:.2f} | {after:.2f} | {idle:.2f} | {latency:.2f} | {rate:.2f} |",
              flush=True)
        if clients == 8:
            failed = peak > 80 or idle > 40 or latency > 23 or rate < 70
    if failed:
        raise SystemExit("Eight-client memory or speed budget exceeded")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--requests", type=Path, help="Local directory of JSON /v1/html bodies")
    args = parser.parse_args()
    main(args.binary, args.requests)
