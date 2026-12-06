"""Render the two pinned upstream fixtures with WeasyPrint inside the offline pilot container."""
import sys
from pathlib import Path

from weasyprint import CSS, HTML
from weasyprint.urls import FatalURLFetchingError, URLFetcher, URLFetcherResponse

ROOT = Path(__file__).resolve().parent


class ReferenceAssets(URLFetcher):
    def fetch(self, url, headers=None):
        images = {
            "https://sparksuite.github.io/simple-html-invoice-template/images/logo.png": "sparksuite/logo.png",
            "https://github.com/anvilco/html-pdf-invoice-template/raw/main/img/heart.png": "anvil/heart.png",
        }
        if url in images:
            return URLFetcherResponse(url, (ROOT / images[url]).read_bytes(), {"Content-Type": "image/png"})
        if url == "https://app.useanvil.com/img/email-logo-black.png":
            # This logo is hosted outside the licensed repository.
            return URLFetcherResponse(url, b"", status=404)
        raise FatalURLFetchingError("reference requested an unlisted asset")


def main():
    family, = sys.argv[1:]
    if family not in {"sparksuite", "anvil"}:
        raise SystemExit("expected sparksuite or anvil")
    directory = ROOT / family
    assets = ReferenceAssets()
    styles = []
    if family == "anvil":
        for name in ("invoice.css", "invoice-pdf.css"):
            styles.append(CSS(string=(directory / name).read_text(), url_fetcher=assets))
        styles.append(CSS(string="@page { margin-left: 60px; margin-right: 60px }"))
    HTML(string=(directory / "invoice.html").read_text(), url_fetcher=assets).write_pdf(
        sys.stdout.buffer, stylesheets=styles)


if __name__ == "__main__":
    main()
