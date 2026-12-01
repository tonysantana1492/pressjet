#!/usr/bin/env python3
"""Validate Factur-X output from native JSON and HTML with independent readers."""
import argparse
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from xml.etree import ElementTree


def render(binary, folder, name, value):
    request = folder / f"{name}.json"
    request.write_text(json.dumps(value))
    output = folder / f"{name}.pdf"
    subprocess.run([binary, "render", request, "--quiet", "-o", output], check=True)
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("xml", type=Path, help="A valid Factur-X CrossIndustryInvoice fixture")
    parser.add_argument("mustang_jar", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve()
    invoice = args.xml.read_bytes()
    props = {"title": "Invoice example", "lang": "en", "created": "2026-01-01T00:00:00Z",
             "conformance": ["pdf-a-3b", "pdf-ua-1"], "facturX": invoice.decode("utf-8")}
    native = {"type": "document", "properties": props, "children": [
        {"type": "page", "properties": {}, "children": [
            {"type": "text", "properties": {"role": "heading", "level": 1}, "children": ["Invoice example"]},
        ]},
    ]}
    html = {"version": 1, "html": '<html lang="en"><head><title>Invoice example</title></head>'
            '<body><h1>Invoice example</h1></body></html>',
            **{name: props[name] for name in ("created", "conformance", "facturX")}}
    image = "verapdf/cli@sha256:3252b49319482369382ab44bcc661d5f7ac6f14d0d5d84a62df2d89b936c28c0"
    with TemporaryDirectory(prefix="pressjet-factur-x-") as temporary:
        folder = Path(temporary)
        folder.chmod(0o755)
        files = [render(binary, folder, "native", native), render(binary, folder, "html", html)]
        mount = f"{folder}:/fixtures:ro"
        for profile in ("3b", "ua1"):
            output = subprocess.run(["docker", "run", "--rm", "--tmpfs", "/tmp:rw,size=128m", "-v", mount, image,
                                     "--flavour", profile, "--format", "json",
                                     *[f"/fixtures/{pdf.name}" for pdf in files]],
                                    capture_output=True, text=True)
            assert output.stdout.startswith("{"), output.stderr
            jobs = json.loads(output.stdout)["report"]["jobs"]
            assert len(jobs) == len(files)
            for job in jobs:
                validation, = job["validationResult"]
                assert validation["compliant"], [item["description"] for item in
                    validation["details"].get("ruleSummaries", []) if item["ruleStatus"] == "FAILED"]
        for pdf in files:
            extracted = folder / "extracted.xml"
            subprocess.run(["pdfdetach", "-savefile", "factur-x.xml", "-o", extracted, pdf], check=True)
            assert extracted.read_bytes() == invoice
            result = subprocess.run(
                ["docker", "run", "--rm", "--tmpfs", "/tmp:rw,size=128m", "-v", mount,
                 "-v", f"{args.mustang_jar.resolve()}:/mustang.jar:ro",
                 "--entrypoint", "java", image, "-jar", "/mustang.jar",
                 "--action=validate", f"--source=/fixtures/{pdf.name}"],
                capture_output=True, text=True,
            )
            summary = ElementTree.fromstring(result.stdout).find("summary")
            assert summary is not None and summary.get("status") == "valid", result.stdout
            print(f"{pdf.name}: veraPDF PDF/A-3b + PDF/UA-1, XML bytes and Mustang validation passed")
        for i, malformed in enumerate(["<broken", "<CrossIndustryInvoice/>"]):
            invalid = folder / f"invalid-{i}.json"
            invalid.write_text(json.dumps({**html, "facturX": malformed}))
            result = subprocess.run([binary, "check", invalid, "--json"], capture_output=True, text=True)
            assert result.returncode == 1 and "/properties/facturX" in result.stdout, result.stdout


if __name__ == "__main__":
    main()
