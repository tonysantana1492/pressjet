"""Synthetic HTML near print line, clip and page boundaries."""

from collections import Counter
from itertools import product
import math


def html(body, css="", height=252, width=408, lang="en"):
    return (
        f'<!DOCTYPE html><html lang="{lang}"><head><meta charset="utf-8"><title>Proof</title>'
        f"<style>@page{{size:{width}pt {height}pt;margin:18pt}}body{{margin:0;font:11pt/15pt Arial;color:#141b25}}"
        "p{margin:0}" + css + "</style></head><body>" + body + "</body></html>"
    )


def generate():
    for face, sz, lh, rows, align in product(
        ("Arial", "serif", "monospace"),
        (10, 13.5),
        (1.15, 2.15),
        (1, 2, 4),
        ("baseline", "middle", "top"),
    ):
        yield (
            "mixedarea",
            html(
                f'<div>Begin</div><section>Prefix <textarea name="note" rows="{rows}" cols="10">One</textarea> Suffix</section><div>Finish</div>',
                f"section{{font:{sz}pt/{lh} {face}}}textarea{{vertical-align:{align}}}",
            ),
        )
    for n, lh, rows, w in product(range(7), (1, 1.65), (1, 3), (84, 131)):
        # start near a real page boundary
        yield (
            "edgearea",
            html(
                f'<div style="height:{132 + n * 6}pt">Start</div><textarea rows="{rows}" name="msg">Red Fox</textarea><div>After</div>',
                f"body{{font:12pt/{lh} Arial}}textarea{{width:{w}pt}}",
            ),
        )
    for align, mode, rows, wrap in product(
        ("block", "inline-block"),
        ("content-box", "border-box"),
        (1, 2, 4),
        ("soft", "off"),
    ):
        v = "Northwind express 219\nHarbor 52\nSouthbound 314\nFinal"
        yield (
            "cliparea",
            html(
                f'<div>Before</div><textarea rows="{rows}" wrap="{wrap}" name="report">{v}</textarea><div>After</div>',
                f"textarea{{display:{align};box-sizing:{mode};width:106pt;padding:3pt 7pt;border:2px solid #245;font:11pt/16pt monospace}}",
            ),
        )
    for border, pad, width, span, rtl in product(
        (1, 2, 3), (1, 4.5), (135.5, 238, 347), (0, 1, 2, 3), (0, 1)
    ):
        mid = [
            "<td>Data</td><td>Lake</td><td>22</td>",
            "<td colspan=2>Extended warranty</td><td>33</td>",
            "<td>Item</td><td colspan=2>Amount outstanding</td>",
            "<td colspan=3>Signed by supervisor</td>",
        ][span]
        yield (
            "colspan",
            html(
                f"<table><tr><td>Name</td><td>Street</td><td>Cost</td></tr><tr>{mid}</tr></table><p>End</p>",
                f"table{{border-collapse:collapse;width:{width}pt;direction:{'rtl' if rtl else 'ltr'};font:10.5pt Arial}}td{{border:{border}px solid #495;padding:{pad}px}}",
            ),
        )
    for w, pad, b, mid in product((190, 320), (2, 5), (1, 3), (1, 2, 3, 4)):
        items = "".join(
            f"<tr><td>C{i}</td><td>Item{i} service {1000 + i}</td><td>{320 + i}</td></tr>"
            for i in range(1, 17)
        )
        yield (
            "ledger",
            html(
                "<table><thead><tr><th>Ref</th><th>Detail</th><th>USD</th></tr></thead><tbody>"
                + items
                + "</tbody><tfoot><tr><td colspan=2>Balance</td><td>924</td></tr></tfoot></table><p>Summary</p>",
                f"table{{border-collapse:collapse;width:{w}pt;font:10pt/13pt Arial}}th,td{{padding:{pad}px;border:{b}px solid #666}}th{{background:#dae3f0}}tr{{break-inside:avoid}}",
                height=209 + mid * 6,
            ),
        )
    for face, space, letter, width, kind in product(
        ("Arial", "serif", "monospace"),
        (-1, 0, 2),
        (-0.25, 1),
        (155, 168, 217),
        ("space", "break"),
    ):
        sep = " " if kind == "space" else "\n   "
        bits = sep.join(
            f"<span>{v}</span>" for v in ["A01", "B02", "C03", "D04", "E05", "F06"]
        )
        yield (
            "inline",
            html(
                f"<div>{bits}</div><p>After</p>",
                f"div{{width:{width}pt;font:12pt/17pt {face};word-spacing:{space}pt;letter-spacing:{letter}pt}}span{{display:inline-block;background:#eff5fa;width:48pt;vertical-align:top}}",
            ),
        )
    for face, sz, gap, space in product(
        ("Arial", "serif", "monospace"), (10, 13), (" ", "\n"), (0, 1.2)
    ):
        bits = gap.join(f'<span id="v{i}">T{i}</span>' for i in range(12))
        yield (
            "spacing",
            html(
                f"<div>{bits}</div>",
                f"div{{font:{sz}pt/16pt {face};word-spacing:{space}pt}}span{{display:inline-block;width:20pt}}",
            ),
        )
    for lang, wrap, width, value in product(
        ("en", "en-GB", "es"),
        ("auto", "manual"),
        (55, 81, 100, 129, 152),
        (
            "Today notwithstanding our initial agreement remaining representatives await approval.",
            "Conscientious internationalisation and hyphenation examples.",
            "Una administración responsable y extraordinariamente profesional.",
            "Account extra&shy;ordinary rules revised.",
        ),
    ):
        yield (
            "hyphens",
            html(
                "<div>" + value + "</div><p>Footer</p>",
                f"div{{width:{width}pt;hyphens:{wrap};font:11pt/14pt serif}}",
                lang=lang,
            ),
        )
    for style, typ, qty in product(
        (
            "display:none",
            "visibility:hidden",
            "opacity:0",
            "clip-path:inset(100%)",
            "height:0;overflow:hidden",
            "transform:scale(0)",
            "visibility:visible",
        ),
        ("plain", "input", "textarea", "select"),
        (1, 3),
    ):
        item = {
            "plain": "<span>Token</span>",
            "input": '<input name="p" value="Token">',
            "textarea": '<textarea name="p">Token</textarea>',
            "select": '<select name="p"><option selected>Token</option></select>',
        }[typ]
        yield (
            "hidden",
            html(
                '<p>Before</p><div class="hide">'
                + "<div>" * qty
                + item
                + "</div>" * qty
                + "</div><p>After</p>",
                f".hide{{{style}}}",
            ),
        )
    for flex, align, dir_, gap in product(
        ("flex", "grid"),
        ("flex-start", "center", "space-between", "space-around"),
        ("ltr", "rtl"),
        (0, 3, 7.5),
    ):
        yield (
            "columns",
            html(
                "<main><div>Alpha</div><div>Beta</div><div>Gamma</div></main><p>After</p>",
                f"main{{display:{flex};justify-content:{align};direction:{dir_};gap:{gap}pt;grid-template-columns:54pt 89pt 51pt;width:321pt}}div{{background:#dae5f0;padding:3pt}}",
            ),
        )
    for family, group, rows, keep in product(
        ("serif", "Arial"), ("p", "div"), (7, 8, 9, 11), ("avoid", "auto")
    ):
        units = "".join(
            f'<{group} class="piece">Entry{i}<br>Detail{i}</{group}>'
            for i in range(rows)
        )
        yield (
            "breaks",
            html(
                "<h2>Entries</h2>" + units + "<p>Closed</p>",
                f"h2{{font-size:13pt;margin:0 0 7pt}}.piece{{font:10.5pt/15.5pt {family};break-inside:{keep};margin:5.25pt 0;orphans:1;widows:1}}",
            ),
        )
    for size, columns, direction, rule in product(
        (9, 12), (2, 3), ("ltr", "rtl"), (0, 1, 2)
    ):
        body = " ".join(f"word{i:02}" for i in range(1, 58))
        yield (
            "multicol",
            html(
                "<section>" + body + "</section><p>End</p>",
                f"section{{font:{size}pt/1.4 Arial;columns:{columns};column-gap:11pt;column-rule:{rule}px solid #a30;direction:{direction}}}",
            ),
        )
    for mode, density, offset in product(
        ("calc(100% - 9pt)", "70%", "100%"), (1, 2, 3, 4), (0.125, 0.25, 0.5, 0.75)
    ):
        yield (
            "subpixel",
            html(
                "<main><i>From</i><b>Center</b><span>End</span></main>",
                f"main{{width:{mode};margin-left:{offset}pt;padding:{density + offset}pt;display:flex;justify-content:space-between;align-items:baseline;border:{density}px solid #345}}",
            ),
        )
    for kind, css, width in product(
        ("checkbox", "radio", "text", "date", "select", "password"),
        ("", "padding:3px 6px", "transform:translate(4px,6px)", "font:14pt serif"),
        (80, 137),
    ):
        elem = (
            '<select name="ans"><option value="yes">Yes</option><option selected value="no">No</option></select>'
            if kind == "select"
            else f'<input type="{kind}" name="ans" value="{ {"date": "2026-03-15", "password": "Secret801"}.get(kind, "Alpha") }" checked>'
        )
        yield (
            "widget",
            html(
                "<p>Before</p>" + elem + "<div>After</div>",
                f"input,select{{width:{width}pt;{css}}}",
            ),
        )
    for pattern, scale, margin in product(
        ("fixed", "absolute", "sticky"), (1, 0.75, 1.25), (0, 2.5, 11)
    ):
        yield (
            "position",
            html(
                '<section>Start</section><div>Marker</div><p>First</p><p class="next">Second</p>',
                f"div{{position:{pattern};top:{margin}pt;right:12pt;transform:scale({scale});color:#1248a2}}.next{{break-before:page}}",
            ),
        )
    for size, lang, text in product(
        (9, 11, 13),
        ("en", "es", "ar"),
        (
            "ABC café 1234 ﬁnd",
            "Árbol mañana €, 42",
            "North شرق 123",
            "Delta שלום 2026",
            "A\u00a0B A\u200bB A\u202fB",
        ),
    ):
        yield (
            "unicode",
            html(
                '<section dir="auto">' + text + "</section><p>After</p>",
                f"section{{font:{size}pt/1.3 Arial,sans-serif;width:95pt}}",
                lang=lang,
            ),
        )

    for face, size, leading, rows in product(
        ("Arial", "serif"), (11, 14), (1.5, 2.1), (1, 2)
    ):
        for left in (50, 54, 58, 62, 66, 70, 74, 78, 82, 86, 90, 94):
            yield (
                "strut",
                html(
                    f'<header>Intro</header><section>Left <textarea name="area" rows="{rows}" cols="8">Text</textarea> Right</section><p>Final</p>',
                    f"header{{height:{216 - left}pt}}section{{font:{size}pt/{leading} {face}}}",
                ),
            )
    for face, ws, ls, count in product(
        ("serif", "Arial", "monospace"), (0, 2), (0.5, 1), (3, 4)
    ):
        adv = (
            {"serif": 3, "Arial": 569 / 2048 * 12, "monospace": 1229 / 2048 * 12}[face]
            + ws
            + ls
        )
        fit = 48 * count + adv * (count - 1)
        for residual in (-0.25, 0.125, 1, 2, 3, 4, 6, 9):
            w = round(fit + residual, 4)
            body = " ".join(f"<span>Q{i}</span>" for i in range(1, 2 * count + 1))
            yield (
                "wrap",
                html(
                    f"<header>Intro</header><section>{body}</section><p>Final</p>",
                    f"header{{height:163pt}}section{{width:{w}pt;font:12pt/17pt {face};word-spacing:{ws}pt;letter-spacing:{ls}pt}}span{{display:inline-block;width:48pt;vertical-align:top}}",
                ),
            )
    for layout, place, number, size in product(
        ("absolute", "fixed"), (0, 1, 2), (2, 3, 4, 5), (1, 0.9)
    ):
        marker = "<div>Anchor</div>"
        body = "".join(
            f"<p>Page{i}</p>" + (marker if i == min(place + 1, number) else "")
            for i in range(1, number + 1)
        )
        yield (
            "anchor",
            html(
                body,
                f"p:not(:first-child){{break-before:page}}div{{position:{layout};top:12pt;right:10pt;transform:scale({size})}}",
            ),
        )


