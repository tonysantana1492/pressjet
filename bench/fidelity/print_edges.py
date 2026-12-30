"""Deterministic, standalone print probes. No remote fonts or resources."""


def documents():
    cases = {}

    def case(group, name, body, css="", size="480pt 300pt", margin="36pt", options=None):
        page = "@page{" + ("size:" + size + ";" if size else "") + "margin:" + margin + "}"
        html = (
            '<!doctype html><html lang="en"><meta charset="utf-8"><title>Audit</title><style>'
            + page
            + "body{margin:0;font:12pt/16pt Arial}"
            + css
            + "</style><body>"
            + body
            + "</body></html>"
        )
        k = f"{group}-{name}"
        assert k not in cases, k
        cases[k] = (group, html, options or {})

    # A narrow element may overflow up to the printable edge. Vary length,
    # indents, alignment, ancestor placement, scale and the clipping glyph.
    line = " ".join(f"T{i:02}" for i in range(1, 61))
    for label, extra in [
        ("normal", ""),
        ("offset", "margin-left:27pt"),
        ("indent", "text-indent:15pt"),
        ("right", "text-align:right"),
        ("center", "text-align:center"),
        ("translated", "transform:translateX(30pt)"),
        ("negative", "margin-left:-18pt"),
        ("padding", "padding-left:13pt"),
        ("tracking", "letter-spacing:1pt"),
        ("hidden", "overflow:hidden"),
        ("absolute", "position:absolute;left:35pt;top:18pt"),
        ("rtl", "direction:rtl"),
        ("pre", "white-space:pre"),
    ]:
        for i, w in enumerate([245, 312, 390, 480, 515, 640]):
            case(
                "nowrap",
                f"{label}-{w}",
                f"<div class=t>{line}</div><div>End</div>",
                ".t{width:112pt;white-space:nowrap;" + extra + "}",
                size=f"{w}pt 300pt",
            )
    for tag in ["span", "b", 'a href="https://example.com/"']:
        for n in [4, 12, 28, 55]:
            body = (
                "Head <"
                + tag
                + " class=t>"
                + " ".join(line.split()[:n])
                + "</"
                + tag.split()[0]
                + "> Tail"
            )
            case("inline", tag[0] + str(n), body, ".t{white-space:nowrap}")
    for margin in ["8pt", "30pt 12pt 40pt 60pt", "0", "24pt 84pt"]:
        for scale in [0.6, 0.9, 1, 1.2, 1.5, 2]:
            case(
                "scale",
                str(len(cases)),
                f"<section>{line}</section><div>Footer</div>",
                "section{white-space:nowrap;width:95pt}",
                margin=margin,
                options={"scale": scale},
            )
    for q in [
        "aspect-ratio:34/44",
        "aspect-ratio:0.7727",
        "aspect-ratio:0.77273",
        "aspect-ratio:0.772727",
        "min-aspect-ratio: 0.77273",
        "max-aspect-ratio:0.772727",
        "aspect-ratio:1",
        "aspect-ratio",
        "max-aspect-ratio:1/0",
        "min-aspect-ratio:0/1",
        "aspect-ratio > 17/22",
        "17/22 = aspect-ratio",
        "1 > aspect-ratio >= 17/22",
        "aspect-ratio: 4 / 3",
        "orientation: landscape",
        "width >= 800px",
        "height >= 1000px",
        "color-gamut:srgb",
        "monochrome:0",
        "min-resolution:3dppx",
        "prefers-reduced-motion: no-preference",
        "prefers-color-scheme: light",
    ]:
        for j, opt in enumerate(
            [{}, dict(landscape=True), dict(width="8in", height="6in"), dict(format="A4")]
        ):
            case(
                "media",
                str(len(cases)),
                "<div>Start</div><div id=x>Yes</div><div>End</div>",
                "#x{display:none}@media print and (" + q + "){#x{display:block}}",
                options=opt,
            )
    for prop in ["break-before", "break-after", "page-break-before", "page-break-after"]:
        for side in ["left", "right", "recto", "verso", "page", "always", "avoid"]:
            for ctx in ["block", "flex", "grid"]:
                case(
                    "sides",
                    prop + "-" + side + "-" + ctx,
                    "<main><div>First</div><div class=m>Middle</div><div>Last</div></main>",
                    f"main{{display:{ctx};flex-direction:column}}.m{{{prop}:{side}}}",
                )
    for h in [24, 36, 40, 54, 60, 74]:
        for style in [
            "",
            "tr{break-inside:avoid}",
            "thead{display:table-row-group}",
            "tr{height:0}",
        ]:
            for typ in ["row", "span", "foot"]:
                body = "<table><thead><tr><th>Code</th><th>Total</th></tr></thead><tbody>"
                for i in range(12):
                    a = (
                        ("<td rowspan=2>Ref%d</td>" % i if i % 2 == 0 else "")
                        if typ == "span"
                        else "<td>Ref%d</td>" % i
                    )
                    body += f"<tr>{a}<td>Cost{i}</td></tr>"
                body += (
                    "</tbody>"
                    + ("<tfoot><tr><td>Sum</td><td>100</td></tr></tfoot>" if typ == "foot" else "")
                    + "</table><div>End</div>"
                )
                case(
                    "table",
                    f"{typ}-{h}-{len(cases)}",
                    body,
                    "table{width:100%;border-collapse:collapse}td,th{padding:0;border:1pt solid;height:"
                    + str(h)
                    + "pt}"
                    + style,
                )
    for layout in ["block", "flex", "grid"]:
        for h in [12, 15, 18, 19, 23, 28, 45]:
            for rule in ["", "gap:4pt", "row-gap:8pt"]:
                case(
                    "flow",
                    layout + str(len(cases)),
                    "<main>"
                    + "".join(f"<div>R{i:02}</div>" for i in range(28))
                    + "</main><div>End</div>",
                    f"main{{display:{layout};flex-direction:column;{rule}}}main div{{height:{h}pt;line-height:12pt}}",
                )
    for i, css in enumerate(
        [
            "",
            "text-transform:uppercase",
            "text-transform:lowercase",
            "text-align:right",
            "text-align:center",
            "font-size:17pt",
            "font-family:monospace",
            "color:transparent",
            "padding:1pt 8pt",
            "direction:rtl",
            "letter-spacing:1.5pt",
            "text-indent:8pt",
        ]
    ):
        for j, elem in enumerate(
            [
                '<input name=x value="Hello World Again">',
                "<button>Save Case</button>",
                '<select name=x><option value="one">April May</option><option>June</option></select>',
                "<textarea name=x rows=2>One Two Three Four Five Six</textarea>",
                "<select name=x size=2><option>North</option><option selected>South</option><option>West</option></select>",
            ]
        ):
            case(
                "control",
                f"{j}-{i}",
                "<div>Before</div>" + elem + "<div>After</div>",
                "input,textarea,button,select{width:94pt;" + css + "}",
            )
    for i, body in enumerate(
        [
            '<input name=x type=number value="1e-3">',
            '<input name=x type=date value="0001-01-01">',
            '<input type=time name=x step=1 value="12:03:00">',
            '<input type=email name=x value="  me@here.org   ">',
            '<input name=x value="Alpha" maxlength=2>',
            '<input name=x type=hidden value="Secret">',
            '<input name=x type=password value="abc🌍xyz">',
            '<textarea name=x placeholder="Hint"></textarea>',
            "<textarea name=x rows=1 wrap=off>A&#10;B&#10;C</textarea>",
            '<select name=x><option selected value="X">Red<option selected value="X">Blue</select>',
            "<select name=x multiple size=2><option selected>X<option>Y<option selected>Z</select>",
            "<select size=1 name=x><option selected hidden>Only</select>",
            '<input name=x type=number value="invalid" placeholder="Amount">',
            '<input name=x type=month value="2024-12">',
            '<input type=search name=x placeholder="Find">',
            '<input name=x type=url value="  https://example.org/path  ">',
        ]
    ):
        for j, attr in enumerate(
            ["", "disabled", "readonly", "hidden", 'style="visibility:hidden"']
        ):
            case(
                "fields",
                f"{i}-{j}",
                "<div>Start</div>" + body.replace("name=x", "name=x " + attr) + "<div>End</div>",
            )
    for i, css in enumerate(
        [
            "display:none",
            "visibility:hidden",
            "visibility:collapse",
            "opacity:0",
            "opacity:0%",
            "color:transparent",
            "color:rgba(10,20,30,0)",
            "font-size:0",
            "content-visibility:hidden",
            "height:0;overflow:hidden",
            "display:contents",
            "clip-path:inset(100%)",
        ]
    ):
        for j, inn in enumerate(
            [
                "<span>Secret</span>",
                '<b style="visibility:visible">Secret</b>',
                '<a href="https://example.com/">Secret</a>',
                "<input name=x value=Secret>",
                "<textarea name=x>Secret</textarea>",
            ]
        ):
            case(
                "hide",
                f"{i}-{j}",
                "<div>Before</div><div class=m>" + inn + "</div><div>After</div>",
                ".m{" + css + "}",
            )
    for i, css in enumerate(
        [
            "",
            "ol{list-style-position:inside}",
            "li{display:block}",
            'li::marker{content:"Item " counter(list-item) " "} ',
            "li:nth-child(2){display:none}",
            "li:nth-child(2){visibility:hidden}",
            "li{list-style-type:upper-roman}",
        ]
    ):
        for j, attrs in enumerate(["start=3", "reversed", "reversed start=4", "start=-2"]):
            case(
                "list",
                f"{i}-{j}",
                f'<ol {attrs}><li>North</li><li>East</li><li value="8">South</li><li>West</li></ol>',
                css,
            )
    for scale in [0.5, 0.75, 1, 1.25, 1.75, 2]:
        for a in ["Letter", "A4", "A5", "Legal"]:
            for land in [False, True]:
                case(
                    "paper",
                    f"{a}-{land}-{scale}",
                    "".join(f"<div>Row{i:03}</div>" for i in range(70)),
                    "body{line-height:18pt}",
                    size=None,
                    options=dict(format=a, landscape=land, scale=scale),
                )
    for ranges in ["1", "2", "2-3", "1,3", "2,2", "3,1", "1,2-4", "3-"]:
        for side in ["right", "page", "left"]:
            case(
                "ranges",
                f"{side}-{ranges}",
                "".join(f"<div>Page{i}</div>" for i in range(1, 5)),
                "div+div{break-before:"
                + side
                + '}@page{@bottom-center{content:counter(page) "/" counter(pages)}}',
                options={"pageRanges": ranges},
            )
    cases.update(edge_cases())
    return cases


