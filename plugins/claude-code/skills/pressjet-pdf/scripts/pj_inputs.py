"""Validated local readers and the versioned close recipe."""
import hashlib
import json
import re
import sqlite3
import zipfile
from datetime import date, datetime
from decimal import Decimal

MAX_BYTES = 1024 ** 3
MAX_COLUMNS = 256
MAX_RECORD = 256 * 1024
MAX_GROUPS = 10000


def unique_fields(pairs):
    record = dict(pairs)
    if len(record) != len(pairs):
        raise ValueError("Duplicate JSON key")
    return record


def reject_constant(value):
    raise ValueError(f"Invalid JSON number: {value}")


def config(path):
    with path.open("rb") as stream:
        data = stream.read(65537)
    if len(data) > 65536:
        raise ValueError("Configuration exceeds 64 KiB")
    result = json.loads(data, object_pairs_hook=unique_fields, parse_constant=reject_constant)
    if not isinstance(result, dict) or type(result.get("version")) is not int or result["version"] != 1:
        raise ValueError("Expected configuration version 1")
    return result


def label(value):
    return (isinstance(value, str) and 0 < len(value) <= 100
            and value.strip() == value and value.isprintable())


def keys(data, allowed, required=()):
    if not isinstance(data, dict) or set(data) - set(allowed) or set(required) - set(data):
        raise ValueError(f"Expected fields {', '.join(allowed)}. Required: {', '.join(required)}")


def recipe(args):
    r = config(args.recipe) if args.recipe else {}
    if r:
        basic = ("measure", "group", "unit", "title", "lang", "compare")
        options = ("version", "decimal", "delimiter", "currencyColumn", "key", "duplicates",
                   "columns", "brand", "excel", "calendar", "cost", "inference", "forecast",
                   "backend", "lookup", "spill", "labels")
        keys(r, basic + options, ("measure", "group"))
        for name in basic:
            if getattr(args, name) is not None:
                raise ValueError("Choose either a recipe or inline report settings")
            setattr(args, name, r.get(name))
        for key in ("measure", "group", "unit", "title", "currencyColumn", "key", "cost"):
            if key in r and not label(r[key]):
                raise ValueError(f"Invalid field: {key}")
        if "compare" in r and (not isinstance(args.compare, list) or len(args.compare) != 3 or not all(map(label, args.compare))):
            raise ValueError("compare needs a column, previous and current labels")
    if not args.measure or not args.group:
        raise ValueError("Provide --measure and --group or a recipe")
    if args.lang is None:
        args.lang = "en"
    if args.lang not in ("en", "es"):
        raise ValueError("Expected en or es")
    if args.unit is None:
        args.unit = ""
    if r.get("decimal", ".") not in (".", ",") or r.get("delimiter", ",") not in (",", ";", "\t"):
        raise ValueError("Unsupported decimal mark or delimiter")
    if "currencyColumn" in r and not re.fullmatch("[A-Z]{3}", args.unit):
        raise ValueError("currencyColumn requires a three-letter currency unit")
    if r.get("duplicates", "error") not in ("error", "keep", "drop-identical"):
        raise ValueError("Invalid duplicate policy")
    if "duplicates" in r and "key" not in r:
        raise ValueError("A duplicate policy requires a transaction key")
    if type(r.get("spill", False)) is not bool:
        raise ValueError("spill must be a boolean")
    if "columns" in r:
        columns = r["columns"]
        if (not isinstance(columns, list) or not columns or not all(map(label, columns))
                or len(set(columns)) != len(columns)):
            raise ValueError("Expected a unique list of column names")
    if "labels" in r:
        keys(r["labels"], ("measure", "group", "period"))
        if not all(map(label, r["labels"].values())):
            raise ValueError("Invalid display labels")
    if "brand" in r:
        brand = r["brand"]
        keys(brand, ("name", "color"), ("name", "color"))
        if not label(brand["name"]) or not re.fullmatch("#[0-9a-fA-F]{6}", str(brand["color"])):
            raise ValueError("Provide a brand name and hex color")
    if "calendar" in r:
        calendar = r["calendar"]
        keys(calendar, ("date", "startMonth", "through"), ("date", "through"))
        start = calendar.get("startMonth", 1)
        if type(start) is not int or not 1 <= start <= 12 or not label(calendar["date"]):
            raise ValueError("Invalid fiscal calendar")
        if not label(calendar["through"]):
            raise ValueError("Declare the last complete date")
        date.fromisoformat(calendar["through"])
        if args.compare and args.compare[0] != "fiscalQuarter":
            raise ValueError("Use fiscalQuarter with calendar")
    if "lookup" in r:
        keys(r["lookup"], ("key", "value"), ("key", "value"))
        if (not all(map(label, r["lookup"].values())) or not args.lookup
                or r["lookup"]["key"] == r["lookup"]["value"]):
            raise ValueError("Declare a lookup key and value and supply --lookup")
    elif args.lookup:
        raise ValueError("Declare lookup in the recipe")
    suffix = args.input.suffix.lower()
    if ("excel" in r) != (suffix == ".xlsx"):
        raise ValueError("Excel input requires an excel recipe with sheet and range")
    if "backend" in r and (suffix != ".parquet" or r["backend"] not in ("polars", "duckdb")):
        raise ValueError("Choose duckdb or polars for Parquet")
    if "decimal" in r and suffix not in (".csv", ".tsv"):
        raise ValueError("Custom decimal marks apply only to CSV and TSV")
    if "cost" in r and r["cost"] == args.measure:
        raise ValueError("Choose separate cost and revenue fields")
    if "delimiter" in r and suffix != ".csv":
        raise ValueError("Custom delimiters apply only to CSV")
    return r


