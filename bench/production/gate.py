"""Evaluate raw artifacts independently of the server runner."""
import csv
import json
import math
from pathlib import Path
from statistics import median
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "perf"))
from allocator import CASES

BUILDS = ("base", "final", "selective")
COUNTS = (1, 2, 4, 8)
PHASES = ("fidelity", "gallery", "memory", "documents", "competition", "queues",
          "features", "scale", "paged", "runtimes", "engine")


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def positive(value):
    require(type(value) in (int, float) and math.isfinite(value) and value > 0, f"invalid metric {value}")
    return value


def lines(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def windows(path, seconds):
    data = lines(path)
    require([r["window"] for r in data] == list(range(1, seconds // 5 + 1)), f"incomplete {path.name}")
    require(all(4.99 <= r["elapsed"] <= 5.5 for r in data), f"invalid intervals in {path.name}")
    rates = [positive(r["completed"]) / r["elapsed"] for r in data]
    return dict(pdf_s=sum(r["completed"] for r in data) / sum(r["elapsed"] for r in data),
                minimum=min(rates), below=sum(rate < 900 for rate in rates),
                **{key: max(positive(r[key]) for r in data) for key in ("anon_bytes", "current_bytes")})


class Gate:
    def __init__(self, root):
        self.root = root
        self.failures = []
        self.errors = []
        self.metrics = {}
        self.warnings = []

    def check(self, condition, reason):
        if not condition:
            self.failures.append(reason)

    def ratio(self, label, candidate, base, limit=1.10):
        ratio = positive(candidate) / positive(base)
        self.metrics[label] = round((ratio - 1) * 100, 3)
        self.check(ratio <= limit, f"{label} {ratio-1:+.2%} > {limit-1:.0%}")

    def load(self, count, workload, seconds):
        label = f"{workload}-{count}"
        results = {b: windows(self.root / f"{label}-{b}.jsonl", seconds) for b in BUILDS}
        self.metrics[label] = results
        candidate = results["selective"]
        self.check(not candidate["below"], f"{label} minimum {candidate['minimum']:.2f} < 900 PDFs/s")
        for key in ("anon_bytes", "current_bytes"):
            self.ratio(f"{label} {key}", candidate[key], results["base"][key])

    def workers(self):
        data = json.loads((self.root / "workers.json").read_text())
        require(data["passes"] >= 3 and not any(data["failures"].values()), "worker passes failed")
        for case in CASES:
            for key in ("peak_anon_kib", "peak_kib"):
                values = {}
                for b in BUILDS:
                    samples = data["variants"][b][case]["passes"]
                    require(len(samples) == data["passes"], f"incomplete worker {case}")
                    values[b] = median(positive(r[key]) for r in samples)
                self.ratio(f"{case} {key}", values["selective"], values["base"])
                if values["selective"] > 1.10 * values["final"]:
                    self.warnings.append(f"{case} {key} > 10% vs previous GNU")

    def gallery(self):
        data = json.loads((self.root / "gallery-check.json").read_text())
        require(data["total"] == 56232 and len(data["gallery"]) == 31, "gallery incomplete")
        for case in ("gallery", "service", "mixed", "service-again"):
            stats = data["summary"][case]
            for key in ("current_bytes", "anon_bytes"):
                self.ratio(f"{case} {key}", stats["selective"][key], stats["base"][key])

    def documents(self):
        pages = {}
        for build, suffix in zip(BUILDS, ("-base", "-final", "")):
            rows = [r for r in lines(self.root / f"pages{suffix}.jsonl") if r["engine"] == "pressjet"]
            require([r["target_pages"] for r in rows] == [1, 6, 50, 100, 200, 500], "page sweep incomplete")
            require(all(r["statuses"] == [200] and r["pages"] == r["target_pages"] for r in rows),
                    f"invalid output for {build}")
            pages[build] = {r["pages"]: positive(r["median_ms"]) for r in rows}
        for suffix in ("", "-final", "-base", "-previous", "-gnu"):
            rows = lines(self.root / f"throughput{suffix}.jsonl")
            require([r["clients"] for r in rows if r["engine"] == "pressjet"] == [1, 8], "throughput")
            self.check(all(r["refused"] == 0 and r["completed"] > 0 for r in rows),
                       f"throughput{suffix} failed requests")
        self.metrics["pages_ms"] = pages
        for size in (100, 200, 500):
            self.ratio(f"{size} pages latency", pages["selective"][size], pages["base"][size], 1.05)
        jobs = lines(self.root / "independent.jsonl")
        require([(r["clients"], r["unique_pdfs"]) for r in jobs] == [(1, 500), (8, 500)], "500 PDFs incomplete")
        for kind, keys in [("photos", ["ram_peak_mib"]), ("private", ["anon_peak_mib", "current_peak_mib"])]:
            def read(build):
                rows = lines(self.root / f"{kind}-{build}.jsonl")
                require(all(r["status"] == 200 for r in rows), "photo request failed")
                require([r["pages"] for r in rows] == [1, 50, 100, 200, 500] * (2 if kind == "photos" else 1),
                        f"{kind} incomplete")
                return rows
            for a, b in zip(read("selective"), read("base"), strict=True):
                require(a.get("images") == b.get("images"), "photo cases differ")
                name = "text" if a.get("images") is False else kind
                if kind == "photos" and a["pages"] >= 100:
                    self.ratio(f"{name} {a['pages']} latency", a["ms"], b["ms"], 1.05)
                for key in keys:
                    self.ratio(f"{name} {a['pages']} {key}", a[key], b[key])

    def scale(self, digest):
        for name in ("scale-disk", "scale-memory", "paged-durable"):
            data = json.loads((self.root / f"{name}.json").read_text())
            require(data["binarySha256"] == digest, f"{name} binary mismatch")
            paged = name == "paged-durable"
            expected = [(4, False), (4, True)] if paged else [(1, False), (2, False), (4, False), (4, True)]
            require([(r["workers"], r["killOneWorker"]) for r in data["runs"]] == expected, name)
            for r in data["runs"]:
                self.check(r["lost"] == r["duplicated"] == 0 and r["documents"] == (3100 if paged else 12000),
                           f"{name} lost, duplicated or missing documents")

    def coverage(self):
        for name, count in (("competitors", 504), ("forme-http", 189), ("forme-matched", 189),
                            ("release-0.1.0", 252), ("release-0.1.1", 252)):
            with (self.root / f"{name}.csv").open() as f:
                rows = list(csv.DictReader(f))
            require(len(rows) == count == len({(r["engine"], r["rows"], r["round"]) for r in rows}), name)
            self.check(all(r["page_footers"] == "True" for r in rows), f"{name} footer mismatch")
        for name, count in (("forms", 4), ("forms-mixed", 4), ("signing", 3), ("paged-http", 4),
                            ("paged-recovery", 3), ("workers", 18), ("reservation", 12),
                            ("local-all", 12), ("local-pinned", 12), ("forme-chrome", 18),
                            ("forme-edge", 18), ("native", 336), ("node", 640), ("browser", 640)):
            require(len(lines(self.root / f"{name}.jsonl")) == count, f"incomplete {name}")
        require(json.loads((self.root / "paged-endurance.jsonl").read_text())["pdfs"] == 7200, "endurance")
        mixed = [r for r in lines(self.root / "mixed-node.jsonl") if "request" in r]
        require(len(mixed) == 180 and all(r["valid"] for r in mixed), "mixed Node")
        for name in ("paired", "paired-final", "mixed", "wait-100", "wait-60"):
            result = (self.root / f"{name}-check.txt").read_text()
            summary, end = json.JSONDecoder().raw_decode(result)
            if result[end:].strip():
                issues = self.failures if name == "paired" else self.warnings
                issues.append(f"{name} {result[end:].strip()}")
            self.metrics[name + "-queue"] = summary

    def evaluate(self, meta):
        smoke = meta["mode"] == "smoke"
        require(meta["mode"] in ("full", "smoke"), "unknown mode")
        expected = ["fidelity"] if smoke else list(PHASES)
        for n in ((1,) if smoke else COUNTS):
            for workload in ("standard", "variable"):
                expected.append(f"{workload}-{n}")
                self.attempt(f"{workload}-{n}", self.load, n, workload, 5 if smoke else 1800)
        if meta.get("traffic"):
            expected.append("replay")
            self.attempt("replay", self.replay)
        else:
            self.warnings.append("No production requests supplied. Evidence is limited to repository fixtures.")
        for name in ("cli-fidelity.txt", "worker-fidelity.txt"):
            if not (self.root / name).is_file() or not (self.root / name).stat().st_size:
                self.errors.append(f"Missing {name}")
        if not smoke:
            for method in (self.workers, self.gallery, self.documents, self.coverage):
                self.attempt(method.__name__, method)
            self.attempt("scale", self.scale, meta["hashes"]["selective"])
        for name in expected:
            if meta["phases"].get(name) != "ok":
                self.errors.append(f"{name} missing or failed. See {name}.log")
        if smoke:
            self.errors.append("Smoke runs cannot approve a release")

    def replay(self):
        results = json.loads((self.root / "replay.json").read_text())
        require(all(positive(results[b]["count"]) for b in BUILDS), "empty replay")
        self.check(len({(results[b]["count"], results[b]["sha256"]) for b in BUILDS}) == 1,
                   "replay bytes differ, inspect fidelity before release")

    def attempt(self, name, fn, *args):
        try:
            fn(*args)
        except (OSError, ValueError, TypeError, KeyError, IndexError, ArithmeticError) as exc:
            self.errors.append(f"{name} {exc}")

    def write(self):
        code = 2 if self.errors else 1 if self.failures else 0
        verdict = ["READY", "NO-GO", "INCOMPLETE"][code]
        report = dict(verdict=verdict, errors=self.errors, failures=self.failures,
                      warnings=self.warnings, metrics=self.metrics)
        (self.root / "report.json").write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")
        md = [f"# PressJet — {verdict}", "", "## Sustained candidate throughput", "",
              "| Workload and workers | Mean PDFs/s | Minimum | Windows below 900 |",
              "|---|---:|---:|---:|"]
        for name, data in self.metrics.items():
            if isinstance(data, dict) and "selective" in data and "below" in data["selective"]:
                row = data["selective"]
                md.append(f"| {name} | {row['pdf_s']:.2f} | {row['minimum']:.2f} | {row['below']} |")
        if "pages_ms" in self.metrics:
            md.extend(["", "## Long documents", "", "| Pages | musl ms | Previous GNU ms | Candidate ms |",
                       "|---|---:|---:|---:|"])
            for size in (100, 200, 500):
                values = " | ".join(str(self.metrics["pages_ms"][b][size]) for b in BUILDS)
                md.append(f"| {size} | {values} |")
        ratios = [(value, key) for key, value in self.metrics.items()
                  if key.endswith(("_bytes", "_kib", "_mib"))]
        if ratios:
            worst, case = max(ratios)
            md.extend(["", f"Largest measured memory change vs musl was {worst:+.2f}% on `{case}`."])
        for title, items in (("Failures", self.failures), ("Incomplete checks", self.errors),
                             ("Notes", self.warnings)):
            if items:
                md.extend(["", "## " + title, ""] + ["- " + item for item in items])
        md.extend(["", "[Metrics](report.json) · [Run manifest](manifest.json)"])
        (self.root / "report.md").write_text("\n".join(md) + "\n")
        print(verdict, self.root / "report.md", flush=True)
        return code