def edge_cases():
    d = {}

    def add(group, name, body, style):
        k = group + "-" + name
        h = f"<!doctype html><html lang=en><meta charset=utf-8><title>Audit</title><style>@page{{size:480pt 300pt;margin:36pt}}body{{margin:0;font:12pt/16pt Arial}}{style}</style><body>{body}</body></html>"
        d[k] = (group, h, {})

    for w in [0, 15, 36, 60]:
        for n in [82, 85, 86, 88, 90]:
            line = "A" * (n - 4) + "TAIL"
            for t in ["translate", "scale"]:
                tr = "translateX(-" + str(w) + "pt)" if t == "translate" else "scaleX(.75)"
                add(
                    "transform",
                    f"{t}-{w}-{n}",
                    f"<div class=t>{line}</div><div>End</div>",
                    f".t{{font-family:Courier New;white-space:nowrap;width:132pt;margin-left:{w}pt;transform-origin:left;transform:{tr}}}",
                )
    for i, css in enumerate(
        [
            "white-space:nowrap",
            "white-space:pre",
            "white-space:nowrap;direction:rtl",
            "white-space:nowrap;overflow:hidden",
        ]
    ):
        for j, body in enumerate(["Alpha Beta Gamma Delta Echo Hotel", "X" * 80, "A " * 45]):
            add(
                "partial",
                f"{i}-{j}",
                "<div>Start</div><div class=t>" + body + "</div><div>End</div>",
                ".t{margin-left:-24pt;width:175pt;" + css + "}",
            )
    for side in ["left", "right", "recto", "verso"]:
        for prop in ["break-before", "break-after"]:
            for typ in ["hidden", "abs", "first", "last", "empty"]:
                part = "<div class=t>" + ("" if typ == "empty" else "Middle") + "</div>"
                h = (
                    ("" if typ == "first" else "<div>Start</div>")
                    + part
                    + ("" if typ == "last" else "<div>End</div>")
                )
                rule = {"hidden": "display:none", "abs": "position:absolute;top:90pt"}.get(typ, "")
                add("breakedge", f"{side}-{prop}-{typ}", h, f".t{{{prop}:{side};{rule}}}")
    return d
