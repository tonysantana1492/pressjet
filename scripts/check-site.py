"""Verify static links, search metadata and benchmark data before deploying."""
from csv import DictReader
from email.utils import parsedate_to_datetime
from html.parser import HTMLParser
from json import loads
from pathlib import Path
import re
from urllib.parse import unquote, urljoin, urlsplit
from urllib.robotparser import RobotFileParser
from xml.etree import ElementTree

site = Path("web").resolve()
public_url = "https://pressjet.dev/"
docs_site = site / "docs"
docs_built = (docs_site / "index.html").is_file()


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []
        self.ids = set()
        self.canonical = []
        self.feeds = []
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
        if tag == "link" and attrs.get("rel") == "alternate" and attrs.get("type") == "application/rss+xml":
            self.feeds.append(attrs["href"])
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
    if path.is_relative_to(docs_site):
        continue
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

robots = RobotFileParser()
robots.parse((site / "robots.txt").read_text().splitlines())
assert set(robots.site_maps()) == {urljoin(public_url, path) for path in ("sitemap.xml", "docs/sitemap.xml")}, "robots.txt must advertise both sitemaps"
assert all(robots.can_fetch("Googlebot", url) for url in canonical_urls), "robots.txt blocks a sitemap URL"

blog_url = urljoin(public_url, "blog/")
feed_url = urljoin(blog_url, "feed.xml")
feed = ElementTree.parse(site / "blog/feed.xml").getroot()
assert feed.tag == "rss" and feed.get("version") == "2.0", "The blog feed must use RSS 2.0"
channel = feed.find("channel")
assert channel is not None and channel.findtext("link") == blog_url, "The feed must link to the blog"
self_link = channel.find("{http://www.w3.org/2005/Atom}link[@rel='self']")
assert self_link is not None and self_link.get("href") == feed_url, "The feed must declare its canonical URL"
articles = {url for url in canonical_urls if url.startswith(blog_url) and url != blog_url}
items = channel.findall("item")
assert len(items) == len(articles) and {item.findtext("link") for item in items} == articles, "RSS must list every blog article once"
for item in items:
    assert item.findtext("title") and item.findtext("description"), "Each RSS entry needs a title and description"
    assert item.findtext("guid") == item.findtext("link"), "Each RSS entry needs a stable canonical GUID"
    assert parsedate_to_datetime(item.findtext("pubDate")).tzinfo, "RSS dates need a time zone"
blog_index = pages[site / "blog/index.html"]
listed_articles = [url for href in blog_index.links if (url := urljoin(blog_url, href)) in articles]
assert len(listed_articles) == len(articles) and set(listed_articles) == articles, "The blog index must list each article once"
for page in (site / "index.html", site / "blog/index.html"):
    assert [urljoin(pages[page].canonical[0], href) for href in pages[page].feeds] == [feed_url], f"{page} must advertise the blog feed"

def check_target(source, url):
    parsed = urlsplit(url)
    if parsed.scheme not in ("https", "http") or parsed.netloc != urlsplit(public_url).netloc:
        return
    target = (site / unquote(parsed.path).lstrip("/")).resolve()
    if target.is_dir():
        target /= "index.html"
    if target.is_relative_to(docs_site) and not docs_built:
        return
    assert target.is_relative_to(site) and target.is_file(), f"{source}: {url}"
    if parsed.fragment and target in pages:
        assert unquote(parsed.fragment) in pages[target].ids, f"{source}: {url}"


for path, page in pages.items():
    source_url = public_url + path.relative_to(site).as_posix().removesuffix("index.html")
    for link in page.links:
        check_target(path, urljoin(source_url, link))

for url in re.findall(r"\]\((https://[^\s)]+)\)", Path("llms.txt").read_text()):
    check_target(Path("llms.txt"), url)

if docs_built:
    catalog = Path("docs/capabilities.json")
    assert (docs_site / catalog.name).read_bytes() == catalog.read_bytes(), "Capability catalog is missing or stale"
    search_index = docs_site / "search/search_index.json"
    indexed_pages = loads(search_index.read_text())["docs"]
    for entry in indexed_pages:
        url = urljoin(public_url + "docs/", entry["location"])
        check_target(search_index, url)
        assert not urlsplit(url).path.startswith("/docs/legal/"), f"Draft indexed: {url}"
    doc_sitemap = docs_site / "sitemap.xml"
    for entry in ElementTree.parse(doc_sitemap).findall("{*}url/{*}loc"):
        check_target(doc_sitemap, entry.text)
    assert not (docs_site / "legal").exists(), "Draft legal documents must stay out of the public build"

# Readers stay on pressjet.dev: GitHub links only for the repository itself, releases, issues,
# discussions, sponsorship and raw benchmark data. Pages that still need a docs page are listed.
GITHUB = re.compile(r"https://(?:github\.com|raw\.githubusercontent\.com)/")
ALLOWED_GITHUB = re.compile(
    r"https://github\.com/(?:sponsors/tonysantana1492"
    r"|tonysantana1492/pressjet(?:/?$|/(?:releases|issues|discussions)(?:/|$)"
    r"|/(?:blob|tree)/[^/]+/(?:bench|services/html)(?:/|$)))"
)
for path, page in pages.items():
    if path.is_relative_to(docs_site):
        continue
    for link in page.links:
        if GITHUB.match(link):
            assert ALLOWED_GITHUB.match(link), f"{path}: link to a pressjet.dev page instead of {link}"

# Shipped features are Beta, never "pilot" (environment variables and script names excepted).
PILOT = re.compile(r"(?<![\w/-])pilot(?![\w-])", re.I)
for path in [*pages, Path("llms.txt"), Path("README.md")]:
    text = path.read_text()
    if path.is_relative_to(docs_site):
        text = re.sub(r"<pre.*?</pre>|<code.*?</code>", "", text, flags=re.S)
    assert not PILOT.search(text), f"{path}: describe shipped features as Beta, not pilot"

if docs_built:
    nav_pages = [page for page in re.findall(r"^      - .+: (\S+\.md)$", Path("mkdocs.yml").read_text(), re.M) if "://" not in page]
    index = Path("llms.txt").read_text()
    for source in nav_pages:
        stem = source.removesuffix(".md").removesuffix("/index").removesuffix("/README")
        route = "" if stem in ("index", "README") else stem + "/"
        assert f"{public_url}docs/{route})" in index, f"llms.txt is missing docs/{source}"
        assert (docs_site / source).is_file(), f"Missing Markdown mirror: docs/{source}"
    full = (docs_site / "llms-full.txt").read_text()
    assert full.count("<!-- https://pressjet.dev/docs/") >= len(nav_pages), "llms-full.txt is missing pages"
    for contract in Path("spec").glob("*.*"):
        if contract.suffix in (".json", ".yaml"):
            assert (docs_site / "spec" / contract.name).read_bytes() == contract.read_bytes(), f"Missing served contract: {contract}"

benchmark_data = site / "assets/service-benchmark-summary.csv"
with benchmark_data.open(newline="") as source:
    fallback = sorted(
        (row for row in DictReader(source) if row["rows"] == "500" and row["engine"] != "pressjet-html"),
        key=lambda row: float(row["median_latency_ms"]),
    )
assert pages[site / "index.html"].engines == [row["engine"] for row in fallback], "The static ranking must match the published 500-item benchmark"
print(f"Checked links, GitHub exits and wording for {len(pages)} pages, llms.txt, the Markdown mirrors, robots.txt, the sitemap, RSS and benchmark CSV.")