def short_cases():
    counts = Counter()
    result = {}
    seen = set()
    for family, source in generate():
        if source in seen:
            continue
        seen.add(source)
        counts[family] += 1
        result[f"{family}-{counts[family]:03}"] = source
    return result


def long_cases():
    for n in (120, 480, 960):
        for k, rule in [
            (
                "ledger",
                "table{width:100%;border-collapse:collapse;font:10pt/14pt Arial}td,th{padding:3px;border:1px solid #456}tr{break-inside:avoid}",
            ),
            ("paragraphs", ".block{break-inside:avoid;padding:2pt 0}"),
            (
                "coupons",
                "section{width:205.5pt;font:12pt/17pt serif;letter-spacing:0.5pt}span{display:inline-block;width:48pt;vertical-align:top}",
            ),
            (
                "cards",
                "section{width:205.5pt;font:12pt/17pt serif;letter-spacing:0.5pt}span{display:inline-block;width:48pt;vertical-align:top}",
            ),
        ]:
            if k == "ledger":
                body = (
                    "<table><thead><tr><th>Serial</th><th>Item</th><th>Rate</th></tr></thead><tbody>"
                    + "".join(
                        f"<tr><td>R{i:04}</td><td>Line item {i}</td><td>{i * 3}.00</td></tr>"
                        for i in range(n)
                    )
                    + "</tbody></table>"
                )
            elif k == "paragraphs":
                body = "".join(
                    f'<div class="block">R{i:04} <strong>Amount</strong> {i * 3}.00<br>State approved</div>'
                    for i in range(n)
                )
            elif k == "coupons":
                body = "".join(
                    f"<section><span>R{i:04}</span> <span>Fee</span> <span>Unit</span> <span>Sum</span> <span>Net</span> <span>Due</span> <span>Tax</span> <span>Paid</span></section>"
                    for i in range(n)
                )
            else:
                body = "".join(
                    f"<section><span>R{i:04}</span> <span>Fee</span> <span>Unit</span> <span>Sum</span></section>"
                    for i in range(n)
                )
            yield (
                k + "-" + str(n),
                html(body + "<p>Closed</p>", rule, height=792, width=612),
            )


