"""Self-contained print probes for fragmentation, form appearance, clipping and media."""

from itertools import product


def cases():
    items = {}

    def add(key, body, style="", w=392, h=286, m="25pt"):
        assert key not in items, key
        items[key] = (
            f'<!doctype html><html lang="en"><meta charset="utf-8"><title>Print probe</title><style>@page{{size:{w}pt {h}pt;margin:{m}}}body{{margin:0;font:12pt/16pt Arial}}{style}</style><body>{body}</body></html>'
        )

    for n, h, pg, prefix, case in product(
        (2, 3, 5), (29, 43, 64, 78), (254, 319), (0, 39), range(3)
    ):
        rows = ""
        for i in range(15):
            a = f'<td rowspan="{min(n,15-i)}">Key{i:02}</td>' if i % n == 0 else ""
            b = f"<td>Line{i:02}</td><td>Sum{i:02}</td>"
            if case == 2 and i % 3 == 1:
                b = f'<td colspan="2">Total{i:02}</td>'
            rows += "<tr>" + a + b + "</tr>"
        header = (
            "<thead><tr><th>A</th><th>B</th><th>C</th></tr></thead>"
            if case != 1
            else ""
        )
        body = f'<div style="height:{prefix}pt"></div><table>{header}<tbody>{rows}</tbody></table><div>Done</div>'
        add(
            f"rows-{n}-{h}-{pg}-{prefix}-{case}",
            body,
            f"table{{width:100%;border-collapse:collapse}}td,th{{border:1pt solid;padding:0}}th{{height:23pt}}td{{height:{h}pt}}",
            h=pg,
        )
    for layout, gap, h, pg, rule in product(
        ("flex", "grid", "pair"), (4, 9, 14), (16, 28, 39, 52), (263, 326), range(4)
    ):
        main = {
            "flex": "display:flex;flex-direction:column",
            "grid": "display:grid",
            "pair": "display:grid;grid-template-columns:1fr 1fr",
        }[layout]
        div = [
            "margin:2pt 0 3pt",
            "border:1pt solid;box-sizing:border-box",
            "padding:2pt 0;break-inside:avoid",
            "margin-top:5pt;break-inside:avoid",
        ][rule]
        body = (
            "<div>Start</div><main>"
            + "".join(f"<div>Box{i:02}</div>" for i in range(19))
            + "</main><div>Stop</div>"
        )
        add(
            f"{layout}-{gap}-{h}-{pg}-{rule}",
            body,
            f"main{{{main};gap:{gap}pt}}main div{{height:{h}pt;{div}}}",
            h=pg,
        )
    for kind, w, fs, t in product(
        range(3), (60, 76, 98, 122, 151, 172), (10, 13, 15), range(6)
    ):
        css = [
            "letter-spacing:.5pt",
            "letter-spacing:1.5pt",
            "letter-spacing:-.6pt",
            "font-family:monospace",
            "font-weight:bold",
            "font-style:italic",
        ][t]
        control = [
            '<input name=q value="Miami Bay Avenue 17">',
            "<textarea name=q>Miami Bay Avenue 17 Palm Lake</textarea>",
            "<select name=q><option value=fl selected>Miami Bay Avenue 17</option></select>",
        ][kind]
        add(
            f"field-{kind}-{w}-{fs}-{t}",
            "<div>Top</div>" + control + "<div>Bottom</div>",
            f"input,textarea,select{{font:{fs}pt/18pt Arial;width:{w}pt;{css}}}",
        )
    rules = [
        "height:0;overflow:clip",
        "height:0;overflow-y:clip",
        "height:0;overflow:visible hidden",
        "height:0;overflow:hidden visible",
        "height:0;overflow:hidden;padding:0 5%",
        "height:0;overflow:hidden;padding-bottom:0%",
        "height:0;overflow:hidden;padding-block:0",
        "height:0;overflow:hidden;min-height:0%",
        "height:0;overflow:hidden;overflow-y:visible",
        "height:0;overflow-y:hidden;overflow:visible",
        "height:0;overflow:hidden auto",
        "height:0;overflow:auto",
        "max-height:0;overflow:hidden",
        "height:0;overflow:hidden;min-height:18pt",
        "height:0;overflow:hidden;padding-bottom:19pt",
        "height:0;overflow:hidden;padding-top:19pt",
        "clip-path:inset(0 50%)",
        "clip-path:inset(100% 0 0 0 round 3px)",
        "clip-path:inset(0 0 0 100%)",
        "clip-path:inset(75% 0 30% 0)",
        "clip-path:inset(0 60% 0 45%)",
        "clip-path:inset(50% 1px)",
        "clip-path:inset(0 100% 0 2px)",
        "clip-path:inset(50% -4pt)",
        "clip-path:inset(0)",
        "clip-path:inset(0 0 0 0 round 3pt)",
        "clip-path:inset(0 0 100% 0);clip-path:none",
        "opacity:0%",
        "visibility:collapse",
        "display:none",
        "content-visibility:hidden;contain-intrinsic-size:20pt",
        "transform:scaleY(0)",
    ]
    for j, rule in enumerate(rules):
        for t, child in enumerate(
            [
                "<div>Token</div>",
                "<input name=hidden value=Token>",
                '<span style="visibility:visible">Token</span>',
                "<button>Token</button>",
            ]
        ):
            add(
                f"mask-{j}-{t}",
                f"<div>Above</div><section>{child}</section><div>Below</div>",
                f"section{{{rule}}}",
            )
    for w, margin, tx, rule in product(
        (305, 354, 411, 523), (12.3, 19.6, 27.2), range(6), range(3)
    ):
        transform = [
            "scaleX(.85)",
            "scaleX(1.12)",
            "translateX(10pt) scaleX(.95)",
            "translateX(-13pt)",
            "scaleX(.92) translateX(7pt)",
            "none",
        ][tx]
        extra = ["", "text-indent:-4pt", "overflow:hidden"][rule]
        content = " ".join(f"R{i:02}" for i in range(1, 41))
        add(
            f"edge-{w}-{margin}-{tx}-{rule}",
            f"<section><div>{content}</div></section><div>Done</div>",
            f"section{{margin-left:14pt;transform-origin:left top;transform:{transform}}}section div{{white-space:nowrap;width:142.4pt;{extra}}}",
            w=w,
            m=f"24pt {margin}pt 24pt 28pt",
        )
    for width, height in ((612, 792), (360, 240), (375, 500)):
        from fractions import Fraction

        ratio = Fraction(width, height)
        a, b = ratio.numerator, ratio.denominator
        tests = [
            "hover",
            "any-hover",
            "any-hover:none",
            "pointer",
            "any-pointer:fine",
            "any-pointer:none",
            "pointer:coarse",
            "prefers-contrast:no-preference",
            "inverted-colors:none",
            "forced-colors",
            "update:none",
            "overflow-block:paged",
            "overflow-inline:none",
            "scripting:enabled",
            "color-index:0",
            "grid:0",
            "resolution:3.125dppx",
            "min-resolution:301dpi",
            "color-gamut:rec2020",
            "prefers-color-scheme:light",
            "prefers-reduced-transparency:no-preference",
            "display-mode:browser",
            "dynamic-range:standard",
            f"{a}/{b} <= aspect-ratio <= {a}/{b}",
            f"{a}.00001/{b} < aspect-ratio",
            f"aspect-ratio >= {a}.00001/{b}",
            f"aspect-ratio:{a*1000}/{b*1000}",
            f"min-aspect-ratio:{a*1000}.0001/{b*1000}",
            f"width:{width}pt",
            f"height:{height}pt",
        ]
        for i, test in enumerate(tests):
            for invert in (0, 1):
                inv = "not " if invert else ""
                add(
                    f"query-{width}-{i}-{invert}",
                    '<div>First</div><div id="flag">Flag</div><div>Last</div>',
                    f"#flag{{display:none}}@media {inv}print and ({test}){{#flag{{display:block}}}}",
                    w=width,
                    h=height,
                )
    for side, prefix, i, variable in product(
        ("before", "after"), ("break", "page-break"), range(14), (0, 1)
    ):
        value = [
            "always",
            "page",
            "avoid-page",
            "avoid-column",
            "column",
            "recto",
            "verso",
            "left",
            "right",
            "all",
            "revert-layer",
            "unset",
            "nonsense",
            "auto",
        ][i]
        term = "var(--choice)" if variable else value
        style = f"section{{--choice:{value};break-{side}:page;{prefix}-{side}:{term}}}"
        add(
            f"break-{side}-{prefix}-{i}-{variable}",
            "<div>First</div><section>Middle</section><div>Last</div>",
            style,
        )
    for cols, count, h, rule in product((2, 3), (8, 15, 23), (24, 37, 58), range(4)):
        extra = ["", "break-inside:avoid", "margin:3pt 0", "padding:3pt 0"][rule]
        content = "".join(f"<div>Cell{i:02}</div>" for i in range(count))
        add(
            f"columns-{cols}-{count}-{h}-{rule}",
            f"<div>Before</div><main>{content}</main><div>After</div>",
            f"main{{column-count:{cols};column-gap:15pt}}main div{{height:{h}pt;{extra}}}",
        )
    for paper, n, kind in product((243, 315), (7, 12, 16, 21), range(6)):
        body = (
            "<div>Start</div>"
            + "".join(
                f"<section><div>Title{i:02}</div><div>Text{i:02}</div></section>"
                for i in range(n)
            )
            + "<div>End</div>"
        )
        opt = [
            "section{break-inside:avoid}",
            "section div:first-child{break-after:avoid}",
            "section{margin-bottom:7pt;break-inside:avoid}",
            "section{padding:3pt;border:1pt solid;break-inside:avoid}",
            "section div+div{break-before:avoid}",
            "section:nth-child(5n){break-before:page}",
        ][kind]
        add(f"page-{paper}-{n}-{kind}", body, "section div{height:19pt}" + opt, h=paper)
    return items
