"""Verify static links, search metadata and benchmark data before deploying."""
from csv import DictReader
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit
from xml.etree import ElementTree

site = Path("web").resolve()
public_url = "https://pressjet.dev/"


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []
        self.ids = set()
        self.canonical = []
        self.engines = []
        self.meta = {}

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            assert attrs["id"] not in self.ids, f"Duplicate id {attrs['id']}"
            self.ids.add(attrs["id"])
        self.links.extend(attrs[key] for key in ("href", "src") if key in attrs)
        if "data-engine" in attrs:
            self.engines.append(attrs["data-engine"])
        if tag == "link" and attrs.get("rel") == "canonical":
            self.canonical.append(attrs["href"])
        if tag == "meta":
            key = attrs.get("property", attrs.get("name"))
            if key and "content" in attrs:
                assert key not in self.meta, f"Duplicate metadata {key}"
                self.meta[key] = attrs["content"]

pages = {}
canonical_urls = set()
for path in site.rglob("*.html"):
    parser = Links()
    parser.feed(path.read_text())
    pages[path] = parser
    url = public_url + path.relative_to(site).as_posix().removesuffix("index.html")
    canonical_urls.add(url)
    assert parser.canonical == [url], path
    assert parser.meta["og:url"] == url, path
    assert parser.meta["description"] and parser.meta["og:title"], path
    image_url = parser.meta["og:image"]
    assert image_url == parser.meta["twitter:image"], path
    assert image_url.startswith(public_url) and (site / image_url.removeprefix(public_url)).is_file(), path

sitemap = ElementTree.parse(site / "sitemap.xml")
entries = sitemap.findall("{*}url/{*}loc")
assert len(entries) == len(canonical_urls), "Sitemap has missing or duplicate URLs"
assert {entry.text for entry in entries} == canonical_urls, "Sitemap URLs must match canonicals"

for path, page in pages.items():
    for link in page.links:
        url = urlsplit(link)
        if url.scheme or url.netloc:
            continue
        target = (path.parent / unquote(url.path)).resolve() if url.path else path
        if target.is_dir():
            target /= "index.html"
        assert target.is_relative_to(site) and target.is_file(), f"{path}: {link}"
        if url.fragment and target in pages:
            assert unquote(url.fragment) in pages[target].ids, f"{path}: {link}"
benchmark_data = site / "assets/service-benchmark-summary.csv"
assert benchmark_data.read_bytes() == Path("bench/results/competitors-2026-11-29-summary.csv").read_bytes()
with benchmark_data.open(newline="") as source:
    fallback = sorted(
        (row for row in DictReader(source) if row["rows"] == "500" and row["engine"] != "pressjet-html"),
        key=lambda row: float(row["median_latency_ms"]),
    )
assert pages[site / "index.html"].engines == [row["engine"] for row in fallback], "The static ranking must match the published 500-item benchmark"
print(f"Checked links and metadata for {len(pages)} pages, the sitemap and benchmark CSV.")
