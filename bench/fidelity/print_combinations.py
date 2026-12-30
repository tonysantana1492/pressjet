"""Independent print variants for cascading conditions and page boundaries."""

from itertools import product


def cases(round_id):
    items = {}
    second = round_id == 2
    width, height, margin = (468, 318, 21) if second else (420, 300, 24)

    def add(key, body, style="", paper=height):
        assert key not in items
        items[key] = (
            '<!doctype html><html lang="en"><meta charset="utf-8"><title>Print cases</title>'
            f"<style>@page{{size:{width}pt {paper}pt;margin:{margin}pt}}"
            "body{margin:0;font:12pt/16pt Arial}"
            f"{style}</style><body>{body}</body></html>"
        )

    features = [
        "orientation",
        "prefers-color-scheme",
        "prefers-contrast",
        "prefers-reduced-transparency",
        "overflow-block",
        "overflow-inline",
        "update",
        "scripting",
        "grid",
        "color-index",
        "display-mode",
        "dynamic-range",
        "color-index:0",
        "max-color-index:0",
        "color-index <= 0",
        "0 <= color-index < 2",
        "resolution:300dpi",
        "resolution:3.125x",
        "min-resolution:2dppx",
        "prefers-reduced-motion",
        "any-hover:hover",
        "pointer:fine",
        "forced-colors:none",
        "color-gamut:srgb",
        "monochrome:0",
        "color:8",
        "orientation:landscape",
        "orientation:portrait",
        "prefers-color-scheme:dark",
        "prefers-contrast:more",
    ]
    for i, feature in enumerate(features):
        if second:
            queries = [
                f"only print and ({feature})",
                f"not all and ({feature})",
                f"(({feature}) or (width < 1pt)) and (color)",
                f"print and (not (({feature}) and (color)))",
            ]
        else:
            queries = [
                f"({feature})",
                f"not print and ({feature})",
                f"(height < 10pt) or ({feature})",
                f"print and (({feature}) or (orientation:portrait))",
            ]
        for j, query in enumerate(queries):
            add(
                f"media-{i}-{j}",
                '<div>Start</div><div id="flag">Match</div><div>End</div>',
                f"#flag{{display:none}}@media {query}{{#flag{{display:block}}}}",
            )
    masks = [
        "transform:scale(0%)",
        "transform:scale(100%,0%)",
        "transform:scaleX(0%)",
        "transform:translateX(2pt) scaleY(0)",
        "transform:scale(0) rotate(15deg)",
        "transform:matrix(0,0,0,1,0,0)",
        "transform:matrix(1,1,1,1,0,0)",
        "transform:scale3d(1,0,1)",
        "scale:0",
        "scale:1 0",
        "scale:0% 100%",
        "transform:scale(1)",
        "transform:scaleX(0);transform:none",
        "opacity:-0.25",
        "opacity:0.0%",
        "opacity:1",
        "clip-path:inset(50% 0 round 4px / 2px)",
        "clip-path:circle(0)",
        "clip-path:ellipse(0% 25%)",
        "clip-path:inset(0 51% 2px 49%)",
        "height:0;overflow-y:scroll",
        "height:0;overflow-x:auto",
        "max-height:0;overflow:auto;padding-top:9pt",
        "height:0;min-height:24pt;overflow:hidden",
        "height:0;overflow:visible clip",
        "height:0;overflow:clip visible",
        "content-visibility:hidden;contain-intrinsic-size:50pt 22pt",
        "content-visibility:hidden;contain-intrinsic-height:29pt",
        "visibility:hidden",
        "display:none",
    ]
    for i, rule in enumerate(masks):
        for j, child in enumerate(
            [
                "<div>Token</div>",
                "<input name=hidden value=Token>",
                '<span style="visibility:visible">Token</span>',
                "<button>Token</button>",
            ]
        ):
            if second:
                child = f"<div>{child}</div>"
                rule_css = f".shell{{{rule}}}"
            else:
                rule_css = f"section{{{rule}}}"
            add(
                f"mask-{i}-{j}",
                f'<div>Start</div><section class="shell">{child}</section><div>End</div>',
                rule_css,
            )
    for k, control in enumerate(
        [
            '<input name=q value="West Oak Park">',
            "<textarea name=q>West Oak Park Lane</textarea>",
            "<select name=q><option value=oak selected>West Oak Park</option></select>",
        ]
    ):
        for w, fs, style in product(
            (133, 187) if second else (119, 168), (11, 14), range(4)
        ):
            extra = [
                "font-weight:700",
                "letter-spacing:.75pt",
                "font-style:italic",
                "font-family:monospace",
            ][style]
            add(
                f"field-{k}-{w}-{fs}-{style}",
                f"<div>Before</div>{control}<div>After</div>",
                f"input,textarea,select{{width:{w}pt;font:{fs}pt/18pt Arial;{extra}}}",
            )
    for n, h, extra in product((10, 16) if second else (9, 14), (23, 36, 51), range(3)):
        blocks = "".join(f"<div>Entry{i:02}</div>" for i in range(n))
        rule = ["", "break-inside:avoid", "padding:2pt 0;break-inside:avoid"][extra]
        for l, layout in enumerate(
            [
                "display:grid;grid-template-columns:1fr 1fr;gap:6pt",
                "display:flex;flex-direction:column;gap:6pt",
                "display:grid;gap:6pt",
            ]
        ):
            add(
                f"flow-{l}-{n}-{h}-{extra}",
                f"<div>Head</div><main>{blocks}</main><div>Foot</div>",
                f"main{{{layout}}}main div{{height:{h}pt;{rule}}}",
            )
        for cols in (2, 3):
            add(
                f"balance-{cols}-{n}-{h}-{extra}",
                f"<div>Head</div><main>{blocks}</main><div>Foot</div>",
                f"main{{column-count:{cols};column-gap:12pt}}main div{{height:{h}pt;{rule}}}",
            )
    for span, h, n, header in product(
        (2, 3), (27, 49, 62), (10, 14) if second else (9, 13), (0, 1)
    ):
        head = "<thead><tr><th>Ref</th><th>Amount</th></tr></thead>" if header else ""
        rows = ""
        for i in range(n):
            label = (
                f'<td rowspan="{min(span,n-i)}">Group{i:02}</td>'
                if i % span == 0
                else ""
            )
            rows += f"<tr>{label}<td>Item{i:02}</td></tr>"
        add(
            f"ledger-{span}-{h}-{n}-{header}",
            f"<div>Head</div><table>{head}<tbody>{rows}</tbody></table><div>Foot</div>",
            f"table{{width:100%;border-collapse:collapse}}td,th{{border:1pt solid;padding:0}}th{{height:21pt}}td{{height:{h}pt}}",
        )
    return items