def fractional_cases():
    for count, face, wordspace, offset in product(
        (5, 7),
        ("serif", "Arial", "monospace"),
        (0, 1.25),
        (-0.5, -0.015625, 0.015625, 0.5),
    ):
        space = {"serif": 3, "Arial": 569 / 2048 * 12, "monospace": 1229 / 2048 * 12}[
            face
        ] + wordspace
        width = 32 * count + space * (count - 1) + offset
        tags = " ".join(f"<span>W{i}</span>" for i in range(count * 2))
        yield (
            "fit",
            html(
                "<header>First</header><section>" + tags + "</section><p>Last</p>",
                f"header{{height:163pt}}section{{width:{width:.6f}pt;font:12pt/17pt {face};word-spacing:{wordspace}pt}}span{{display:inline-block;width:32pt;vertical-align:top}}",
            ),
        )
    for size, lh, rows, left in product(
        (10, 13.25), (1.2, 2.25), (1, 3), (40, 50, 60, 70)
    ):
        yield (
            "note",
            html(
                f'<div>First</div><section>A <textarea rows="{rows}" cols="7" name="area">Text</textarea> B</section><p>Last</p>',
                f"div{{height:{216 - left}pt}}section{{font:{size}pt/{lh} Arial}}",
            ),
        )
    for value, align, w in product(
        ("auto", "manual", "none"), ("left", "justify"), (60, 88, 121, 167)
    ):
        yield (
            "copy",
            html(
                "<div>Independent internationalisation considerations under review.</div><p>Last</p>",
                f"div{{width:{w}pt;hyphens:{value};text-align:{align};font:11pt/14pt serif}}",
            ),
        )
    for width, direction, size, span in product(
        (189.375, 271.5, 340), ("rtl", "ltr"), (1, 2), (1, 2)
    ):
        cells = (
            "<td colspan=2>Final cost</td><td>12</td>"
            if span == 2
            else "<td>Tax</td><td>Local</td><td>12</td>"
        )
        yield (
            "invoice",
            html(
                f"<table><tr><td>Ref</td><td>Service</td><td>Price</td></tr><tr>{cells}</tr></table><p>Total</p>",
                f"table{{border-collapse:collapse;width:{width}pt;direction:{direction}}}td{{border:{size}px solid;padding:2.25pt 3pt}}",
            ),
        )