def scalar(value):
    if value is None:
        return ""
    if isinstance(value, (datetime, date)):
        return value.date().isoformat() if isinstance(value, datetime) and not value.time() else value.isoformat()
    if isinstance(value, bool):
        return str(value)
    if isinstance(value, (Decimal, float)):
        if isinstance(value, Decimal) and abs(value.as_tuple().exponent) > 128:
            raise ValueError("Decimal exponent outside range")
        return format(Decimal(str(value)), "f")
    if isinstance(value, (str, int)):
        return str(value)
    raise ValueError("Only scalar fields are supported")


def validate_header(names, required, recipe):
    if not names or len(names) > MAX_COLUMNS or not all(map(label, names)):
        raise ValueError("Expected 1 to 256 named columns")
    if len(set(names)) != len(names):
        raise ValueError("Duplicate column name")
    if not required.issubset(names):
        raise ValueError("Missing columns: " + ", ".join(sorted(required.difference(names))))
    if "columns" in recipe and set(names) != set(recipe["columns"]):
        raise ValueError("Source columns changed since the recipe was approved")


def excel(path, spec):
    import openpyxl
    from openpyxl.utils.cell import range_boundaries
    from openpyxl.xml import DEFUSEDXML
    if not DEFUSEDXML:
        raise ValueError("Enable defusedxml for Excel")
    keys(spec, ("sheet", "range"), ("sheet", "range"))
    if not label(spec["sheet"]) or not label(spec["range"]):
        raise ValueError("Provide a worksheet and range")
    left, top, right, bottom = range_boundaries(spec["range"])
    if (not all((left, top, right, bottom)) or not 1 <= left <= right <= 16384
            or not 1 <= top < bottom <= 1048576 or right-left+1 > MAX_COLUMNS
            or (bottom-top+1)*(right-left+1) > 2_000_000):
        raise ValueError("Choose a bounded Excel range with header and up to 2M cells")
    with zipfile.ZipFile(path) as archive:
        parts = archive.infolist()
        if (len(parts) > 2048 or len(set(archive.namelist())) != len(parts)
                or sum(p.file_size for p in parts) > 64 * 1024**2
                or any(p.flag_bits & 1 or p.file_size > 500 * max(1, p.compress_size)
                       or p.filename.endswith("vbaProject.bin") for p in parts)):
            raise ValueError("Workbook exceeds archive limits, contains macros or is encrypted")
    book = openpyxl.load_workbook(path, read_only=True, data_only=False, keep_links=False)
    try:
        if spec["sheet"] not in book.sheetnames:
            raise ValueError("Unknown worksheet")
        sheet = book[spec["sheet"]]
        for cells in sheet.iter_rows(min_row=top, max_row=bottom, min_col=left, max_col=right):
            if any(cell.data_type in ("f", "e") for cell in cells):
                raise ValueError("Formula or error in selection. Export reviewed values first.")
            yield [scalar(cell.value) for cell in cells]
    finally:
        book.close()


