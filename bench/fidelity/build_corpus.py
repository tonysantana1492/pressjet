"""Materializes the fidelity corpus.

    python3 bench/fidelity/build_corpus.py <outdir>

`corpus.json` lists every fixture. A `path` starting with `@build/` is generated into `<outdir>`
(the lease set, the 80-row table and the synthetic invoices and report); any other path is
relative to the repository root. `load(outdir)` generates what is missing and returns the list
with absolute paths. Generation is deterministic.
"""
import importlib.util
import json
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PREFIX = "@build/"


def node(kind, properties, children):
    return {"type": kind, "properties": properties, "children": children}


def text(style, content):
    return node("text", {"style": style}, [content])


def page(children):
    """Mirrors `page` in crates/pressjet-engine/examples/speed.rs."""
    footer = node("text", {"fixed": True, "pageNumberText": "Page {pageNumber} of {totalPages}",
                           "style": {"position": "absolute", "bottom": 24, "left": 48, "right": 48,
                                     "textAlign": "right", "fontSize": 8}}, [])
    body = node("page", {"size": "A4", "style": {"fontFamily": "Archivo", "fontSize": 10, "lineHeight": 1.4,
                                                  "padding": 48, "paddingBottom": 60}}, [footer] + children)
    return {"version": 1, "layout": node("document", {"title": "Speed"}, [body])}


def invoice(rows):
    """Mirrors `invoice` in speed.rs: a repeated header row and `rows` unbreakable rows."""
    def cell(value, width):
        return text({"flex": 1} if width is None else {"width": width}, value)

    def row(values, fixed):
        return node("view", {"fixed": fixed, "wrap": False,
                             "style": {"flexDirection": "row", "gap": 8, "paddingVertical": 4,
                                       "borderBottomWidth": 0.5, "borderBottomColor": "#dddddd"}},
                    [cell(values[0], None), cell(values[1], 40.0), cell(values[2], 70.0)])

    table = [row(["Item", "Qty", "Price"], True)]
    table += [row([f"Freight charge {i}, pallet and handling", "2", f"{i}.50"], False) for i in range(rows)]
    return page([node("view", {}, table)])


def report(sections):
    """Mirrors `report` in speed.rs: headings and justified paragraphs."""
    paragraph = ("The carrier shall deliver the goods in the condition received, and any claim for "
                 "loss or damage must be made in writing within nine months of delivery, with the bill of lading "
                 "and the invoice attached. Charges not paid within thirty days carry interest at the rate stated.")
    body = []
    for i in range(sections):
        body.append(text({"fontSize": 12, "fontWeight": "bold", "marginTop": 10}, f"{i}. Terms"))
        body.append(text({"textAlign": "justify", "marginBottom": 6}, f"{paragraph} {paragraph}"))
        body.append(text({"textAlign": "justify", "marginBottom": 6}, paragraph))
    return page(body)


def _module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.path.insert(0, str(path.parent))
    try:
        spec.loader.exec_module(module)
    finally:
        sys.path.remove(str(path.parent))
    return module


def _dump(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")


def generate(out):
    out.mkdir(parents=True, exist_ok=True)
    subprocess.run([sys.executable, str(ROOT / "bench/leases/build.py"), str(out)], check=True,
                   stdout=subprocess.DEVNULL)
    (out / "table-80-rows.html").write_text(
        _module("invoice_check", ROOT / "bench/leases/invoice_check.py").table_html(), encoding="utf-8")
    for rows in (1, 100, 500, 6600):
        _dump(out / f"invoice-{rows}.json", invoice(rows))
    _dump(out / "report-240.json", report(240))


def load(out):
    out = pathlib.Path(out).resolve()
    generate(out)
    fixtures = json.loads((HERE / "corpus.json").read_text(encoding="utf-8"))["fixtures"]

    def resolve(path):
        if path is None:
            return None
        return str(out / path[len(PREFIX):]) if path.startswith(PREFIX) else str(ROOT / path)

    return [{**f, "path": resolve(f["path"]), "data": resolve(f["data"])} for f in fixtures]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: build_corpus.py <outdir>")
    for fixture in load(pathlib.Path(sys.argv[1])):
        print(fixture["id"], "ok", fixture["path"])