def additional_cases():
    out = {f"{f}-{i:03}": x for i, (f, x) in enumerate(fractional_cases(), 1)}
    assert len(set(out.values())) == len(out) == 128
    return out


def boundary_cases():
    for count, face, adv, offset in product(
        (4, 6), ("serif", "monospace"), (0, 0.75), (-0.125, -0.03125, 0.03125, 0.125)
    ):
        gap = {"serif": 3, "monospace": 1233 / 2048 * 12}[face] + adv
        width = count * 39 + (count - 1) * gap + offset
        tags = "  \n ".join(f"<span>K{i:02}</span>" for i in range(count * 2))
        yield "rows", html(
            "<header>Intro</header><article>" + tags + "</article><p>Done</p>",
            f"header{{height:162.5pt}}article{{width:{width}pt;font:12pt/17pt {face};letter-spacing:{adv}pt}}span{{width:39pt;display:inline-block;vertical-align:top}}",
        )
    for loc, join, w, align in product(
        ("", ' lang="en"'), ("auto", "manual"), (77, 109, 142, 184), ("left", "justify")
    ):
        yield "language", html(
            f"<p{loc}>Internationalisation requires careful consideration of unfamiliar terminology.</p><div>Closing</div>",
            f"p{{width:{w}pt;hyphens:{join};text-align:{align};font:11pt/15pt serif}}",
        )
    for direction, kind, gap, flow in product(
        ("ltr", "rtl"), ("grid", "flex"), (1.25, 6.75), ("space-between", "center")
    ):
        yield "direction", html(
            "<section><div>Alpha</div><div>Beta</div><div>Gamma</div></section><p>Done</p>",
            f"section{{width:257.25pt;display:{kind};direction:{direction};gap:{gap}pt;justify-content:{flow};grid-template-columns:repeat(3,43pt)}}div{{width:43pt}}",
        )
    for rows, face, left in product(
        (1, 2), ("Arial", "serif"), (43.25, 51.25, 59.25, 67.25)
    ):
        yield "memo", html(
            f'<header>Notes</header><section>Start <textarea name="n" rows="{rows}" cols="9">Memo</textarea> End</section><p>Next</p>',
            f"header{{height:{216-left}pt}}section{{font:12.5pt/1.8 {face}}}",
        )


