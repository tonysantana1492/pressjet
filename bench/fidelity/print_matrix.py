"""Synthetic print inputs. Both renderers receive exactly the same HTML."""


def documents():
    samples = {}

    def case(k, html, css="", size="480pt 300pt", margin="36pt"):
        s = f'<!doctype html><html lang="en"><meta charset="utf-8"><title>Test</title><style>@page{{size:{size};margin:{margin}}}body{{margin:0;font:12pt/16pt Arial}}{css}</style><body>{html}</body></html>'
        assert k not in samples
        samples[k] = s

    def ctrl(k, v, css=""):
        case(k, "<div>Before</div>" + v + "<div>After</div>", css)

    for i, v in enumerate(
        [
            "One\nTwo\nThree",
            "Left   Right",
            "First\n\nLast",
            "   A B   ",
            "One two three four five six seven eight",
            "abcdefghijklmno",
            "One\tTwo",
            "One\nTwo\nHill\nEnd",
            "Uno\nDos\nÁrbol",
        ]
    ):
        for rows in [1, 2, 4]:
            ctrl(f"ta-{i}-{rows}", f"<textarea name=t cols=8 rows={rows}>{v}</textarea>")
    for i, v in enumerate(
        [
            "wrap=off",
            'style="height:38pt"',
            'style="height:15pt"',
            'style="font-size:18pt"',
            'style="line-height:22pt"',
            'style="padding:8pt"',
            'style="width:85pt"',
            "readonly",
            'placeholder="alpha&#10;beta"',
        ]
    ):
        val = "first second third fourth fifth" if i == 0 else "One\nTwo\nThree\nFour" if i != 8 else ""
        ctrl(f"tacss-{i}", f"<textarea name=t cols=10 rows=2 {v}>{val}</textarea>")
    opts = [
        "<option value=X>North<option selected value=X>South<option value=Y>East",
        '<option value="">Choose<option value=A>Ok',
        '<option>First<option selected label="   ">Visible',
        "<option disabled>None<option disabled>All",
        "<option selected disabled>Old<option selected>Current",
        "<option selected>Old<option selected>Current",
        "<option selected hidden>Hidden<option>Visible",
        '<option style="visibility:hidden" selected>Hidden<option>Visible',
        "<optgroup label=Empty></optgroup><optgroup label=Next><option>A</optgroup>",
        "<option selected>One<option selected>Two<option>Three",
        "<option value=A selected>Same<option value=B>Same",
        "<optgroup label=Top><option disabled>Disabled<option>Bottom</optgroup>",
        '<option value="A">Above<option hidden>Secret<option value="B" selected>Below',
        "<option>A<option>B<option>C<option>D<option selected>E",
        "<option>a&nbsp;&nbsp;b</option><option>c",
        '<option value=a label="Short">Other<option value=b selected label="New">Second',
    ]
    for i, v in enumerate(opts):
        for j, attrs in enumerate(["", "size=3", "multiple size=3"]):
            ctrl(f"sel-{i}-{j}", f"<select name=s {attrs}>{v}</select>")
    for typ, values in {
        "number": ["007", "-3.20", "5e4", "abc", "2,03"],
        "date": ["2023-02-29", "2024-02-29", "2024-13-01", "2021-04-31"],
        "time": ["23:59:31.123", "25:00", "14:03:01.500", "10:20:00.010", "12:30:00"],
        "week": ["2021-W53", "2020-W53", "2024-W00"],
        "month": ["2026-13", "2026-04"],
        "datetime-local": ["2026-10-12 20:09:00", "2024-02-30T01:00"],
        "email": [" a@example.com , b@example.com ", "  alpha@example.com "],
        "text": ["first   second", " A&#10;B "],
        "password": ["😀😀", "A&amp;B", "café"],
        "search": ["hello world"],
        "tel": [" +1 123 456 "],
        "file": ["foo.pdf"],
    }.items():
        for i, v in enumerate(values):
            a = "multiple" if (i == 0 and typ in ["file", "email"]) else ""
            ctrl(
                f"input-{typ}-{i}",
                f'<input type="{typ}" {a} name=q value="{v}" style="width:220pt" placeholder="Empty">',
            )
    for i, attrs in enumerate(
        [
            "readonly",
            "disabled",
            "aria-disabled=true",
            'style="opacity:0"',
            "hidden",
            'style="visibility:hidden"',
            'style="display:none"',
            'style="color:transparent"',
            'style="font-size:0"',
        ]
    ):
        ctrl(
            f"inherit-{i}",
            f"<fieldset {attrs}><legend><input name=a value=Alpha></legend><input name=b value=Beta></fieldset>",
        )
    for i, width in enumerate([35, 50, 70, 90, 115, 150]):
        for k, h in [
            ("input", '<input name=x value="North East South West">'),
            ("btn", "<button>North East South West</button>"),
            ("select", "<select name=s><option>North East South West</select>"),
        ]:
            ctrl(f"clip-{k}-{width}", h, f"input,button,select{{width:{width}pt}}")
    for i, q in enumerate(
        [
            "(orientation:landscape)",
            "(width:816px)",
            "(height:1056px)",
            "(width:640px)",
            "(resolution:300dpi)",
            "(resolution >= 2dppx)",
            "(color:8)",
            "not print and (min-width:900px)",
            "(400px < width <= 900px)",
            "(width >= 8.5in)",
            "(min-height:11in)",
            "(color)",
            "(prefers-color-scheme: light)",
            "(aspect-ratio:17/22)",
            "(1dppx <= resolution < 4dppx)",
            "(width:51em)",
            "(width > 50em) and (height > 65em)",
            "(width: 8.5in), (orientation: landscape)",
        ]
    ):
        case(
            "media-" + str(i),
            "<div>Anchor</div><div id=t>Matched</div>",
            f"#t{{display:none}}@media {q}{{#t{{display:block}}}}",
        )
    for i, c in enumerate(
        [
            "visibility:hidden",
            "display:none",
            "opacity:0",
            "color:transparent",
            "font-size:0",
            "content-visibility:hidden",
            "visibility:collapse",
            "opacity:0%",
            "display:contents",
        ]
    ):
        case(
            f"hide-{i}",
            "<div>Before</div><div class=p>Middle <span>Child</span> <input name=x value=Field></div><div>After</div>",
            f".p{{{c}}}.p span{{visibility:visible;color:black;font-size:12pt}}",
        )
    for i, c in enumerate(
        [
            "white-space:pre",
            "white-space:pre-wrap",
            "white-space:pre-line",
            "white-space:break-spaces",
            "white-space:nowrap;overflow:hidden;text-overflow:ellipsis",
            "word-break:break-all",
            "overflow-wrap:anywhere",
            "overflow-wrap:break-word",
            "line-height:24pt",
            "text-transform:capitalize",
            "text-transform:uppercase",
            "letter-spacing:2pt",
            "text-indent:14pt",
        ]
    ):
        case(
            f"text-{i}",
            "<div class=t>one   two\nthree  four Supercalifragilisticexpialidocious five</div><p>End</p>",
            f".t{{width:87pt;{c}}}",
        )
    for i, h in enumerate(
        [
            "<ol start=5 reversed><li>A<li value=3>B<li>C<li>D</ol>",
            "<ol reversed><li>A<li hidden>B<li value=7>C<li>D</ol>",
            "<ol><li>A<ol><li>X<li>Y</ol><li>B</ol>",
            '<ol><li>A<li style="visibility:hidden">B<li>C</ol>',
            '<ol><li>A<li style="display:none">B<li>C</ol>',
            '<ol style="list-style-type:upper-roman" start=4><li>A<li>B</ol>',
            '<ol style="list-style:lower-alpha" start=26><li>A<li>B</ol>',
            '<ol style="list-style:decimal-leading-zero" start=-1><li>A<li>B<li>C</ol>',
        ]
    ):
        case(f"list-{i}", h)
    for hh in [16, 20, 25, 32, 40, 48, 54, 58, 65]:
        for i, additional in enumerate(["", "tr{break-inside:avoid}", "thead{display:table-row-group}"]):
            case(
                f"table-{hh}-{i}",
                "<table><thead><tr><th>Header</th></tr></thead><tbody>"
                + "".join(f"<tr><td>Row{n:02}</td></tr>" for n in range(1, 19))
                + "</tbody><tfoot><tr><td>Footer</td></tr></tfoot></table><div>End</div>",
                f"table{{width:100%;border-collapse:collapse}}th,td{{padding:0;height:{hh}pt}}"
                + additional,
            )
    for i, rule in enumerate(
        [
            "break-before:page",
            "break-after:page",
            "break-inside:avoid",
            "break-before:left",
            "break-before:right",
            "page-break-before:always",
            "page-break-inside:avoid",
            "break-after:avoid",
        ]
    ):
        case(
            f"break-{i}",
            '<div style="height:185pt">Start</div><section><div>A</div><div>B</div><div>C</div><div>D</div></section><div>End</div>',
            f"section{{{rule}}}",
        )
    for i, kind in enumerate(["block", "flex", "grid"]):
        for n in [11, 12, 13, 14, 15, 23, 28, 40]:
            case(
                f"flow-{i}-{n}",
                "<main>" + "".join(f"<div>Row{i:03}</div>" for i in range(n)) + "</main><div>End</div>",
                f"main{{display:{kind};flex-direction:column}}main div{{height:16pt}}",
            )
    for i, rule in enumerate(
        [
            "margin-left:120pt",
            "margin-right:160pt",
            "margin-top:90pt",
            "margin-bottom:72pt",
            "margin:24pt 140pt",
            "margin:96pt 72pt",
            "size:380pt 260pt",
        ]
    ):
        case(
            f"page-{i}",
            "<section>" + " ".join(f"W{x:03}" for x in range(380)) + "</section><div>End</div>",
            f"@page:first{{{rule}}}section{{orphans:1;widows:1}}",
        )
    for mode in ["pre", "pre-line", "pre-wrap", "normal", "nowrap"]:
        for n in [1, 6, 12]:
            for width in [100, 250]:
                unit = "PartA  PartB\nPartC PartD PartE PartF"
                s = "\n".join(unit for j in range(n))
                body = f'<!doctype html><html lang="en"><title>Lines</title><style>@page{{size:480pt 300pt;margin:36pt}}body{{margin:0;font:12pt/16pt Arial}}.t{{width:{width}pt;white-space:{mode}}}</style><body><div class=t>{s}</div><div>End</div></body></html>'
                samples[f"ws-{mode}-{n}-{width}"] = body
    return samples
