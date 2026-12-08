"""Stream a local export into a reconciled summary and a native PressJet document."""
import argparse
import csv
import hashlib
import heapq
import json
import re
import sqlite3
import subprocess
import sys
import tempfile
import zipfile
from collections import Counter
from contextlib import closing
from dataclasses import dataclass
from decimal import Decimal, localcontext
from itertools import groupby
from pathlib import Path

# Support python -I from an installed skill without importing code from the project.
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from pj_inputs import (
    MAX_BYTES,
    MAX_COLUMNS,
    MAX_GROUPS,
    MAX_RECORD,
    Index,
    binary_records,
    recipe,
    reject_constant,
    unique_fields,
    validate_header,
)
from pj_metrics import Calendar, Inference

AMOUNT = re.compile(r"[+-]?[0-9]{1,16}(?:[.][0-9]{1,6})?")


class Source:
    """Fingerprint exactly the bytes parsed, including BOM and original line endings."""

    def __init__(self, stream):
        self.stream = stream
        self.digest = hashlib.sha256()
        self.size = 0
        self.record_size = 0

    def lines(self):
        while raw := self.stream.readline(MAX_RECORD + 1):
            self.record_size += len(raw)
            if self.record_size > MAX_RECORD:
                raise ValueError("Record exceeds 256 KiB")
            encoding = "utf-8-sig" if self.size == 0 else "utf-8"
            self.size += len(raw)
            if self.size > MAX_BYTES:
                raise ValueError("Input exceeds 1 GiB")
            self.digest.update(raw)
            yield raw.decode(encoding)


def records(source, suffix, required, settings, work):
    if suffix in (".xlsx", ".parquet"):
        yield from binary_records(source, suffix, required, settings, work)
        return
    lines = source.lines()
    if suffix == ".jsonl":
        for number, line in enumerate(lines, 1):
            source.record_size = 0
            record = json.loads(line, object_pairs_hook=unique_fields, parse_float=str,
                                parse_int=str, parse_constant=reject_constant)
            if not isinstance(record, dict) or len(record) > MAX_COLUMNS:
                raise ValueError(f"Expected an object with at most 256 fields at line {number}")
            if "columns" in settings:
                validate_header(list(record), required, settings)
            yield record
        return

    if suffix not in (".csv", ".tsv"):
        raise ValueError("Use CSV, TSV, JSONL, XLSX or Parquet")
    csv.field_size_limit(MAX_RECORD)
    delimiter = "\t" if suffix == ".tsv" else settings.get("delimiter", ",")
    reader = csv.reader(lines, delimiter=delimiter, strict=True)
    header = next(reader, [])
    validate_header(header, required, settings)
    source.record_size = 0
    for number, row in enumerate(reader, 1):
        source.record_size = 0
        if len(row) != len(header):
            raise ValueError(f"Wrong field count in data record {number}")
        yield dict(zip(header, row))


@dataclass
class Stats:
    count: int = 0
    total: Decimal = Decimal(0)
    minimum: Decimal | None = None
    maximum: Decimal | None = None

    cost: Decimal | None = None
    returns: Decimal = Decimal(0)

    def add(self, value, cost=None):
        if cost is not None:
            self.cost = (self.cost or Decimal(0)) + cost
            if value < 0:
                self.returns += value
        self.count += 1
        self.total += value
        self.minimum = value if self.minimum is None else min(self.minimum, value)
        self.maximum = value if self.maximum is None else max(self.maximum, value)

    def summary(self):
        if not self.count:
            return None
        result = dict(count=self.count, total=format(self.total, "f"),
                    minimum=format(self.minimum, "f"), maximum=format(self.maximum, "f"),
                    mean=f"{self.total / self.count:.6f}")


        if self.cost is not None:
            profit = self.total - self.cost
            result.update(cost=format(self.cost, "f"), returns=format(self.returns, "f"),
                          gross=format(self.total-self.returns, "f"), profit=format(profit, "f"),
                          marginPercent=f"{100*profit/self.total:.2f}" if self.total > 0 else None)
        return result


