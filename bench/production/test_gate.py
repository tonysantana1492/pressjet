import io
import json
from contextlib import redirect_stdout
from pathlib import Path
import tempfile
import unittest

from gate import BUILDS, Gate, windows
from load import cpu_usage, memory
from validate import report


class Tests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name)

    def samples(self, values):
        for name in BUILDS:
            rows = [dict(window=i+1, elapsed=5, completed=n, anon_bytes=100, current_bytes=110)
                    for i, n in enumerate(values)]
            (self.path / f"variable-1-{name}.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows))

    def test_component_peaks_do_not_replace_charged_memory(self):
        (self.path / "cpu.stat").write_text("usage_usec 3456\nuser_usec 3000\n")
        self.assertEqual(cpu_usage(self.path), 3456)
        stats = self.path / "memory.stat"
        current = self.path / "memory.current"
        peaks = {}
        stats.write_text("anon 100\nfile 10\nkernel 30\nslab 20\n")
        current.write_text("150\n")
        self.assertEqual(memory(self.path, peaks), 150)
        stats.write_text("anon 80\nfile 30\nkernel 32\nslab 15\n")
        current.write_text("145\n")
        self.assertEqual(memory(self.path, peaks), 145)
        self.assertEqual(peaks, {"anon": 100, "file": 30, "kernel": 32, "slab": 20})

    def test_all_intervals(self):
        self.samples([4500, 6000, 4499])
        gate = Gate(self.path)
        gate.load(1, "variable", 15)
        self.assertEqual(len(gate.failures), 1)
        self.assertIn("900", gate.failures[0])

    def test_limits_inclusive(self):
        self.samples([4500]*360)
        gate = Gate(self.path)
        gate.load(1, "variable", 1800)
        gate.ratio("memory", 110, 100)
        gate.ratio("pages", 105, 100, 1.05)
        self.assertEqual(gate.failures, [])
        gate.ratio("memory", 111, 100)
        gate.ratio("pages", 106, 100, 1.05)
        self.assertEqual(len(gate.failures), 2)

    def test_incomplete_and_nonfinite(self):
        self.samples([4500])
        path = self.path / "variable-1-selective.jsonl"
        with self.assertRaises(ValueError):
            windows(path, 1800)
        self.samples([float("nan")])
        with self.assertRaises(ValueError):
            windows(path, 5)

    def test_bad_manifest_and_changed_file(self):
        with redirect_stdout(io.StringIO()):
            self.assertEqual(report(self.path), 2)
            (self.path / "output").write_text("changed")
            meta = dict(complete=True, hashes=dict(zip(BUILDS, "abc")), artifacts={"output": "old"})
            (self.path / "manifest.json").write_text(json.dumps(meta))
            self.assertEqual(report(self.path), 2)
        self.assertIn("changed artifact", (self.path / "report.md").read_text())

    def test_verdict_priority(self):
        gate = Gate(self.path)
        with redirect_stdout(io.StringIO()):
            gate.check(False, "regression")
            self.assertEqual(gate.write(), 1)
            gate.errors.append("missing")
            self.assertEqual(gate.write(), 2)

    def test_loss_under_failover(self):
        for name in ("scale-disk", "scale-memory", "paged-durable"):
            paged = name == "paged-durable"
            runs = [dict(workers=n, killOneWorker=kill, documents=3100 if paged else 12000,
                         lost=int(kill and paged), duplicated=0)
                    for n, kill in [(1, False), (2, False), (4, False), (4, True)] if not paged or n == 4]
            (self.path / f"{name}.json").write_text(json.dumps(dict(binarySha256="same", runs=runs)))
        gate = Gate(self.path)
        gate.scale("same")
        self.assertEqual(len(gate.failures), 1)
        with self.assertRaises(ValueError):
            gate.scale("other")

    def test_smoke_never_passes(self):
        self.samples([5000])
        for b in BUILDS:
            (self.path / f"standard-1-{b}.jsonl").write_bytes((self.path / f"variable-1-{b}.jsonl").read_bytes())
        for filename in ("cli-fidelity.txt", "worker-fidelity.txt"):
            (self.path / filename).write_text("ok")
        gate = Gate(self.path)
        gate.evaluate(dict(mode="smoke", phases=dict.fromkeys(["standard-1", "variable-1", "fidelity"], "ok")))
        self.assertEqual(gate.errors, ["Smoke runs cannot approve a release"])


if __name__ == "__main__":
    unittest.main()
