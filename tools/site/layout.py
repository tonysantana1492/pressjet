"""Write the shared site header and footer into every page that has the layout markers.

Each page marks the regions with <!-- site-header --><!-- /site-header --> and
<!-- site-footer --><!-- /site-footer -->, and names its nav item on <body data-nav="...">.
Run from the repository root after changing the navigation:

    python3 tools/site/layout.py

With --check it only reports pages whose header or footer is out of date.
"""
import re
import sys
from pathlib import Path

site = Path("web")
github = "https://github.com/tonysantana1492/pressjet"
docs = "docs/"
nav = [
    ("benchmarks", "Benchmarks", "benchmarks/"),
    ("use-cases", "Use cases", "use-cases/"),
    ("features", "Features", "features/"),
    ("templates", "Templates", "templates/"),
    ("signing", "Signing", "signing/"),
    ("playground", "Playground", "playground/"),
    ("docs", "Docs", docs),
    ("blog", "Blog", "blog/"),
]
menu_icon = (
    '<svg class="open" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" '
    'stroke-linecap="round" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16"/></svg>'
    '<svg class="close" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" '
    'stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"/></svg>'
)


def href(prefix, target):
    return target if target.startswith("https://") else prefix + target


def header(prefix, active):
    def links(cls):
        out = []
        for key, label, target in nav:
            current = ' aria-current="page"' if key == active else ""
            out.append(f'<a{cls} href="{href(prefix, target)}"{current}>{label}</a>')
        return "".join(out)

    return f"""<a class="skip" href="#main">Skip to content</a>
    <header class="site-header">
      <div class="bar">
        <a class="brand" href="{prefix or './'}"><img src="{prefix}pressjet-icon.svg" alt="" width="34" height="34" />PressJet</a>
        <nav class="site-nav" aria-label="Main">{links('')}</nav>
        <div class="header-actions">
          <a class="gh" href="{github}">GitHub<span class="ext" aria-hidden="true"></span></a>
          <a class="btn ink sm" href="{prefix}get-started/">Get started</a>
          <button class="menu-toggle" type="button" aria-expanded="false" aria-controls="mobile-menu" aria-label="Open menu">{menu_icon}</button>
        </div>
      </div>
      <nav class="mobile-menu" id="mobile-menu" aria-label="Main menu" hidden>{links(' class="item"')}<div class="row"><a class="btn sm" href="{github}">GitHub<span class="ext" aria-hidden="true"></span></a><a class="btn sm" href="{prefix}beta.html">Install beta</a></div></nav>
    </header>"""


def footer(prefix):
    def group(label, items):
        body = "".join(f'<a href="{href(prefix, target)}">{text}</a>' for text, target in items)
        return f'<nav aria-label="{label}"><b>{label}</b>{body}</nav>'

    return f"""<footer class="site-footer">
      <div class="wrap">
        <div class="footer-cols">
          <div class="footer-about">
            <a class="brand" href="{prefix or './'}"><img src="{prefix}pressjet-icon.svg" alt="" width="30" height="30" />PressJet</a>
            <span>Self-hosted PDF infrastructure: render JSON and HTML, fill templates, edit and sign PDFs, and run e-signature workflows.</span>
          </div>
          {group("Product", [("Features", "features/"), ("Templates", "templates/"), ("Signing", "signing/"), ("Benchmarks", "benchmarks/"), ("Playground", "playground/"), ("Template builder", "template-builder/"), ("All tools", "tools/"), ("Pricing", "pricing/")])}
          {group("Developers", [("Get started", "get-started/"), ("Install beta", "beta.html"), ("Docs", docs), ("Changelog", docs + "changelog/"), ("HTML to PDF", "html-to-pdf/"), ("GitHub", github)])}
          {group("Learn", [("Use cases", "use-cases/"), ("FAQ", "faq/"), ("Compare", "compare/"), ("Digital signatures", "digital-signatures/"), ("Blog", "blog/"), ("Discussions", github + "/discussions"), ("Sponsor", "https://github.com/sponsors/tonysantana1492")])}
        </div>
        <div class="footer-base"><span>© 2026 Tony Santana. PressJet is a project by <a href="https://tonysantana.dev" rel="author">Tony Santana</a>.</span><a href="{prefix}assets/NOTICES.txt">Logo and font notices</a></div>
      </div>
    </footer>"""


def main():
    check = "--check" in sys.argv
    stale = []
    for path in sorted(site.rglob("*.html")):
        text = path.read_text()
        if "<!-- site-header -->" not in text:
            continue
        depth = len(path.relative_to(site).parts) - 1
        prefix = "../" * depth
        active = re.search(r'<body[^>]*data-nav="([^"]*)"', text)
        active = active.group(1) if active else ""
        new = re.sub(
            r"<!-- site-header -->.*?<!-- /site-header -->",
            lambda _: f"<!-- site-header -->\n    {header(prefix, active)}\n    <!-- /site-header -->",
            text,
            flags=re.S,
        )
        new = re.sub(
            r"<!-- site-footer -->.*?<!-- /site-footer -->",
            lambda _: f"<!-- site-footer -->\n    {footer(prefix)}\n    <!-- /site-footer -->",
            new,
            flags=re.S,
        )
        if new != text:
            stale.append(path)
            if not check:
                path.write_text(new)
    if check and stale:
        sys.exit("Shared header or footer is out of date in: " + ", ".join(map(str, stale)))
    print(("Out of date: " if check else "Updated: ") + str(len(stale)) + " pages")


main()
