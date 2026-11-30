#!/usr/bin/env python3
"""Validate the native PDF/UA-2 output with veraPDF's independent profile."""
import argparse
import base64
import json
from pathlib import Path
import struct
import subprocess
from tempfile import TemporaryDirectory
import zlib

VERAPDF = "verapdf/cli@sha256:3252b49319482369382ab44bcc661d5f7ac6f14d0d5d84a62df2d89b936c28c0"


def image_url():
    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(b"\x00\x00\x20\x50"))
    png += chunk(b"IEND", b"")
    return "data:image/png;base64," + base64.b64encode(png).decode()


def node(kind, properties, *children):
    return {"type": kind, "properties": properties, "children": list(children)}


def native():
    page = {"style": {"padding": 32}}
    figure = node("image", {"src": image_url(), "alt": "Blue square", "style": {"width": 32, "height": 32}})
    return node("document", {"conformance": "pdf-ua-2", "title": "Native fixture", "lang": "es"},
                node("page", page, node("text", {"role": "heading", "level": 1, "id": "inventory"}, "Inventario"),
                     node("text", {"role": "heading", "level": 2}, "Café de producción"), figure),
                node("page", page, node("text", {"role": "heading", "level": 2}, "Café de producción"),
                     node("text", {"href": "#inventory"}, "Return to the inventory.")))


def html():
    return {"version": 1, "profile": "pdf-ua-2", "created": "2026-01-01T00:00:00Z", "html": """<!doctype html>
<html lang=en><head><title>Accessible inventory</title></head><body>
<h1>Inventory</h1>
<p>Check the <a href="https://example.org/inventory">public inventory</a> for updates.</p>
<ul><li>First entry</li><li>Second entry</li></ul>
<table><thead><tr><th>Region</th><th>Orders</th></tr></thead>
<tbody><tr><td>North</td><td>42</td></tr></tbody></table>
<blockquote>A production note.</blockquote>
</body></html>"""}


def render(binary, directory, name, request):
    source = directory / f"{name}.json"
    source.write_text(json.dumps(request))
    output = directory / f"{name}.pdf"
    subprocess.run([binary, "render", source, "--quiet", "-o", output], check=True)
    return output


def refused(binary, directory, name, request, expected):
    source = directory / f"{name}.json"
    source.write_text(json.dumps(request))
    result = subprocess.run([binary, "check", source, "--json"], capture_output=True, text=True)
    assert result.returncode == 1 and expected in result.stdout, (name, result.stdout, result.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--verapdf", default=VERAPDF, help="Docker image for veraPDF")
    args = parser.parse_args()
    binary = args.binary.resolve()
    with TemporaryDirectory(prefix="pressjet-ua2-") as folder:
        directory = Path(folder)
        directory.chmod(0o755)
        outputs = [
            render(binary, directory, "native", native()),
            render(binary, directory, "html", html()),
        ]
        missing_alt = native()
        del missing_alt["children"][0]["children"][2]["properties"]["alt"]
        refused(binary, directory, "missing-alt", missing_alt, "pdf-ua-2 needs alternative text")
        non_heading = native()
        non_heading["children"][0]["children"][2]["properties"]["id"] = "image"
        refused(binary, directory, "non-heading-destination", non_heading, "named destinations need a heading")
        unsupported = native()
        unsupported["properties"]["conformance"] = ["pdf-ua-2", "pdf-a-2b"]
        refused(binary, directory, "incompatible", unsupported, "conformance")
        for output in outputs:
            assert output.read_bytes().startswith(b"%PDF-2.0"), output.name
        result = subprocess.run(
            ["docker", "run", "--rm", "-v", f"{directory}:/fixtures:ro", args.verapdf,
             "--flavour", "ua2", "--format", "json", *[f"/fixtures/{p.name}" for p in outputs]],
            capture_output=True, text=True, check=True,
        )
        jobs = json.loads(result.stdout)["report"]["jobs"]
        assert len(jobs) == len(outputs), jobs
        for job in jobs:
            result, = job["validationResult"]
            assert result["compliant"], result["details"]
            print(f"{job['itemDetails']['name']}: veraPDF accepted PDF/UA-2")


if __name__ == "__main__":
    main()