def comparison(stats):
    result = {"current": stats[-1].summary()}
    if len(stats) == 2:
        previous, current = stats
        # Absent groups have no observed change. Their signed contribution still reconciles.
        result.update(previous=previous.summary(), change=None, changePercent=None,
                      contribution=format(current.total - previous.total, "f"))
        if previous.count and current.count:
            change = current.total - previous.total
            result["change"] = format(change, "f")
            if current.cost is not None and previous.total > 0 and current.total > 0:
                delta = 100 * (previous.cost / previous.total - current.cost / current.total)
                result["marginPoints"] = f"{delta:.2f}"
            if previous.total > 0:
                result["changePercent"] = f"{100 * change / previous.total:.2f}"
    return result


def field(row, key):
    value = row.get(key)
    if value is None:
        return ""
    if not isinstance(value, str):
        raise ValueError(f"Expected text or a number in {key}")
    return value.strip()


def parse_amount(value, decimal):
    if decimal == ",":
        if "." in value:
            return None
        value = value.replace(",", ".")
    return Decimal(value) if AMOUNT.fullmatch(value) else None


def group_totals(groups, index, spill, size):
    if not spill:
        yield from groups.items()
        return
    rows = index.db.execute("SELECT name,period,value,cost FROM ledger ORDER BY name")
    for name, items in groupby(rows, key=lambda row: row[0]):
        stats = [Stats() for _ in range(size)]
        for _, period, value, cost in items:
            stats[period].add(Decimal(value), Decimal(cost) if cost is not None else None)
        yield name, stats


def summarize_groups(items, totals, stage, spill):
    checked = [Stats() for _ in totals]
    population = 0
    contributions = Decimal(0)

    def entries(stream):
        nonlocal population, contributions
        for name, stats in items:
            population += 1
            for expected, actual in zip(checked, stats):
                expected.count += actual.count
                expected.total += actual.total
                if actual.cost is not None:
                    expected.cost = (expected.cost or Decimal(0)) + actual.cost
            result = {"name": name, **comparison(stats)}
            if len(totals) == 2:
                contributions += Decimal(result["contribution"])
            if stream:
                stream.write(json.dumps(result, ensure_ascii=False) + "\n")
                if stream.tell() > MAX_BYTES:
                    raise ValueError("Breakdown exceeds 1 GiB")
            yield result

    def order(item):
        current = item["current"]
        return current is None, -Decimal(current["total"]) if current else 0, item["name"]

    if spill:
        with (stage / "groups.jsonl").open("x", encoding="utf-8") as stream:
            ranked = heapq.nsmallest(6, entries(stream), key=order)
    else:
        ranked = sorted(entries(None), key=order)
    for expected, actual in zip(checked, totals):
        if (expected.total, expected.count, expected.cost) != (actual.total, actual.count, actual.cost):
            raise ValueError("Group totals do not reconcile")
    if len(totals) == 2 and contributions != totals[1].total - totals[0].total:
        raise ValueError("Contributions do not reconcile")
    return ranked, population


def prepare_lookup(args, index, work):
    spec = args.settings["lookup"]
    if args.lookup.suffix.lower() not in (".csv", ".tsv", ".jsonl"):
        raise ValueError("Supply a CSV, TSV or JSONL lookup")
    with args.lookup.open("rb") as stream:
        source = Source(stream)
        for row in records(source, args.lookup.suffix.lower(), set(spec.values()), {}, work):
            index.add_lookup(field(row, spec["key"]), field(row, spec["value"]))
        return source.digest.hexdigest()


