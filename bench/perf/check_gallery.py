"""Check gallery.py runs across builds with Poppler and report medians."""
import argparse
from collections import defaultdict
import hashlib
import json
from pathlib import Path
from statistics import median
import subprocess


def content(path):
    pdf = path.read_bytes()
    if hashlib.sha256(pdf).hexdigest() != path.stem:
        raise ValueError(f"wrong PDF for {path}")
    result = {}
    for command in (["pdftotext", "-layout", "-", "-"], ["pdftoppm", "-r", "96", "-"]):
        data = subprocess.check_output(command, input=pdf)
        if not data.strip():
            raise ValueError(f"empty content for {path}")
        result[command[0]] = hashlib.sha256(data).hexdigest()
    return result


def check(path, samples):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    groups = defaultdict(list)
    variants = defaultdict(set)
    invoices = defaultdict(set)
    for row in rows:
        case = row["case"]
        groups[case, row["build"]].append(row)
        invoices[case.removesuffix("-again")].add(row["small_sha256"])
        for source, outputs in row["variants"].items():
            variants[source].update(outputs)
    if any(len(values) != 1 for values in invoices.values()):
        raise ValueError("small PDF bytes differ")
    if len(variants) != 31 or len(rows) != 36:
        raise ValueError("incomplete gallery")
    results = {}
    for source, outputs in sorted(variants.items()):
        by_pdf = {digest: content(samples / (digest + ".pdf")) for digest in sorted(outputs)}
        if any(pair != next(iter(by_pdf.values())) for pair in by_pdf.values()):
            raise ValueError(f"content differs for {source}")
        results[source] = by_pdf
    summary = {}
    for case, size, small in [("service", 2000, 2000), ("gallery", 248, 0),
                              ("mixed", 2000, 1800), ("service-again", 2000, 2000)]:
        stats = summary[case] = {}
        for build in ("base", "final", "selective"):
            runs = groups[case, build]
            if len(runs) != 3 or any(r["count"] != size or r["below_8192"] != small or
                                    set(r["variants"]) != (set(variants) if small < size else set())
                                    for r in runs):
                raise ValueError(f"incomplete {case} {build}")
            stats[build] = {key: median(r[key] for r in runs) for key in
                            ("pdf_s", "p95_ms", "current_bytes", "anon_bytes")}
        stats["change_vs_base_pct"] = {
            k: round((v / stats["base"][k] - 1) * 100, 2) for k, v in stats["selective"].items()}
    return dict(total=sum(r["count"] for r in rows), summary=summary, gallery=results)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path)
    parser.add_argument("samples", type=Path)
    args = parser.parse_args()
    print(json.dumps(check(args.file, args.samples), indent=2))