def additional_boundaries():
    out = {f"{f}-{i:03}": x for i, (f, x) in enumerate(boundary_cases(), 1)}
    assert len(set(out.values())) == len(out) == 96
    return out


def stress_inputs():
    # 48: compare explicitly tagged and inherited runs and author soft hyphens.
    for (loc, copy), width, align, breaks in product(
        (
            (
                "en-US",
                "Unexpected internationalisation and extra&shy;ordinary responsibilities.",
            ),
            ("es", "Internacionalización extraordinariamente cuidadosa y responsable."),
            (
                "de",
                "Außergewöhnliche Versicherungsbedingungen nachvollziehbar erklärt.",
            ),
            ("fr", "Considérations particulièrement importantes et internationales."),
        ),
        (86.25, 133.5, 170.75),
        ("left", "justify"),
        ("auto", "manual"),
    ):
        yield "local", html(
            f'<p lang="{loc}">{copy}</p><div>Approved</div>',
            f"p{{width:{width}pt;text-align:{align};font:11.25pt/14.5pt serif;hyphens:{breaks}}}",
        )
    # 48: subpixel line-fitting boundaries at noninteger em sizes.
    for (face, em), size, tracking, offset in product(
        (("Arial", 569), ("monospace", 1233), ("serif", 512)),
        (10.25, 12.625),
        (-0.125, 0.375),
        (-0.0625, -0.01171875, 0.01171875, 0.0625),
    ):
        unit = 0.75 / 64
        width = (
            5 * 36
            + 4
            * math.ceil((math.floor(size / unit) * unit * em / 2048 + tracking) / unit)
            * unit
            + offset
        )
        boxes = " \n ".join(f"<b>C{i:02}</b>" for i in range(15))
        yield "threshold", html(
            f"<header>Lead</header><section>{boxes}</section><div>After</div>",
            f"header{{height:151pt}}section{{font:{size}pt/17pt {face};width:{width}pt;letter-spacing:{tracking}pt}}b{{display:inline-block;width:36pt;font-weight:normal;vertical-align:top}}",
        )
    # 48: a control immediately after a kernable letter near the page break.
    for prefix, row, face, left, va in product(
        ("A", "V", "Pay"),
        (1, 2),
        ("Arial", "serif"),
        (42.5, 56.125),
        ("baseline", "middle"),
    ):
        yield "control", html(
            f'<header>Review</header><div>{prefix} <textarea rows="{row}" cols="8" name="remark">Notes</textarea> OK</div><p>Finish</p>',
            f"header{{height:{216-left}pt}}div{{font:12.25pt/1.35 {face}}}textarea{{vertical-align:{va}}}",
        )
    # 48: nested direction and spans, fractional and odd borders.
    for direction, width, border, span, pad in product(
        ("ltr", "rtl"), (158.25, 213.125, 269.625), (1, 2), (1, 2), (0.75, 2.125)
    ):
        rest = (
            '<td colspan="2">Outstanding due</td>'
            if span == 2
            else "<td>Amount</td><td>Due</td>"
        )
        yield "bidi", html(
            f'<table dir="{direction}"><tr><td>Key</td><td>Owner</td><td>Price</td></tr><tr><td>R01</td>{rest}</tr></table><p>End</p>',
            f"table{{width:{width}pt;border-collapse:collapse;font:10.25pt/14pt Arial}}td{{border:{border}px solid #345;padding:{pad}pt}}",
        )

    # Intrinsic input widths and kerning of the adjacent space.
    for kind, size in product(
        ("text", "email", "url", "tel", "search"), ("", ' size="10"')
    ):
        yield "intrinsic", html(
            f'<section>Label <input type="{kind}" name="ref"{size} value="Name"> After</section>',
            "section{font:12pt/18pt serif}",
        )