def analyze(source, args, work, stage, index):
    r = args.settings
    dates = Calendar(r["calendar"], args.compare) if "calendar" in r else None
    inference = Inference(r["inference"], args.compare) if "inference" in r else None
    if inference and "pearson" in inference.spec["tests"] and "cost" not in r:
        raise ValueError("Pearson requires an explicit cost column")
    if "forecast" in r and (not dates or args.compare):
        raise ValueError("Forecast requires a complete monthly calendar without a period filter")
    required = {args.measure, args.group}
    required.update(r[key] for key in ("key", "cost", "currencyColumn") if key in r)
    if dates:
        required.add(dates.column)
    elif args.compare:
        required.add(args.compare[0])
    if inference:
        required.add(inference.spec["unit"])
    lookup_hash = prepare_lookup(args, index, work) if args.lookup else None
    spill = r.get("spill", False)
    decimal = r.get("decimal", ".") if args.input.suffix.lower() in (".csv", ".tsv") else "."
    policy = r.get("duplicates", "error")
    totals = [Stats() for _ in range(2 if args.compare else 1)]
    groups = {}
    excluded = Counter()
    examples = {}
    duplicates = outside = count = 0

    def exclude(reason):
        excluded[reason] += 1
        if excluded[reason] <= 5:
            examples.setdefault(reason, []).append(count)

    for count, row in enumerate(records(source, args.input.suffix.lower(), required, r, work), 1):
        slot = 0
        if dates:
            month, period = dates.read(field(row, dates.column))
        elif args.compare:
            period = field(row, args.compare[0])
        if args.compare:
            if not period:
                exclude("missingPeriod")
                continue
            if period not in args.compare[1:]:
                outside += 1
                continue
            slot = int(period == args.compare[2])
        if "currencyColumn" in r and field(row, r["currencyColumn"]) != args.unit:
            raise ValueError(f"Currency mismatch in record {count}")
        if "key" in r and index.duplicate(field(row, r["key"]), row, policy):
            duplicates += 1
            if policy == "drop-identical":
                exclude("duplicate")
                continue
        name = field(row, args.group)
        if not name:
            exclude("missingGroup")
            continue
        if lookup_hash:
            name = index.lookup(name)
        if len(name) > 128 or not name.isprintable():
            raise ValueError(f"Invalid group label at record {count}")
        raw = field(row, args.measure)
        value = parse_amount(raw, decimal)
        if value is None:
            exclude("invalidMeasure" if raw else "missingMeasure")
            continue
        cost = None
        if "cost" in r:
            cost = parse_amount(field(row, r["cost"]), decimal)
            if cost is None:
                exclude("invalidCost")
                continue
        if dates:
            dates.add(month, value)
        if inference:
            inference.add(field(row, inference.spec["unit"]), slot, value, cost)
        if spill:
            index.db.execute("INSERT INTO ledger VALUES (?,?,?,?)",
                             (name, slot, str(value), str(cost) if cost is not None else None))
        else:
            if name not in groups:
                if len(groups) >= MAX_GROUPS:
                    raise ValueError("More than 10,000 groups. Use spill or a coarser dimension.")
                groups[name] = [Stats() for _ in totals]
            groups[name][slot].add(value, cost)
        totals[slot].add(value, cost)

    if any(not item.count for item in totals):
        raise ValueError("Each selected period needs valid records. Check columns and number format.")
    accepted = sum(item.count for item in totals)
    if count != accepted + outside + sum(excluded.values()):
        raise ValueError("Record counts do not reconcile")
    if dates:
        dates.validate()
    items = group_totals(groups, index, spill, len(totals))
    ranked, population = summarize_groups(items, totals, stage, spill)
    summary = {
        "version": 1, "source": {"sha256": source.digest.hexdigest(), "bytes": source.size},
        "parameters": {"measure": args.measure, "group": args.group, "compare": args.compare,
                       "unit": args.unit, "format": args.input.suffix.lower()[1:]},
        "records": {"read": count, "accepted": accepted, "outside": outside,
                    "excluded": dict(excluded), "exampleRecords": examples},
        "totals": comparison(totals), "groups": ranked, "groupCount": population,
    }
    if r:
        summary["recipe"] = r
        summary["records"]["duplicates"] = duplicates
    if "cost" in r and args.compare:
        totals_data = summary["totals"]
        delta = Decimal(totals_data["current"]["profit"]) - Decimal(totals_data["previous"]["profit"])
        totals_data["profitChange"] = format(delta, "f")
        if Decimal(totals_data["change"]) > 0 and delta < 0:
            summary["findings"] = [{"id": "salesUpProfitDown",
                                    "metrics": ["totals.change", "totals.profitChange"]}]
    if lookup_hash:
        summary["source"]["lookupSha256"] = lookup_hash
    if spill:
        summary["breakdown"] = "groups.jsonl"
    if inference:
        summary["inference"] = inference.finish()
    if "forecast" in r:
        summary["forecast"] = dates.forecast(r["forecast"])
    return summary


INK = "#122843"
TEAL = "#007963"
MUTED = "#526477"


def node(node_type, style, *children, **props):
    if style:
        props["style"] = style
    return {"type": node_type, "properties": props, "children": list(children)}


