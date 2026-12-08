"""Period coverage, inference and backtested projections for declared recipes."""
import calendar
import warnings
from datetime import date
from decimal import Decimal
from math import isfinite

from pj_inputs import keys, label


class Calendar:
    def __init__(self, spec, comparison):
        self.column = spec["date"]
        self.start = spec.get("startMonth", 1)
        self.through = date.fromisoformat(spec["through"])
        self.months = {}
        self.expected = set()
        for period in comparison[1:] if comparison else []:
            year, sep, quarter = period.removeprefix("FY").partition("-Q")
            if not period.startswith("FY") or len(year) != 4 or not sep or not year.isdigit() or quarter not in ("1", "2", "3", "4"):
                raise ValueError("Use FY2026-Q1 style labels with the starting fiscal year")
            first = int(year)*12 + self.start - 1 + 3*(int(quarter)-1)
            self.expected.update(range(first, first+3))

    def read(self, raw):
        when = date.fromisoformat(raw)
        if when > self.through:
            raise ValueError("Input extends beyond the declared coverage date")
        month = 12*when.year + when.month - 1
        year, offset = divmod(month - self.start + 1, 12)
        return month, f"FY{year}-Q{offset//3 + 1}"

    def add(self, month, value):
        self.months[month] = self.months.get(month, Decimal(0)) + value

    def validate(self):
        if not self.months:
            raise ValueError("No complete months to report")
        months = self.expected or set(range(min(self.months), 12*self.through.year + self.through.month))
        year, month = divmod(max(months), 12)
        end = date(year, month+1, calendar.monthrange(year, month+1)[1])
        if months != self.months.keys() or end > self.through:
            raise ValueError("Incomplete coverage: check months, exclusions and closing date")

    def forecast(self, spec):
        keys(spec, ("season", "horizon"), ("season", "horizon"))
        season, horizon = spec["season"], spec["horizon"]
        if type(season) is not int or type(horizon) is not int or not 1 <= horizon <= season <= 12:
            raise ValueError("Expected 1 <= horizon <= season <= 12 months")
        history = sorted(self.months)
        if len(history) < max(2*season, season+6):
            return {"status": "insufficientHistory"}
        # Rolling one-step backtest over a held-out final block. Never predict from future rows.
        holdout = history[-max(season, 6):]
        def mae(lag):
            errors = [abs(self.months[m] - self.months[m-lag]) for m in holdout]
            return sum(errors) / len(errors)
        baseline, seasonal = mae(1), mae(season)
        lag = season if seasonal < baseline else 1
        points = {}
        for i in range(1, horizon+1):
            year, month = divmod(history[-1]+i, 12)
            source = history[-1] if lag == 1 else history[-1]+i-season
            points[f"{year:04}-{month+1:02}"] = format(self.months[source], "f")
        return {"status": "projection", "lagMonths": lag, "backtestMonths": len(holdout),
                "seasonalMAE": f"{seasonal:.6f}", "lastMonthMAE": f"{baseline:.6f}",
                "points": points}


class Inference:
    def __init__(self, spec, compare):
        keys(spec, ("unit", "independent", "tests", "question"),
             ("unit", "independent", "tests", "question"))
        tests = spec["tests"]
        if (not isinstance(tests, list) or not tests or len(tests) > 2
                or any(t not in ("pearson", "welch") for t in tests)
                or len(set(tests)) != len(tests)):
            raise ValueError("Choose pearson, welch or both once")
        if not label(spec["unit"]) or not label(spec["question"]) or spec["independent"] is not True:
            raise ValueError("Specify question, independent unit and design")
        if "welch" in tests and not compare:
            raise ValueError("Welch requires two periods")
        self.spec = spec
        self.seen = set()
        self.values = [[], []]
        self.pairs = []
        self.reason = None

    def add(self, unit, index, amount, cost):
        if self.reason:
            return
        if not unit or len(unit) > 128 or unit in self.seen:
            self.reason = "missingOrRepeatedUnit"
            return
        if len(self.seen) >= 100000:
            self.reason = "inferenceLimit"
            return
        self.seen.add(unit)
        self.values[index].append(float(amount))
        if cost is not None:
            self.pairs.append((float(amount), float(cost)))

    def finish(self):
        from scipy import stats
        if self.reason:
            return {"status": self.reason}
        results = {}
        for method in self.spec["tests"]:
            with warnings.catch_warnings():
                warnings.simplefilter("error", RuntimeWarning)
                try:
                    if method == "pearson":
                        if len(self.pairs) < 4:
                            return {"status": "insufficientPairs"}
                        x, y = zip(*self.pairs)
                        test = stats.pearsonr(x, y)
                        effect = test.statistic
                        sizes = [len(x)]
                    else:
                        previous, current = self.values
                        if min(len(previous), len(current)) < 2:
                            return {"status": "insufficientGroups"}
                        test = stats.ttest_ind(current, previous, equal_var=False)
                        effect = sum(current)/len(current) - sum(previous)/len(previous)
                        sizes = [len(current), len(previous)]
                    low, high = test.confidence_interval(confidence_level=0.95)
                except (RuntimeWarning, ValueError, FloatingPointError):
                    return {"status": "degenerateSample"}
            if not all(map(isfinite, [effect, test.pvalue, low, high])):
                return {"status": "degenerateSample"}
            results[method] = {"effect": float(effect), "ci95": [float(low), float(high)],
                               "p": float(test.pvalue), "n": sizes}
        adjusted = 0.0
        for rank, result in enumerate(sorted(results.values(), key=lambda item: item["p"])):
            adjusted = max(adjusted, min(1.0, (len(results)-rank)*result["p"]))
            result["pHolm"] = adjusted
        return {"status": "computed", "tests": results}
