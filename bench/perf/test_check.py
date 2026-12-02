import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CHECK = Path(__file__).with_name("check.py")


def case(name, median=10.0, cpu=10.0, peak=1000, instructions=1000):
    return {"name": name, "pages": 1, "median_ms": median, "min_ms": median, "cpu_ms": cpu,
            "peak_kib": peak, "instructions": instructions}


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
        result = run([case("a")], [case("a", instructions=1040)])
        self.assertEqual(result.returncode, 1)
        self.assertIn("a instructions", result.stdout)
        self.assertEqual(run([case("a")], [case("a", peak=1040)]).returncode, 1)
        self.assertEqual(run([case("a")], [case("a", instructions=1029)]).returncode, 0)

    def test_wall_time_and_cpu_time_are_informational(self):
        result = run([case("a")], [case("a", median=50, cpu=50)])
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertIn("a median_ms", result.stdout)
        self.assertIn("info", result.stdout)

    def test_target_ratio_reports_each_missed_case(self):
        base = [case("a"), case("b"), case("c")]
        cand = [case("a", instructions=500, peak=500), case("b", instructions=900, peak=900),
                case("c", instructions=400, peak=400, median=99)]
        result = run(base, cand, "--target-ratio", "0.6")
        self.assertEqual(result.returncode, 1)
        self.assertIn("b instructions", result.stdout)
        self.assertIn("b peak_kib", result.stdout)
        self.assertNotIn("a instructions", result.stdout)
        self.assertNotIn("c instructions", result.stdout)

    def test_missing_case_fails(self):
        result = run([case("a"), case("b")], [case("a")])
        self.assertEqual(result.returncode, 1)
        self.assertIn("b missing", result.stdout)


class MetricTests(unittest.TestCase):
    def test_zero_baseline_metric_fails(self):
        result = run([case("a", instructions=0)], [case("a")])
        self.assertEqual(result.returncode, 1)
        self.assertIn("a instructions", result.stdout)
        self.assertNotIn("Traceback", result.stderr)

    def test_zero_candidate_metric_fails(self):
        result = run([case("a")], [case("a", peak=0)])
        self.assertEqual(result.returncode, 1)
        self.assertIn("a peak_kib", result.stdout)

    def test_missing_metric_fails_without_a_traceback(self):
        broken = case("a")
        del broken["instructions"]
        for base, cand in (([broken], [case("a")]), ([case("a")], [broken])):
            result = run(base, cand)
            self.assertEqual(result.returncode, 1)
            self.assertIn("a instructions", result.stdout)
            self.assertNotIn("Traceback", result.stderr)


if __name__ == "__main__":
    unittest.main()