def text(value, size, color=INK, bold=False, **style):
    return node("text", {"fontSize": size, "color": color,
                         "fontWeight": 700 if bold else 400, **style}, value)


def number(value):
    if value is None:
        return "—"
    whole, fraction = f"{Decimal(value):,.6f}".split(".")
    return whole + "." + fraction.rstrip("0").ljust(2, "0")


def amount(stats):
    return number(stats["total"]) if stats else "—"


def percent(item):
    value = item["changePercent"]
    return "—" if value is None else f"{Decimal(value):+,.2f}%"


def evidence_page(summary, language, header):
    es = language == "es"
    parameters = summary["parameters"]
    totals = summary["totals"]
    compare = parameters["compare"]
    blocks = [header, text("Indicadores y método" if es else "Metrics and method",
                          23, INK, True, marginTop=18)]
    if "cost" in totals["current"]:
        labels = ["Ventas brutas", "Devoluciones", "Ventas netas", "Costes", "Beneficio", "Margen"] if es else [
            "Gross sales", "Returns", "Net sales", "Cost", "Profit", "Margin"]
        metrics = ["gross", "returns", "total", "cost", "profit", "marginPercent"]
        periods = [("current", compare[2] if compare else "Total")]
        if compare:
            periods.append(("previous", compare[1]))
        rows = []
        for label, metric in zip(labels, metrics):
            cells = [label]
            for period, _ in periods:
                value = totals[period][metric]
                cells.append(number(value) + ("%" if metric == "marginPercent" and value is not None else ""))
            rows.append(cells)
        blocks.append(text(parameters["unit"] or parameters["measure"], 10, MUTED, marginTop=12, marginBottom=6))
        blocks.append(report_table(["Indicador" if es else "Metric"] + [p[1] for p in periods], rows))
        if summary.get("findings"):
            gain = number(totals["change"])
            loss = number(-Decimal(totals["profitChange"]))
            line = (f"Las ventas netas subieron {gain} y el beneficio bajó {loss}." if es else
                    f"Net sales rose by {gain} while profit fell by {loss}.")
            blocks.append(text(line, 11, INK, True, marginTop=12))
        if "marginPoints" in totals:
            label = "Cambio de margen" if es else "Margin change"
            blocks.append(text(f'{label}   {totals["marginPoints"]} pp', 11, INK, True, marginTop=9))
        blocks.append(text("El margen divide el beneficio total entre las ventas netas positivas." if es else
                           "Margin divides total profit by positive net sales.", 9, MUTED, marginTop=5))
    if "inference" in summary:
        result = summary["inference"]
        spec = summary["recipe"]["inference"]
        blocks.append(text(spec["question"], 13, INK, True, marginTop=20, marginBottom=8))
        if result["status"] == "computed":
            rows = []
            for method, test in result["tests"].items():
                low, high = test["ci95"]
                name = "Pearson r" if method == "pearson" else "Welch Δ"
                rows.append([name, " / ".join(map(str, test["n"])), f'{test["effect"]:.4g}',
                             f"{low:.4g} … {high:.4g}", f'{test["pHolm"]:.4g}'])
            headers = ["Método", "N", "Efecto", "IC 95%", "p Holm"] if es else [
                "Method", "N", "Effect", "95% CI", "Holm p"]
            blocks.append(report_table(headers, rows))
            methods = []
            if "welch" in result["tests"]:
                methods.append("Welch compara medias, actual menos anterior." if es else
                               "Welch compares means, current minus previous.")
            if "pearson" in result["tests"]:
                methods.append("Pearson mide la correlación entre ventas y costes." if es else
                               "Pearson measures the correlation of sales and costs.")
            methods.append("Intervalos individuales. Pruebas bilaterales." if es else
                           "Individual intervals. Two-sided tests.")
            blocks.append(text(" ".join(methods), 9, MUTED, marginTop=8))
        else:
            reasons = {"missingOrRepeatedUnit": "Unidad ausente o repetida",
                       "inferenceLimit": "Límite de observaciones superado",
                       "insufficientPairs": "Pares insuficientes", "insufficientGroups": "Muestras insuficientes",
                       "degenerateSample": "Muestra sin variación suficiente"}
            reason = reasons[result["status"]] if es else result["status"]
            blocks.append(text(reason, 11, MUTED))
    if "forecast" in summary:
        forecast = summary["forecast"]
        blocks.append(text("Proyección mensual" if es else "Monthly projection",
                           13, INK, True, marginTop=20, marginBottom=8))
        if forecast["status"] == "projection":
            lag = forecast["lagMonths"]
            note = (f"Meses de rezago: {lag}. Error absoluto medio de validación" if es else
                    f"Lag in months: {lag}. Backtest mean absolute error")
            error = forecast["lastMonthMAE"] if lag == 1 else forecast["seasonalMAE"]
            blocks.append(text(f"{note}   {number(error)}", 9, MUTED, marginBottom=10))
            blocks.append(report_table(["Mes", "Proyección"] if es else ["Month", "Projection"],
                                       [[month, number(value)] for month, value in forecast["points"].items()]))
        else:
            blocks.append(text("Historial insuficiente" if es else "Insufficient history", 10, MUTED))
    return node("page", {"padding": 40, "fontFamily": "Archivo", "fontSize": 10,
                         "lineHeight": 1.3, "color": INK}, *blocks, size="A4")


