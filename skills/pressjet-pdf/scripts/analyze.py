"""Stream a local export into a reconciled summary and a native PressJet document."""
import argparse
import csv
import hashlib
import json
import re
import subprocess
import tempfile
from collections import Counter
from dataclasses import dataclass
from decimal import Decimal, localcontext
from pathlib import Path

MAX_BYTES = 1024 ** 3
MAX_RECORD = 256 * 1024
MAX_COLUMNS = 256
MAX_GROUPS = 10_000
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


def unique_fields(pairs):
    record = dict(pairs)
    if len(record) != len(pairs):
        raise ValueError("Duplicate JSON key")
    return record


def records(source, suffix, required):
    lines = source.lines()
    if suffix == ".jsonl":
        for number, line in enumerate(lines, 1):
            source.record_size = 0
            record = json.loads(line, object_pairs_hook=unique_fields, parse_float=str,
                                parse_int=str, parse_constant=reject_constant)
            if not isinstance(record, dict) or len(record) > MAX_COLUMNS:
                raise ValueError(f"Expected an object with at most 256 fields at line {number}")
            yield record
        return

    if suffix not in (".csv", ".tsv"):
        raise ValueError("Use a .csv, .tsv or .jsonl file")
    reader = csv.reader(lines, delimiter="\t" if suffix == ".tsv" else ",", strict=True)
    header = next(reader, [])
    if not header or len(header) > MAX_COLUMNS or any(not name.strip() for name in header):
        raise ValueError("Expected 1 to 256 named columns")
    if len(set(header)) != len(header):
        raise ValueError("Duplicate column name")
    if not required.issubset(header):
        raise ValueError("Missing columns: " + ", ".join(sorted(required.difference(header))))
    source.record_size = 0
    for number, row in enumerate(reader, 1):
        source.record_size = 0
        if len(row) != len(header):
            raise ValueError(f"Wrong field count in data record {number}")
        yield dict(zip(header, row))


def reject_constant(value):
    raise ValueError(f"Invalid JSON number: {value}")


@dataclass
class Stats:
    count: int = 0
    total: Decimal = Decimal(0)
    minimum: Decimal | None = None
    maximum: Decimal | None = None

    def add(self, value):
        self.count += 1
        self.total += value
        self.minimum = value if self.minimum is None else min(self.minimum, value)
        self.maximum = value if self.maximum is None else max(self.maximum, value)

    def summary(self):
        if not self.count:
            return None
        return dict(count=self.count, total=format(self.total, "f"),
                    minimum=format(self.minimum, "f"), maximum=format(self.maximum, "f"),
                    mean=f"{self.total / self.count:.6f}")


def comparison(stats):
    result = {"current": stats[-1].summary()}
    if len(stats) == 2:
        previous, current = stats
        result.update(previous=previous.summary(), change=None, changePercent=None)
        if previous.count and current.count:
            change = current.total - previous.total
            result["change"] = format(change, "f")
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


