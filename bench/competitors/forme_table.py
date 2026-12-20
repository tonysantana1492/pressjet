"""Update the website's benchmark tables from the measured requests."""

import argparse
import csv
import json
import math
import statistics
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ENGINES = {
    "pressjet-html": "PressJet native",
    "pressjet-wasm": "PressJet Node/WASM",
    "forme": "Forme Node/WASM",
}


def render(records, matched=False, engines=ENGINES, sizes=(1, 100, 500)):
    rows = []
    for size in sizes:
        for engine, label in engines.items():
            samples = [r for r in records if int(r["rows"]) == size and r["engine"] == engine]
            rounds = sorted(int(r["round"]) for r in samples)
            pages = {r["pages"] for r in samples}
            if rounds != list(range(1, 22)) or len(pages) != 1 or any(r["page_footers"] != "True" for r in samples):
                raise ValueError(f"Incomplete or inconsistent measurements for {engine} at {size} items")

            if matched and pages != {str((size + 19) // 20)}:
                raise ValueError(f"Unequal pagination at {size} items")

            def median(field):
                return statistics.median(float(r[field]) for r in samples)

            latency = sorted(float(r["latency_ms"]) for r in samples)
            p95 = latency[math.ceil(0.95 * len(latency)) - 1]
            cells = [size, label, pages.pop(), f"{median('latency_ms'):.2f}", f"{p95:.2f}",
                     f"{median('cpu_ms'):.2f}", f"{median('ram_peak_sampled_mib'):.1f}",
                     f"{median('pdf_bytes') / 1024:.1f}"]
            rows.append("              <tr>" + "".join(f"<td>{v}</td>" for v in cells) + "</tr>")
    return "\n".join(rows)


def render_latency_trials(records):
    output = []
    experiments = list(dict.fromkeys(row["experiment"] for row in records))
    for experiment in experiments:
        for variant in ("baseline", "candidate"):
            rows = [r for r in records if r["experiment"] == experiment and r["variant"] == variant]
            if sorted(r["round"] for r in rows) != list(range(1, 13)):
                raise ValueError(f"Incomplete latency trial for {experiment} / {variant}")
            if any(r["clients"] != 8 or r["requests"] != 96 for r in rows):
                raise ValueError("Unexpected mixed workload")
            if len({(r["workers"], r["cpu_limit"], r["short_wait_ms"]) for r in rows}) != 1:
                raise ValueError("Configuration changed during the trial")
            invoice = [r["invoice_p95_ms"] for r in rows]
            def median(field):
                return statistics.median(r[field] for r in rows)
            first = rows[0]
            cells = [experiment, variant, f"{first['cpu_limit']:g}", first["workers"],
                     first["short_wait_ms"], f"{sum(v < 150 for v in invoice)}/12",
                     f"{statistics.median(invoice):.1f}", f"{max(invoice):.1f}",
                     f"{median('lease_p95_ms'):.1f}", f"{median('documents_per_second'):.1f}",
                     f"{median('ram_peak_sampled_mib'):.1f}"]
            output.append("              <tr>" + "".join(f"<td>{v}</td>" for v in cells) + "</tr>")
    if not output or len({(r["pdf_sha256"]["invoice"], r["pdf_sha256"]["lease"]) for r in records}) != 1:
        raise ValueError("Mixed-load trials must produce identical documents")
    return "\n".join(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    path = ROOT / "web/benchmarks/index.html"
    html = path.read_text()
    updated = html
    assets = ROOT / "web/assets"
    tables = {}
    for table_id, filename in [("forme-measurements", "forme-http.csv"), ("forme-matched", "forme-matched.csv")]:
        with (assets / filename).open(newline="") as source:
            tables[table_id] = render(list(csv.DictReader(source)), matched=table_id == "forme-matched")
    with (assets / "pressjet-build-rerun.csv").open(newline="") as source:
        tables["pressjet-build-rerun"] = render(list(csv.DictReader(source)), sizes=(500,), engines={
            "pressjet-baseline-json": "Previous JSON",
            "pressjet": "Current JSON",
            "pressjet-baseline-html": "Previous HTML",
            "pressjet-html": "Current HTML",
        })

    load = [json.loads(line) for line in (assets / "pressjet-mixed.jsonl").read_text().splitlines()]
    labels = [
        ("workers", "shared-1", "Worker count", "1 shared"),
        ("workers", "shared-2", "Worker count", "2 shared"),
        ("workers", "shared-4", "Worker count", "4 shared"),
        ("reservation", "baseline", "Reservation", "1 shared"),
        ("reservation", "split", "Reservation", "1 per document type"),
        ("engine", "baseline", "Paragraph reuse", "Before, 1 worker"),
        ("engine", "candidate", "Paragraph reuse", "After, 1 worker"),
    ]
    load_rows = []
    expected_rounds = {"engine": 12, "reservation": 6, "workers": 6}
    if len(load) != sum(expected_rounds[e] for e, *_ in labels) or any(r["clients"] != 8 or r["requests"] != 96 for r in load):
        raise ValueError("Incomplete mixed-load measurements")
    for experiment, variant, trial, setup in labels:
        rows = [r for r in load if r["experiment"] == experiment and r["variant"] == variant]
        if sorted(r["round"] for r in rows) != list(range(1, expected_rounds[experiment] + 1)):
            raise ValueError(f"Incomplete {trial} trial for {setup}")
        def median(field):
            return statistics.median(r[field] for r in rows)
        cells = [trial, setup, f"{median('documents_per_second'):.1f}",
                 f"{median('invoice_p95_ms'):.1f}", f"{median('invoice_queue_p95_ms'):.1f}",
                 f"{median('lease_p95_ms'):.1f}", f"{median('cpu_ms') / 96:.1f}",
                 f"{median('ram_peak_sampled_mib'):.1f}"]
        load_rows.append("              <tr>" + "".join(f"<td>{v}</td>" for v in cells) + "</tr>")
    tables["pressjet-mixed"] = "\n".join(load_rows)
    invoice = [r["invoice_p95_ms"] for r in load if r["experiment"] == "engine" and r["variant"] == "candidate"]
    summary = (f"After enabling paragraph reuse, the invoice p95 was below 150 ms in "
               f"{sum(ms < 150 for ms in invoice)} of {len(invoice)} rounds. It ranged from "
               f"{min(invoice):.0f} to {max(invoice):.0f} ms. The leases in this workload repeat standard clauses.")
    head, body = updated.split('<p class="small" id="pressjet-mixed-summary">')
    _, tail = body.split("</p>", 1)
    updated = head + '<p class="small" id="pressjet-mixed-summary">' + summary + "</p>" + tail
    trials = [json.loads(line) for line in (assets / "pressjet-tail.jsonl").read_text().splitlines()]
    tables["pressjet-tail"] = render_latency_trials(trials)
    local = [json.loads(line) for line in (assets / "pressjet-tail-local.jsonl").read_text().splitlines()]
    verification = []
    pinned = {r["cpuset"] for r in trials if r["workers"] == 2 and r["short_wait_ms"] == 115}
    if len(pinned) != 1 or len(local) != 24:
        raise ValueError("Expected one pinned CPU and 24 local API samples")
    pinned_cpu, = pinned
    if not pinned_cpu.isdigit():
        raise ValueError("Expected a single logical CPU")
    for cpuset, label in [("", "With a one-CPU quota and unrestricted affinity"), (pinned_cpu, "Pinned to one logical CPU")]:
        rows = [r for r in local if r["cpuset"] == cpuset]
        if sorted(r["round"] for r in rows) != list(range(1, 13)) or any(
            r["clients"] != 8 or r["requests"] != 96 or r["workers"] != 2 or r["short_wait_ms"] != 115
            or r["cpu_limit"] != 1 or r["pdf_sha256"] != trials[0]["pdf_sha256"] for r in rows
        ):
            raise ValueError("Incomplete local API verification")
        invoice = [r["invoice_p95_ms"] for r in rows]
        verification.append(f"{label}, {sum(ms < 150 for ms in invoice)} of 12 rounds passed "
                            f"(worst invoice p95 {max(invoice):.1f} ms).")
    marker = '<p class="small" id="pressjet-local-tail">'
    head, body = updated.split(marker)
    _, tail = body.split("</p>", 1)
    updated = head + marker + "Local API, result cache enabled and every response freshly rendered. " + " ".join(verification) + "</p>" + tail
    browser = [json.loads(line) for line in (assets / "forme-chrome.jsonl").read_text().splitlines()]
    browser_rows = []
    for engine, label in [("pressjet", "PressJet WASM"), ("forme", "Forme WASM")]:
        samples = [row for row in browser if row["engine"] == engine]
        if sorted(row["trial"] for row in samples) != list(range(1, 10)) or any(len(row["warmMs"]) != 7 for row in samples):
            raise ValueError("Incomplete browser test")
        first = statistics.median(row["firstMs"] for row in samples)
        warm = statistics.median(ms for row in samples for ms in row["warmMs"])
        browser_rows.append(f"              <tr><td>{label}</td><td>{first:.1f}</td><td>{warm:.1f}</td></tr>")
    tables["forme-browser"] = "\n".join(browser_rows)
    for table_id, table in tables.items():
        marker = f'<tbody id="{table_id}">\n'
        head, body = updated.split(marker)
        old_rows, tail = body.split("</tbody>", 1)
        closing_indent = old_rows.split("\n")[-1]
        updated = head + marker + table + "\n" + closing_indent + "</tbody>" + tail
    if args.check:
        if html != updated:
            raise SystemExit("A site benchmark table differs from the measured requests")
    else:
        path.write_text(updated)


if __name__ == "__main__":
    main()