def report_table(headers, rows):
    columns = [headers[0]] + [{"header": name, "align": "right"} for name in headers[1:]]
    return node("table", {"fontSize": 9, "fontVariantNumeric": "tabular-nums"},
                columns=columns, rows=rows,
                headerStyle={"backgroundColor": INK, "color": "#FFFFFF", "padding": 6},
                rowStyle={"padding": 6, "borderBottomColor": "#DDE5EC"})


def document(summary, title, language):
    es = language == "es"
    params = summary["parameters"]
    totals = summary["totals"]
    counts = summary["records"]
    groups = summary["groups"]
    compare = params["compare"]
    current = compare[2] if compare else "Total"
    unit = params["unit"]
    shown = groups[:6]
    brand = summary.get("recipe", {}).get("brand", {})
    brand_name = brand.get("name", "PRESSJET   /   INFORMES" if es else "PRESSJET   /   REPORTS")
    accent = brand.get("color", TEAL)
    population = summary["groupCount"]
    labels = summary.get("recipe", {}).get("labels", {})
    measure = labels.get("measure", params["measure"])
    dimension = labels.get("group", params["group"])
    scope = f"{measure} / {unit}" if unit else measure
    if compare:
        period = "Trimestre fiscal" if es and compare[0] == "fiscalQuarter" else compare[0]
        period = labels.get("period", period)
        scope += f"     •     {period}    {compare[1]} → {current}"

    def card(label, value):
        return node("view", {"flex": 1, "padding": 13, "backgroundColor": "#EDF4F5"},
                    text(label, 9, MUTED), text(value, 17, INK, True, marginTop=5))

    cards = [card(current, amount(totals["current"]))]
    if compare:
        cards.extend([card(compare[1], amount(totals["previous"])),
                      card("Variación" if es else "Change", percent(totals))])
    else:
        cards.extend([card("Media" if es else "Mean", number(totals["current"]["mean"])),
                      card("Registros" if es else "Records", f'{counts["accepted"]:,}')])

    blocks = [
        node("view", {"flexDirection": "row", "justifyContent": "space-between",
                      "borderBottomWidth": 1, "borderBottomColor": INK, "paddingBottom": 9},
             text(brand_name, 10, accent, True),
             text("SHA-256    " + summary["source"]["sha256"][:16], 9, MUTED)),
        text(title, 26, INK, True, marginTop=21),
        text(scope, 11, MUTED, marginTop=3),
        node("view", {"flexDirection": "row", "gap": 8, "marginTop": 18}, *cards),
    ]
    if es:
        caption = f"{dimension}   /   {len(shown)} de {population} grupos por total actual"
    else:
        caption = f"{dimension}   /   {len(shown)} of {population} groups by current total"
    blocks.append(text(caption, 12, INK, True, marginTop=22, marginBottom=10))

    blocks.extend(breakdown(summary, shown, current, es, accent, measure, dimension))
    blocks.append(audit_notes(counts, es, summary.get("breakdown", "summary.json")))
    page = node("page", {"padding": 40, "fontFamily": "Archivo", "fontSize": 10,
                         "lineHeight": 1.3, "color": INK}, *blocks, size="A4")
    pages = [page]
    if "cost" in totals["current"] or "forecast" in summary or "inference" in summary:
        pages.append(evidence_page(summary, language, blocks[0]))
    return node("document", {}, *pages, title=title, lang=language)