def analyze(source, args):
    required = {args.measure, args.group}
    periods = []
    if args.compare:
        column, *periods = args.compare
        required.add(column)
    totals = [Stats() for _ in range(2 if periods else 1)]
    groups = {}
    excluded = Counter()
    examples = {}
    outside = 0
    count = 0
    for count, row in enumerate(records(source, args.input.suffix.lower(), required), 1):
        index = 0
        period = None
        if periods:
            period = field(row, column)
            if period and period not in periods:
                outside += 1
                continue
            index = int(period == periods[1])
        name = field(row, args.group)
        raw = field(row, args.measure)
        if periods and not period:
            reason = "missingPeriod"
        elif not name:
            reason = "missingGroup"
        elif not raw:
            reason = "missingMeasure"
        elif not AMOUNT.fullmatch(raw):
            reason = "invalidMeasure"
        else:
            if len(name) > 128 or not name.isprintable():
                raise ValueError(f"Invalid group label at record {count} (128 printable characters max)")
            if name not in groups:
                if len(groups) >= MAX_GROUPS:
                    raise ValueError("More than 10,000 groups. Choose a coarser dimension.")
                groups[name] = [Stats() for _ in totals]
            value = Decimal(raw)
            groups[name][index].add(value)
            totals[index].add(value)
            continue
        excluded[reason] += 1
        if excluded[reason] <= 5:
            examples.setdefault(reason, []).append(count)

    if any(not item.count for item in totals):
        raise ValueError("Each selected period needs valid records. Check columns and number format.")
    accepted = sum(item.count for item in totals)
    if count != accepted + outside + sum(excluded.values()):
        raise ValueError("Record counts do not reconcile")
    for i, item in enumerate(totals):
        if item.total != sum(group[i].total for group in groups.values()):
            raise ValueError("Group totals do not reconcile")

    ranked = sorted(groups, key=lambda name: (
        not groups[name][-1].count, -groups[name][-1].total, name))
    return {
        "version": 1, "source": {"sha256": source.digest.hexdigest(), "bytes": source.size},
        "parameters": {"measure": args.measure, "group": args.group, "compare": args.compare,
                       "unit": args.unit, "format": args.input.suffix.lower()[1:]},
        "records": {"read": count, "accepted": accepted, "outside": outside,
                    "excluded": dict(excluded), "exampleRecords": examples},
        "totals": comparison(totals),
        "groups": [{"name": name, **comparison(groups[name])} for name in ranked],
    }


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
    measure = params["measure"]
    dimension = params["group"]
    scope = f"{measure} / {unit}" if unit else measure
    if compare:
        scope += f"     •     {compare[0]}    {compare[1]} → {current}"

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
             text("PRESSJET   /   INFORMES" if es else "PRESSJET   /   REPORTS", 10, TEAL, True),
             text("SHA-256    " + summary["source"]["sha256"][:16], 9, MUTED)),
        text(title, 26, INK, True, marginTop=21),
        text(scope, 11, MUTED, marginTop=3),
        node("view", {"flexDirection": "row", "gap": 8, "marginTop": 18}, *cards),
    ]
    if es:
        caption = f"{dimension}   /   {len(shown)} de {len(groups)} grupos por total actual"
    else:
        caption = f"{dimension}   /   {len(shown)} of {len(groups)} groups by current total"
    blocks.append(text(caption, 12, INK, True, marginTop=22, marginBottom=10))

    blocks.extend(breakdown(groups, shown, dimension, current, compare, measure, es))
    blocks.append(audit_notes(counts, es))
    page = node("page", {"padding": 40, "fontFamily": "Archivo", "fontSize": 10,
                         "lineHeight": 1.3, "color": INK}, *blocks, size="A4")
    return node("document", {}, page, title=title, lang=language)


def breakdown(groups, shown, dimension, current, compare, measure, es):
    blocks = []
    # Chart only observed values. The table retains the exact numbers and missing groups.
    visible = [entry for entry in shown if entry["current"]]
    if len(visible) > 1 and any(Decimal(item["current"]["total"]) for item in visible):
        series = []
        if compare and all(item["previous"] for item in visible):
            series.append({"name": compare[1], "color": "#A6B9CA",
                           "values": [float(item["previous"]["total"]) for item in visible]})
        series.append({"name": current, "color": TEAL,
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
    if compare:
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


def audit_notes(counts, es):
    reasons = {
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
    lines = [text(audit, 10, INK, True)]
    if details:
        lines.append(text(details, 9, "#914309", marginTop=4))
    lines.append(text(footer, 9, MUTED, marginTop=4))
    return node("view", {"marginTop": 20, "paddingTop": 11, "borderTopWidth": 1,
                         "borderTopColor": "#BBCDD3"}, *lines, wrap=False)


def save(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def publish(args, summary):
    # Private staging keeps failed checks and concurrent renders out of the destination.
    with tempfile.TemporaryDirectory(dir=args.out.parent) as directory:
        stage = Path(directory)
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("--measure", required=True, help="column to sum")
    parser.add_argument("--group", required=True, help="grouping column")
    parser.add_argument("--compare", nargs=3, metavar=("COLUMN", "PREVIOUS", "CURRENT"))
    parser.add_argument("--unit", default="")
    parser.add_argument("--title")
    parser.add_argument("--lang", choices=("en", "es"), default="en")
    parser.add_argument("--out", type=Path, required=True, help="new output directory")
    parser.add_argument("--cli", help="verified PressJet executable for layout check and PDF")
    args = parser.parse_args()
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
    try:
        with localcontext() as context, args.input.open("rb") as stream:
            # 16 integer digits + 6 fractional digits + at most 10 digits of row count.
            context.prec = 40
            summary = analyze(Source(stream), args)
            publish(args, summary)
    except (OSError, ValueError, csv.Error, RecursionError, subprocess.SubprocessError) as error:
        parser.error(str(error))
    print(args.out / ("report.pdf" if args.cli else "document.json"))


if __name__ == "__main__":
    main()