def stress_cases():
    a = {f"{name}-{i:03}": s for i, (name, s) in enumerate(stress_inputs(), 1)}
    assert len(a) == len(set(a.values())) == 202
    return a


def fractional_inputs():
    for lang, text, w, align in product(
        ("en", "en-GB", "es", "de"),
        (
            "Internationalisation and hyphenation of longer words.",
            "Publicación extra&shy;ordinaria de documentos internacionales.",
        ),
        (96.5, 147.25, 185.875),
        ("left", "justify"),
    ):
        yield "nested", html(
            f'<article><p lang="{lang}">{text}</p></article><div>Tail</div>',
            f"article{{width:{w}pt;font:10.75pt/14.25pt serif;hyphens:auto;text-align:{align}}}",
        )
    for direction, width, lines, edge in product(
        ("ltr", "rtl"), (201.125, 249.375, 305.625), (2, 5), (1, 2)
    ):
        entries = "".join(
            f"<tr><td>K{i}</td><td>Part {i}</td><td>{20+i}.50</td></tr>"
            for i in range(lines)
        )
        yield "subtotal", html(
            f'<table><tbody>{entries}<tr><td colspan="2">Final amount</td><td>USD</td></tr></tbody></table><p>Signed</p>',
            f"table{{direction:{direction};width:{width}pt;border-collapse:collapse;font:10.5pt/13.5pt Arial}}td{{border:{edge}px solid #567;padding:1.875pt}}",
        )
    for prefix, rows, size, offset in product(
        ("A", "Yes", "To"), (1, 2), (10.75, 13.125), (0.25, 0.625)
    ):
        yield "field", html(
            f'<header>Ref</header><section>{prefix} <textarea name="comment" rows="{rows}" cols="12">Checked</textarea> End</section><p>Final</p>',
            f"header{{height:{153+offset}pt}}section{{font:{size}pt/1.6 Arial}}",
        )
    for face, boxes, delta, lh in product(
        ("serif", "Arial"), (3, 5), (-0.125, 0.125), (15.25, 16.5)
    ):
        space = 3 if face == "serif" else 3.33984375
        width = boxes * 39.75 + (boxes - 1) * space + delta
        labels = "  ".join(f"<span>L{i:02}</span>" for i in range(boxes * 3))
        yield "breakpoint", html(
            f"<header>Heading</header><section>{labels}</section><div>Signed</div>",
            f"header{{height:162.25pt}}section{{width:{width}pt;font:12pt/{lh}pt {face}}}span{{display:inline-block;vertical-align:top;width:39.75pt}}",
        )


def widget_boundary_cases():
    cases = {
        f"{name}-{i:03}": raw for i, (name, raw) in enumerate(fractional_inputs(), 1)
    }
    assert len(cases) == len(set(cases.values())) == 112
    return cases