def breakdown(summary, shown, current, es, accent, measure, dimension):
    blocks = []
    compare = summary["parameters"]["compare"]
    groups = summary["groups"]
    # Chart only observed values. The table retains the exact numbers and missing groups.
    visible = [entry for entry in shown if entry["current"]]
    if len(visible) > 1 and any(Decimal(item["current"]["total"]) for item in visible):
        series = []
        if compare and all(item["previous"] for item in visible):
            series.append({"name": compare[1], "color": "#A6B9CA",
                           "values": [float(item["previous"]["total"]) for item in visible]})
        series.append({"name": current, "color": accent,
                       "values": [float(item["current"]["total"]) for item in visible]})
        labels = [item["name"] for item in visible]
        if any(len(label) > 10 for label in labels):
            labels = [str(i + 1) for i in range(len(visible))]
        blocks.append(node("chart", {"width": 514, "height": 176, "fontSize": 9, "marginBottom": 14},
                           kind="bar", categories=labels, series=series, legend="top",
                           alt=f"{measure} / {dimension} ({current})"))

    columns = [dimension]
    rows = []
    headers = [current, compare[1], "Δ", "Δ %"] if compare else [
        "Total", "Media" if es else "Mean", "N"]
    columns.extend({"header": name, "align": "right", "width": 89} for name in headers)
    for i, entry in enumerate(shown, 1):
        stats = entry["current"]
        row = [f'{i}.   {entry["name"]}', amount(stats)]
        if compare:
            row.extend([amount(entry["previous"]), number(entry["change"]), percent(entry)])
        else:
            row.extend([number(stats["mean"]), str(stats["count"])])
        rows.append(row)
    blocks.append(node("table", {"fontSize": 9, "fontVariantNumeric": "tabular-nums"},
                       columns=columns, rows=rows,
                       headerStyle={"backgroundColor": INK, "color": "#FFFFFF", "padding": 6},
                       rowStyle={"padding": 6, "borderBottomColor": "#DDE5EC"}))
    if compare and "breakdown" not in summary:
        changes = [(Decimal(item["change"]), item["name"]) for item in groups
                   if item["change"] is not None]
        if changes:
            change, name = max(changes, key=lambda pair: abs(pair[0]))
            if change:
                label = "Mayor cambio absoluto" if es else "Largest absolute change"
                signed = ("+" if change > 0 else "") + number(change)
                blocks.append(text(f"{label}   /   {name}   {signed}", 10, INK, True, marginTop=12))
    if compare and any(item["changePercent"] is None for item in shown):
        note = ("— indica datos ausentes o una base porcentual menor o igual a cero." if es else
                "— means missing observations or a nonpositive percentage baseline.")
        blocks.append(text(note, 8.5, MUTED, marginTop=8))

    return blocks


def audit_notes(counts, es, details_file):
    reasons = {
        "invalidCost": "coste inválido" if es else "invalid cost",
        "duplicate": "duplicados" if es else "duplicates",
        "missingPeriod": "sin periodo" if es else "missing period",
        "missingGroup": "sin grupo" if es else "missing group",
        "missingMeasure": "sin importe" if es else "missing value",
        "invalidMeasure": "importe inválido" if es else "invalid number",
    }
    excluded = counts["excluded"]
    if es:
        audit = (f'{counts["read"]:,} registros   /   {counts["accepted"]:,} incluidos   /   '
                 f'{counts["outside"]:,} fuera del periodo   /   {sum(excluded.values()):,} excluidos')
    else:
        audit = (f'{counts["read"]:,} records   /   {counts["accepted"]:,} included   /   '
                 f'{counts["outside"]:,} outside period   /   {sum(excluded.values()):,} excluded')
    details = "   ·   ".join(f"{value} {reasons[key]}" for key, value in excluded.items())
    footer = ("Totales de todos los grupos. Detalle en summary.json." if es else
              "Totals cover all groups. See summary.json for the full breakdown.")
    footer = footer.replace("summary.json", details_file)
    lines = [text(audit, 10, INK, True)]
    if details:
        lines.append(text(details, 9, "#914309", marginTop=4))
    lines.append(text(footer, 9, MUTED, marginTop=4))
    return node("view", {"marginTop": 20, "paddingTop": 11, "borderTopWidth": 1,
                         "borderTopColor": "#BBCDD3"}, *lines, wrap=False)


