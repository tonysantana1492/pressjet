"""Worker job frames for the `speed` cases, as `pressjet worker` reads them from the HTTP process.

    python3 bench/perf/worker_frames.py <case> <jobs> <out>

writes <jobs> copies of the case's frame to <out>. The documents are those of
crates/pressjet-engine/examples/speed.rs; the frame layout is crates/pressjet-server/src/protocol.rs
(`read_job`). Used by profile.sh --worker and allocator.py.
"""

import base64
import json
import struct
import sys
import zlib

# speed.rs's LIMITS: pages, pixels, nodes, response bytes.
LIMITS = (2000, 24_000_000, 1_000_000, 1 << 30)
GENERATE, HTML = 1, 7


def node(kind, properties, children):
    return {"type": kind, "properties": properties, "children": children}


def text(style, content):
    return node("text", {"style": style}, [content])


def page(children):
    footer = node("text", {"fixed": True, "pageNumberText": "Page {pageNumber} of {totalPages}",
                           "style": {"position": "absolute", "bottom": 24, "left": 48, "right": 48,
                                     "textAlign": "right", "fontSize": 8}}, [])
    page = node("page", {"size": "A4", "style": {"fontFamily": "Archivo", "fontSize": 10, "lineHeight": 1.4,
                                                 "padding": 48, "paddingBottom": 60}}, [footer, *children])
    return {"version": 1, "layout": node("document", {"title": "Speed"}, [page])}


def invoice(rows):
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
    paragraph = ("The carrier shall deliver the goods in the condition received, and any claim for "
                 "loss or damage must be made in writing within nine months of delivery, with the bill of lading "
                 "and the invoice attached. Charges not paid within thirty days carry interest at the rate stated.")
    body = []
    for i in range(sections):
        body += [text({"fontSize": 12, "fontWeight": "bold", "marginTop": 10}, f"{i}. Terms"),
                 text({"textAlign": "justify", "marginBottom": 6}, f"{paragraph} {paragraph}"),
                 text({"textAlign": "justify", "marginBottom": 6}, paragraph)]
    return page(body)


def logo_png():
    # The 200x80 gradient of speed.rs's logo_png; the pixels match, the zlib stream may not.
    rows = b"".join(b"\0" + bytes(v for x in range(200) for v in (x * 255 // 199, y * 255 // 79, (x + y) % 256, 255))
                    for y in range(80))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    return base64.b64encode(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 200, 80, 8, 6, 0, 0, 0))
                            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")).decode()


def html_invoice(rows, logo=None):
    logo = f"<img src='data:image/png;base64,{logo}' width='200' height='80' alt='Logo'>" if logo else ""
    body = "".join(f"<tr><td>Freight charge {i}, pallet and handling</td><td>2</td><td>{i}.50</td></tr>"
                   for i in range(rows))
    return ("<meta charset='utf-8'><style>@page { size: A4; margin: 36pt }\n"
            "body { font-family: Archivo; font-size: 10pt }\n"
            "table { width: 100%; border-collapse: collapse }\n"
            "td, th { padding: 4pt; text-align: left; border-bottom: 0.5pt solid #dddddd }\n"
            "tr { break-inside: avoid }</style>\n"
            f"{logo}<table><thead><tr><th>Item</th><th>Qty</th><th>Price</th></tr></thead><tbody>{body}</tbody></table>")


def frame(name):
    """One job frame: operation, limits, no verification scope, the anonymous cache scope, body,
    no attachments, no trailer."""
    kind, _, size = name.rpartition("-")
    if kind == "invoice":
        operation, body = GENERATE, invoice(int(size))
    elif kind == "report":
        operation, body = GENERATE, report(int(size))
    elif kind == "html-invoice":
        operation, body = HTML, {"version": 1, "html": html_invoice(int(size))}
    elif name == "invoice-logo-png":
        operation, body = HTML, {"version": 1, "html": html_invoice(30, logo_png())}
    else:
        raise SystemExit(f"no job frames for {name}")
    data = json.dumps(body, separators=(",", ":")).encode()
    return (struct.pack("<BQQQQB8s8sI", operation, *LIMITS, 0, bytes(8), bytes(8), len(data)) + data
            + struct.pack("<I", 0) + b"\0")


if __name__ == "__main__":
    name, jobs, path = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    with open(path, "wb") as out:
        out.write(frame(name) * jobs)
