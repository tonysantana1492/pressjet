#!/usr/bin/env python3
"""Check template rendering from the exact container image supplied."""
import argparse
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import secrets
import shutil
import subprocess
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
EXAMPLES = ROOT / "docs" / "agents" / "examples"
TEMPLATE = "invoice.template.json"
DATA = "invoice.data.json"


def fetch(url, *, key=None, body=None, expected=200):
    headers = {"Content-Type": "application/json"}
    if key:
        headers["Authorization"] = "Bearer " + key
    data = json.dumps(body).encode() if body is not None else None
    try:
        response = urlopen(Request(url, data=data, headers=headers), timeout=10)
    except HTTPError as error:
        response = error
    with response:
        assert response.status == expected, (url, response.status)
        return dict(response.headers.items()), response.read()


def docker(*arguments):
    return subprocess.check_output(["docker", *arguments])


@contextmanager
def server(image, mount, key):
    container = docker(
        "run", "--rm", "-d", "--read-only", "-v", mount, "-p", "127.0.0.1::8080",
        "-e", "PRESSJET_TEMPLATE_DIR=/templates", "-e", "PRESSJET_WORKERS=1",
        "-e", "PRESSJET_API_KEY=" + key, image,
    ).decode().strip()
    try:
        address = docker("port", container, "8080/tcp").decode().strip()
        origin = "http://" + address + "/"
        for _ in range(60):
            try:
                fetch(origin + "health")
                break
            except URLError:
                time.sleep(0.25)
        else:
            raise RuntimeError("The image did not become healthy")
        yield origin + "v1/templates/invoice/render"
    except Exception:
        subprocess.run(["docker", "logs", container], check=False)
        raise
    finally:
        subprocess.run(["docker", "rm", "-f", container], check=False, stdout=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", help="An already loaded image tag or digest")
    image = parser.parse_args().image
    key = secrets.token_hex(24)
    with tempfile.TemporaryDirectory(prefix="pressjet-image-check-") as directory:
        folder = Path(directory)
        folder.chmod(0o755)
        for name in (TEMPLATE, DATA):
            shutil.copyfile(EXAMPLES / name, folder / name)
            (folder / name).chmod(0o644)
        mount = f"{folder}:/templates:ro"
        template = folder / TEMPLATE
        request = {"version": 1, "data": json.loads((folder / DATA).read_bytes())}

        def verify(endpoint):
            headers, pdf = fetch(endpoint, key=key, body=request)
            assert headers["pressjet-template-digest"] == hashlib.sha256(template.read_bytes()).hexdigest()
            cli = docker(
                "run", "--rm", "--read-only", "-v", mount, image,
                "template", "render", "/templates/" + TEMPLATE, "/templates/" + DATA, "-",
            )
            assert pdf == cli and pdf.startswith(b"%PDF-")
            return pdf

        with server(image, mount, key) as endpoint:
            original = verify(endpoint)
            fetch(endpoint, body=request, expected=401)
            fetch(endpoint, key=key, body={"version": 1, "data": {}}, expected=422)
            source = template.read_text()
            assert "Invoice" in source
            template.write_text(source.replace("Invoice", "Statement", 1))
            _, current = fetch(endpoint, key=key, body=request)
            assert current == original  # The loaded revision is fixed for the process.
        with server(image, mount, key) as endpoint:
            assert verify(endpoint) != original
    print(f"{image}: read-only template matched the CLI and switched revision on restart")


if __name__ == "__main__":
    main()
