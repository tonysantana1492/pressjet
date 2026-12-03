"""Check a paired, eight-client mixed workload against its latency and fidelity targets."""
import argparse
import json
from pathlib import Path
import statistics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("measurements", type=Path, nargs="+")
    parser.add_argument("--limit-ms", type=float, default=150)
    parser.add_argument("--rounds", type=int, default=12)
    args = parser.parse_args()
    if args.rounds < 1 or args.limit_ms <= 0:
        parser.error("rounds and limit must be positive")

    groups = {"baseline": [], "candidate": []}
    reference = None
    for path in args.measurements:
        for line in path.read_text().splitlines():
            row = json.loads(line)
            if row["clients"] != 8 or row["requests"] != 96:
                raise ValueError("Expected 96 requests from eight clients")
            hashes = row["pdf_sha256"]
            if set(hashes) != {"lease", "invoice"}:
                raise ValueError("Missing PDF digests")
            if reference is not None and hashes != reference:
                raise ValueError("PDF digests differ")
            reference = hashes
            groups[row["variant"]].append(row)

    summary = {}
    for variant, rows in groups.items():
        if sorted(r["round"] for r in rows) != list(range(1, args.rounds + 1)):
            raise ValueError(f"{variant} has missing or duplicate rounds")
        config = {(r["workers"], r["cpuset"], r["cpu_limit"], r["binary_sha256"], r.get("short_wait_ms", 0)) for r in rows}
        if len(config) != 1:
            raise ValueError(f"{variant} changed configuration between rounds")
        invoice = [r["invoice_p95_ms"] for r in rows]
        summary[variant] = dict(
            passed_rounds=sum(ms < args.limit_ms for ms in invoice),
            max_invoice_p95_ms=max(invoice),
            median_invoice_p95_ms=statistics.median(invoice),
            median_lease_p95_ms=statistics.median(r["lease_p95_ms"] for r in rows),
            median_pdfs_per_second=statistics.median(r["documents_per_second"] for r in rows),
        )

    print(json.dumps(summary, indent=2))
    before, after = summary["baseline"], summary["candidate"]
    if after["passed_rounds"] != args.rounds:
        raise SystemExit("The invoice p95 missed the target")
    if after["median_lease_p95_ms"] > before["median_lease_p95_ms"]:
        raise SystemExit("Lease p95 increased")
    if after["median_pdfs_per_second"] < before["median_pdfs_per_second"]:
        raise SystemExit("Throughput decreased")


if __name__ == "__main__":
    main()