def parquet(path, backend, required, recipe):
    # Only an internally named local snapshot is passed to either engine.
    if backend == "polars":
        import polars as pl
        frame = pl.scan_parquet(path, glob=False)
        names = frame.collect_schema().names()
        validate_header(names, required, recipe)
        if "key" in recipe:
            required = names
        for batch in frame.select(pl.selectors.by_name(*sorted(required))).collect_batches(chunk_size=4096):
            yield from batch.iter_rows(named=True)
    else:
        import duckdb
        settings = {"threads": 2, "memory_limit": "256MB", "max_temp_directory_size": "1GB",
                    "temp_directory": str(path.parent / "spill"), "autoload_known_extensions": False,
                    "autoinstall_known_extensions": False}
        with duckdb.connect(config=settings) as db:
            db.execute("SET allowed_paths = ?", [[str(path)]])
            db.execute("SET enable_external_access = false")
            relation = db.read_parquet(str(path))
            validate_header(relation.columns, required, recipe)
            columns = relation.columns if "key" in recipe else sorted(required)
            # Treat each field as one quoted identifier, including names with dots.
            projection = ", ".join('"' + name.replace('"', '""') + '"' for name in columns)
            cursor = db.execute(f"SELECT {projection} FROM read_parquet(?)", [str(path)])
            while batch := cursor.fetchmany(4096):
                for row in batch:
                    yield dict(zip(columns, row))


def binary_records(source, suffix, required, recipe, work):
    snapshot = work / ("input" + suffix)
    with snapshot.open("xb") as target:
        while chunk := source.stream.read(1024**2):
            source.size += len(chunk)
            if source.size > MAX_BYTES:
                raise ValueError("Input exceeds 1 GiB")
            source.digest.update(chunk)
            target.write(chunk)
    if suffix == ".xlsx":
        rows = excel(snapshot, recipe["excel"])
        header = next(rows, [])
        validate_header(header, required, recipe)
        data = (dict(zip(header, row)) for row in rows)
    else:
        data = parquet(snapshot, recipe.get("backend", "duckdb"), required, recipe)
    for row in data:
        clean = {key: scalar(value) for key, value in row.items()}
        if sum(len(v.encode()) for v in clean.values()) > MAX_RECORD:
            raise ValueError("Record exceeds 256 KiB")
        yield clean


class Index:
    """Use an isolated, disk-backed index for deduplication, joins and grouped spill."""

    def __init__(self, work):
        self.db = sqlite3.connect(work / "ledger.sqlite")
        self.db.executescript("""
            PRAGMA journal_mode=OFF;
            PRAGMA synchronous=OFF;
            PRAGMA cache_size=-8192;
            PRAGMA max_page_count=524288;
            PRAGMA temp_store=FILE;
            CREATE TABLE seen (id TEXT PRIMARY KEY, digest BLOB) WITHOUT ROWID;
            CREATE TABLE lookup (id TEXT PRIMARY KEY, value TEXT) WITHOUT ROWID;
            CREATE TABLE ledger (name TEXT, period INTEGER, value TEXT, cost TEXT);
        """)

    def add_lookup(self, key, value):
        if not key or not value or max(len(key), len(value)) > 128:
            raise ValueError("Invalid lookup key or label")
        try:
            self.db.execute("INSERT INTO lookup VALUES (?,?)", (key, value))
        except sqlite3.IntegrityError as exc:
            raise ValueError("Duplicate lookup key would multiply transactions") from exc

    def lookup(self, key):
        found = self.db.execute("SELECT value FROM lookup WHERE id=?", (key,)).fetchone()
        if not found:
            raise ValueError("Unmatched lookup key")
        return found[0]

    def duplicate(self, key, row, policy):
        if not key or len(key) > 256:
            raise ValueError("Missing or oversized transaction key")
        digest = hashlib.sha256(json.dumps(row, sort_keys=True).encode()).digest()
        if self.db.execute("INSERT OR IGNORE INTO seen VALUES (?,?)", (key, digest)).rowcount:
            return False
        original = self.db.execute("SELECT digest FROM seen WHERE id=?", (key,)).fetchone()[0]
        if policy == "error" or original != digest:
            raise ValueError("Duplicate or conflicting transaction key")
        return True