def invoices(alternate=False):
    """Mix independent layout, media and disclosure controls on the same page."""
    items = {}
    for index, (paper, rows, cols, rule, condition) in enumerate(
        product(
            (
                ("456pt 320pt", "342pt 480pt")
                if alternate
                else ("400pt 300pt", "330pt 460pt")
            ),
            (6, 14) if alternate else (5, 11),
            (1, 2),
            (
                (
                    "scale:100% 0%",
                    "transform:scaleY(0) translateX(8pt)",
                    "clip-path:circle(0% at bottom left)",
                    "clip-path:ellipse(0px 12pt at right 2px top 4px)",
                    "transform:matrix(1,2,1,2,4,6)",
                    "max-height:0;overflow:hidden",
                )
                if alternate
                else (
                    "scale:0 1",
                    "transform:translateY(4pt) scaleX(0%)",
                    "clip-path:circle(0 at center)",
                    "clip-path:ellipse(20% 0 at 40% 60%)",
                    "transform:matrix(1,2,2,4,0,0)",
                    "height:0;overflow-y:clip",
                )
            ),
            (
                (
                    "only print and ((color-index:0) and (orientation:landscape))",
                    "(not (color)) or (orientation:portrait)",
                    "not all and (not (grid))",
                )
                if alternate
                else (
                    "print and ((orientation:landscape) or (color-index > 0))",
                    "(not (grid)) and (orientation:portrait)",
                    "not print and (overflow-block:paged)",
                )
            ),
        )
    ):
        cells = "".join(f"<div>Item{i:02}</div>" for i in range(rows))
        items[f"mask-invoice-{index}"] = (
            '<!doctype html><html lang="en"><meta charset="utf-8"><title>Invoice</title>'
            f"<style>@page{{size:{paper};margin:20pt}}body{{margin:0;font:12pt/16pt Arial}}"
            f'aside{{{rule}}}main{{display:grid;grid-template-columns:{" ".join(["1fr"]*cols)};gap:4pt}}'
            "main div{height:25pt;break-inside:avoid}.note{display:none}"
            f"@media {condition}{{.note{{display:block}}}}</style>"
            '<body><div>Invoice</div><div class="note">Printed</div>'
            "<aside><input name=private value=Token></aside>"
            f"<main>{cells}</main><div>Total</div></body></html>"
        )
    return items