def additional_print_inputs():
    for family, size, width, label in product(
        ("Arial", "serif"), (10.125, 11.5, 13.375), (101.25, 138.75), ("Über", "Before")
    ):
        yield "region", html(
            f'<header>{label}</header><div dir="auto">A شرق 15</div><div dir="auto">Delta שלום 2026</div><p>After</p>',
            f"div{{font:{size}pt/1.4 {family};width:{width}pt}}",
        )
    for angle, size, rows, align in product(
        ("Normal", "42"), (9.75, 11.125, 12.5), (1, 3), ("middle", "baseline")
    ):
        yield "forms", html(
            f'<div>Start</div><article>{angle} <textarea name="status" rows="{rows}" cols="9">Café unit</textarea> End</article><p>Signed</p>',
            f"article{{font:{size}pt/1.5 Arial}}textarea{{vertical-align:{align}}}",
        )
    for w, pad, kind, label in product(
        (87.125, 131.5), (1, 3, 4), ("text", "email"), ("Order", "Region")
    ):
        yield "inset", html(
            f'<header>Invoice</header><input type="{kind}" name="addr" value="{label}"><p>End</p>',
            f"input{{width:{w}pt;padding:{pad}px 4px}}",
        )
    for lines, w, rate in product((2, 5, 9), (221.25, 302.75), (0.5, 0.75, 1, 1.5)):
        rows = "".join(
            f"<tr><td>{i}</td><td>Item{i}</td><td>{i*100}</td></tr>"
            for i in range(lines)
        )
        yield "rules", html(
            f'<table>{rows}<tr><td colspan="2">Total</td><td>USD</td></tr></table><p>Closed</p>',
            f"table{{border-collapse:collapse;width:{w}pt}}td{{border:{rate}pt solid #253646;padding:1.25pt}}",
        )


def additional_print_cases():
    cases = {
        f"{family}-{i:03}": s
        for i, (family, s) in enumerate(additional_print_inputs(), 1)
    }
    assert len(cases) == len(set(cases.values())) == 96
    return cases


def extended_inputs():
    for w, pad, gap, mode in product(
        (357, 408, 489),
        (1.875, 2.75, 3.75),
        (0.625, 0.75, 0.875),
        ("100%", "calc(100% - 9pt)"),
    ):
        yield "flex", html(
            "<main><i>First</i><b>Memo</b><span>End</span></main>",
            f"main{{display:flex;justify-content:space-between;align-items:baseline;width:{mode};margin-left:{gap}pt;padding:{pad}pt;border:2px solid #345}}",
            width=w,
        )
    for rows, sz, align, top in product(
        (1, 2, 4), (10.75, 12.25, 13.25), ("middle", "baseline"), (32.25, 144.125)
    ):
        yield "author", html(
            '<header>ID</header><section>Owner <textarea rows="%d" cols="12" name="o">Review</textarea> OK</section><div>End</div>'
            % rows,
            f"header{{height:{top}pt}}section{{font:{sz}pt/1.55 Arial}}textarea{{vertical-align:{align}}}",
        )
    for x, width, lang in product(
        ("First شرق 42", "Plan שלום 12", "Café déjà vu"),
        (107.25, 152.875),
        ("ar", "en", "he"),
    ):
        yield "locale", html(
            f'<section dir="auto">{x}</section><div>All</div>',
            f"section{{font:11.375pt/13.5pt Arial;width:{width}pt}}",
            lang=lang,
        )
    for n, b, p in product((6, 13, 25), (1, 2), (1.125, 1.375, 2.125)):
        body = "".join(
            f"<tr><td>N{i:03}</td><td>Item {i}</td><td>{i*4}.00</td></tr>"
            for i in range(n)
        )
        yield "charge", html(
            "<table><thead><tr><th>Order</th><th>Part</th><th>Price</th></tr></thead>"
            + body
            + "</table><p>Issued</p>",
            f"table{{border-collapse:collapse;width:256.375pt;font:10.25pt/13pt Arial}}th,td{{padding:{p}pt;border:{b}px solid #567}}",
        )
    for k, size, pad in product(
        ("password", "date", "text"), (9.75, 12.25, 13.5), (1.5, 2.5)
    ):
        v = "2026-11-28" if k == "date" else "Secret801" if k == "password" else "Order"
        yield "entry", html(
            f'<section><input name="doc" type="{k}" value="{v}"></section><div>Finish</div>',
            f"input{{font:{size}pt serif;width:138.125pt;padding:{pad}px 3px}}",
        )


def extended_cases():
    cases = {f"{f}-{i:03}": s for i, (f, s) in enumerate(extended_inputs())}
    assert len(cases) == len(set(cases.values())) == 144
    return cases