def save(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def publish(args, source):
    # Private staging keeps failed checks and concurrent renders out of the destination.
    with tempfile.TemporaryDirectory(dir=args.out.parent) as directory:
        stage = Path(directory)
        with tempfile.TemporaryDirectory(dir=stage) as work:
            index = Index(Path(work))
            with closing(index.db):
                summary = analyze(source, args, Path(work), stage, index)
        save(stage / "summary.json", summary)
        layout = stage / "document.json"
        save(layout, document(summary, args.title, args.lang))
        if args.cli:
            check = subprocess.run([args.cli, "check", layout, "--json"], capture_output=True,
                                   timeout=60)
            if check.returncode and not check.stdout:
                raise ValueError(check.stderr.decode(errors="replace")[:500])
            result = json.loads(check.stdout)
            if check.returncode or not result.get("ok") or result.get("diagnostics"):
                raise ValueError(f'Layout check failed: {str(result.get("diagnostics"))[:500]}')
            save(stage / "layout.json", result)
            pdf = stage / "report.pdf"
            rendered = subprocess.run([args.cli, "render", layout, "-o", pdf, "--text"],
                                      check=True, timeout=60, stdout=subprocess.PIPE)
            # PressJet reads the text back from the PDF. Require the KPI row in order.
            totals = summary["totals"]
            expected = [amount(totals["current"])]
            if "previous" in totals:
                expected.extend([amount(totals["previous"]), percent(totals)])
            else:
                expected.extend([number(totals["current"]["mean"]),
                                 f'{summary["records"]["accepted"]:,}'])
            if " | ".join(expected) not in rendered.stdout.decode().splitlines():
                raise ValueError("The PDF headline figures disagree with the summary")
            with pdf.open("rb") as stream:
                if stream.read(5) != b"%PDF-":
                    raise ValueError("Expected a PDF")
        if args.out.exists() or args.out.is_symlink():
            raise ValueError("Choose a new output directory")
        stage.rename(args.out)


def validate(args, parser):
    if args.title is None:
        args.title = "Resumen de actividad" if args.lang == "es" else "Activity summary"
    labels = [args.measure, args.group, args.title, *(args.compare or [])]
    if args.unit:
        labels.append(args.unit)
    if any(not label or label.strip() != label or not label.isprintable() or len(label) > 100 for label in labels):
        parser.error("Use 1 to 100 printable characters per label")
    dimensions = [args.measure, args.group]
    if args.compare:
        dimensions.append(args.compare[0])
    if len(set(dimensions)) != len(dimensions):
        parser.error("Choose distinct columns for the measure, group and period")
    if args.compare and args.compare[1] == args.compare[2]:
        parser.error("Choose two different periods")
    if args.out.exists() or args.out.is_symlink():
        parser.error("Choose a new output directory")
    if not args.input.is_file():
        parser.error("Expected a local file")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("--recipe", type=Path)
    parser.add_argument("--lookup", type=Path)
    parser.add_argument("--measure", help="column to sum")
    parser.add_argument("--group", help="grouping column")
    parser.add_argument("--compare", nargs=3, metavar=("COLUMN", "PREVIOUS", "CURRENT"))
    parser.add_argument("--unit")
    parser.add_argument("--title")
    parser.add_argument("--lang", choices=("en", "es"))
    parser.add_argument("--out", type=Path, required=True, help="new output directory")
    parser.add_argument("--cli", help="verified PressJet executable for layout check and PDF")
    args = parser.parse_args()
    try:
        args.settings = recipe(args)
        validate(args, parser)
        with localcontext() as context, args.input.open("rb") as stream:
            context.prec = 40
            publish(args, Source(stream))
    except (OSError, ValueError, csv.Error, RecursionError, sqlite3.Error, ImportError,
            zipfile.BadZipFile, subprocess.SubprocessError) as error:
        parser.error(str(error))
    print(args.out / ("report.pdf" if args.cli else "document.json"))


if __name__ == "__main__":
    main()