def receipts():
    """Combine repeating headers and spanning cells with hidden form content."""
    inputs = {}
    for i, (rule, control, query, rows, columns) in enumerate(
        product(
            (
                "clip-path:circle(0 at 25% 30%)",
                "clip-path:ellipse(12pt 0 at center)",
                "scale:1 0",
                "transform:scale(0,100%) rotate(30deg)",
                "transform:matrix(1,1,1,1,0,0)",
            ),
            (
                "<input name=secret value=Token>",
                "<span>Token</span>",
                "<button>Token</button>",
                "<input type=password name=secret value=Token>",
            ),
            (
                "(color-index < 1) and (not (update))",
                "print and ((grid) or (orientation:portrait))",
                "not print and ((color) or (grid))",
            ),
            (6, 12),
            (2, 3),
        )
    ):
        span = 2
        cells = ""
        for n in range(rows):
            group = (
                f'<td rowspan="{min(rows-n,span)}">Lot{n:02}</td>'
                if n % span == 0
                else ""
            )
            value = (
                f'<td colspan="{columns-1}">Cost{n:02}</td>'
                if n % 3 == 0
                else "".join(f"<td>Col{j}Row{n:02}</td>" for j in range(1, columns))
            )
            cells += f"<tr>{group}{value}</tr>"
        header = "".join(f"<th>Title{j}</th>" for j in range(columns))
        inputs[f"mask-receipt-{i}"] = (
            "<!doctype html><html lang=en><meta charset=utf-8><title>Receipt</title>"
            f"<style>@page{{size:500pt 378pt;margin:23pt}}body{{margin:0;font:12pt/16pt Arial}}"
            f"aside{{{rule}}}header{{display:none}}@media {query}{{header{{display:block}}}}"
            "table{border-collapse:collapse;width:100%}td,th{border:1pt solid;padding:0}"
            f"td{{height:31pt}}th{{height:22pt}}</style><body><div>Summary</div>"
            f"<header>Paid</header><aside>{control}</aside><table><thead><tr>{header}</tr></thead>"
            f"<tbody>{cells}</tbody></table><div>Subtotal</div></body></html>"
        )
    return inputs


def alignments(alternate=False):
    """Measure final-line alignment, inline edges and percentage column boxes."""
    items = {}

    def add(k, body, style):
        items[k] = (
            "<!doctype html><html lang=en><meta charset=utf-8><title>Alignment</title>"
            "<style>@page{size:450pt 340pt;margin:24pt}body{margin:0;font:12pt/1.4 Arial}"
            f"{style}</style><body>{body}</body></html>"
        )

    for base, last, w in product(
        ("left", "justify", "center"),
        ("auto", "left", "right", "center", "justify", "end"),
        (178, 231) if alternate else (150, 212),
    ):
        add(
            f"last-{base}-{last}-{w}",
            "<div>Early stop<br>Now other words flow over a few short lines with distinct names for every token.</div>",
            f"div{{text-align:{base};text-align-last:{last};width:{w}pt}}",
        )
    for edge, fs, small in product(
        ("top", "bottom"), (15, 23) if alternate else (16, 24), (8, 10, 12)
    ):
        add(
            f"inline-{edge}-{fs}-{small}",
            "<div>Before <span>Here</span> After</div><div>End</div>",
            f"body{{font-size:{fs}pt}}span{{font-size:{small}pt;vertical-align:{edge}}}",
        )
    for width, part, pad in product(
        (68, 89) if alternate else (60, 97), (28, 36, 40), (4, 6, 9)
    ):
        add(
            f"track-{width}-{part}-{pad}",
            "<table><tr><td>First</td><td>Second</td><td>Third</td></tr></table>",
            f"table{{width:{width}%;border-collapse:collapse}}td{{padding:4pt {pad}pt;border:1pt solid}}td:first-child{{width:{part}%}}td:last-child{{width:50pt}}",
        )
    for size, n in product((3, 5) if alternate else (2, 4), (2, 4, 6)):
        options = "".join(f"<option>Item{j:02}</option>" for j in range(n))
        add(
            f"list-{size}-{n}",
            f"<div>From <select multiple size={size}>{options}</select> Until</div>",
            "",
        )
    return items
