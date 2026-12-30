"""New paired print cases. Each id names a single self-contained input."""


def cases():
    out = {}

    def add(group, key, body, css="", w=420, h=300, m="30pt"):
        name = group + "-" + str(key)
        assert name not in out
        out[name] = (
            f'<!doctype html><html lang="en"><meta charset="utf-8"><title>Comparison</title><style>@page{{size:{w}pt {h}pt;margin:{m}}}body{{margin:0;font:12pt/16pt Arial}}{css}</style><body>{body}</body></html>'
        )

    for span in (2, 3, 4):
        for height in (22, 35, 47, 54, 62, 75):
            for page in (267, 300, 333):
                for pos in ("first", "last"):
                    body = "<table><thead><tr><th>Item</th><th>Data</th></tr></thead><tbody>"
                    for i in range(12):
                        ref = f'<td rowspan="{span}">ID{i:02}</td>' if i % span == 0 else ""
                        val = f"<td>USD{i:02}</td>"
                        body += "<tr>" + (ref + val if pos == "first" else val + ref) + "</tr>"
                    add(
                        "spans",
                        f"{span}-{height}-{page}-{pos}",
                        body + "</tbody></table><div>End</div>",
                        f"table{{border-collapse:collapse;width:100%}}td,th{{padding:0;border:1pt solid;height:{height}pt}}",
                        h=page,
                    )
    line = " ".join(f"W{i:02}" for i in range(1, 46))
    for w in (280, 365, 401, 450, 517):
        for t, tr in enumerate(
            [
                "translateX(-20pt)",
                "translateX(16pt)",
                "scaleX(.8)",
                "scaleX(1.2)",
                "translateX(24pt) scaleX(.9)",
                "none",
            ]
        ):
            for u, extra in enumerate(
                ["", "overflow:hidden", "direction:rtl", "text-align:right", "text-indent:-10pt"]
            ):
                add(
                    "clip",
                    f"{w}-{t}-{u}",
                    f"<section><div>{line}</div></section><p>End</p>",
                    f"section{{transform-origin:left top;transform:{tr};margin-left:17pt}}section div{{width:138pt;white-space:nowrap;{extra}}}",
                    w=w,
                    m="28pt 18.4pt 28pt 30pt",
                )
    for w in (62, 95, 127, 156):
        for size in (9, 12, 16):
            for css, style in enumerate(
                [
                    "letter-spacing:1pt",
                    "letter-spacing:2pt",
                    "letter-spacing:-.4pt",
                    "font-family:monospace",
                    "text-transform:uppercase",
                    "text-transform:lowercase",
                    "color:transparent",
                ]
            ):
                for k, field in enumerate(
                    [
                        '<input name=x value="New York April Case">',
                        "<textarea name=x rows=2>New York April Case Seven Eight</textarea>",
                        "<select name=x><option value=ny>New York April Case</option><option>Other</option></select>",
                    ]
                ):
                    add(
                        "form",
                        f"{k}-{w}-{size}-{css}",
                        f"<div>Before</div>{field}<div>End</div>",
                        f"input,textarea,select{{width:{w}pt;font-size:{size}pt;{style}}}",
                    )
    for layout in ("flex", "grid"):
        for gap in (3, 7, 12):
            for height in (17, 24, 33, 50):
                for rule, style in enumerate(
                    ["", "margin-top:3pt", "margin-bottom:4pt", "break-inside:avoid"]
                ):
                    add(
                        "stack",
                        f"{layout}-{gap}-{height}-{rule}",
                        "<main>"
                        + "".join(f"<div>Row{i:02}</div>" for i in range(22))
                        + "</main><div>End</div>",
                        f"main{{display:{layout};flex-direction:column;row-gap:{gap}pt}}main div{{height:{height}pt;line-height:12pt;{style}}}",
                        h=275,
                    )
    for k, rule in enumerate(
        [
            "height:0;overflow:hidden",
            "height:0;padding:0;overflow:hidden",
            "height:0;min-height:0;overflow:hidden",
            "height:0;overflow-y:hidden",
            "height:0;overflow:hidden;padding:0 8pt",
            "height:0;overflow:hidden;border:2pt solid",
            "clip-path:inset(50%)",
            "clip-path:inset(0 100% 0 0)",
            "clip-path:inset(0% 100% 0% 0%)",
            "clip-path:inset(50% round 1pt)",
            "opacity:0",
            "color:transparent",
            "visibility:hidden",
            "content-visibility:hidden",
        ]
    ):
        for i, child in enumerate(
            [
                "<div>Marker</div>",
                '<input name=x value="Marker">',
                "<button>Marker</button>",
                '<span style="visibility:visible">Marker</span>',
            ]
        ):
            add(
                "visibility",
                f"{k}-{i}",
                f"<div>Before</div><section>{child}</section><div>End</div>",
                f"section{{{rule}}}",
            )
    for prop in ["before", "after"]:
        for i, value in enumerate(
            [
                "always",
                "page",
                "recto",
                "verso",
                "avoid-page",
                "left",
                "right",
                "auto",
                "avoid",
                "inherit",
                "invalid",
            ]
        ):
            for prefix in ["break", "page-break"]:
                for j, rule in enumerate([value, "var(--b)"]):
                    add(
                        "cascade",
                        f"{prop}-{prefix}-{i}-{j}",
                        "<div>Before</div><section>Body</section><div>End</div>",
                        f"section{{--b:{value};break-{prop}:page;{prefix}-{prop}:{rule}}}",
                    )
    for query in [
        "monochrome",
        "color-gamut",
        "color-gamut:srgb",
        "color-gamut:p3",
        "prefers-reduced-motion",
        "prefers-reduced-motion:no-preference",
        "color:8",
        "color:0",
        "aspect-ratio:17 / 22",
        "aspect-ratio:0.77274",
        "aspect-ratio:77274 / 100000",
        "max-aspect-ratio:77272 / 100000",
        "aspect-ratio:17.0001 / 22",
        "resolution:300dpi",
        "orientation:portrait",
        "hover:none",
        "pointer:none",
        "forced-colors:none",
    ]:
        for inv in ["print and ", "not print and "]:
            add(
                "media",
                len(out),
                "<div>Start</div><section>Signal</section><div>End</div>",
                f"section{{display:none}}@media {inv}({query}){{section{{display:block}}}}",
            )
    return out
