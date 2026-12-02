import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CHECK = Path(__file__).with_name("check.py")


def case(name, median=10.0, cpu=10.0, peak=1000):
    return {"name": name, "pages": 1, "median_ms": median, "min_ms": median, "cpu_ms": cpu, "peak_kib": peak}


def run(baseline, candidate, *flags):
    with tempfile.TemporaryDirectory() as tmp:
        paths = []
        for label, data in (("base", baseline), ("cand", candidate)):
            path = Path(tmp) / f"{label}.json"
            path.write_text(json.dumps({"cases": data}))
            paths.append(str(path))
        return subprocess.run([sys.executable, str(CHECK), *paths, *flags], capture_output=True, text=True)


class CheckTests(unittest.TestCase):
    def test_equal_results_pass(self):
        result = run([case("a")], [case("a")])
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_regression_over_three_percent_fails(self):
        result = run([case("a")], [case("a", median=10.4)])
        self.assertEqual(result.returncode, 1)
        self.assertIn("a median_ms", result.stdout)
        self.assertEqual(run([case("a")], [case("a", cpu=10.5)]).returncode, 1)
        self.assertEqual(run([case("a")], [case("a", peak=1040)]).returncode, 1)
        self.assertEqual(run([case("a")], [case("a", median=10.29)]).returncode, 0)

    def test_target_ratio_reports_each_missed_case(self):
        base = [case("a"), case("b"), case("c")]
        cand = [case("a", median=5), case("b", median=9, cpu=9, peak=900), case("c", median=4, cpu=4, peak=400)]
        result = run(base, cand, "--target-ratio", "0.6")
        self.assertEqual(result.returncode, 1)
        self.assertIn("b median_ms", result.stdout)
        self.assertNotIn("c median_ms", result.stdout)
        self.assertIn("a cpu_ms", result.stdout)

    def test_missing_case_fails(self):
        result = run([case("a"), case("b")], [case("a")])
        self.assertEqual(result.returncode, 1)
        self.assertIn("b missing", result.stdout)


if __name__ == "__main__":
    unittest.main()
