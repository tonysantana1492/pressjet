"""Renders the homepage's feature examples and writes their code and results into the page.

    python3 scripts/build-feature-examples.py <pressjet binary> [--verapdf <docker image>]

Each example in tools/site/features is a TypeScript module that builds its document with the
TypeScript SDK (build it first: pnpm --dir sdks/typescript build). Node, in Docker, runs the
modules; the binary given renders what they export, so the image beside the code is what that
code produces; the images go to web/assets/features. Pages become PNGs (several pages are placed side by side). The
signature example is signed by a local server with the throwaway test certificate in
spec/fixtures and checked with poppler's pdfsig; the standards example is validated with veraPDF;
the report example is checked with `pressjet check`. The text of each source and result replaces
the contents of the matching <pre data-source> and <pre data-result> blocks in web/index.html.
Needs Docker, poppler (pdfsig) and Pillow.
"""

import argparse
import base64
import html
import json
import os
import pathlib
import re
import socket
import subprocess
import tempfile
import time
import urllib.request

from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent
FEATURES = ROOT / "tools/site/features"
IMAGES = ROOT / "web/assets/features"
PAGE = ROOT / "web/index.html"
SCALE = "2"
API_KEY = "pj_sk_feature_examples_0123456789abcdef"
# A throwaway seed so the verification example carries a signature; it signs nothing real.
VERIFICATION_SEED = base64.b64encode(bytes(range(32))).decode()


NODE_IMAGE = "node:24-trixie-slim"
RUNNER = """
import { writeFile } from "node:fs/promises";
for (const name of process.argv.slice(2)) {
  const module = await import(`./${name}.ts`);
  const output = { layout: { version: 1, layout: module.default }, signer: module.signer ?? null };
  await writeFile(`${name}.out.json`, JSON.stringify(output));
}
"""


def evaluate(names, folder):
    """Runs the TypeScript examples with the local SDK; returns each one's request and signer."""
    work = ROOT / "target/feature-examples"
    (work / "node_modules").mkdir(parents=True, exist_ok=True)
    link = work / "node_modules/pressjet"

    if not link.is_symlink():
        link.symlink_to("../../../sdks/typescript")

    for name in names:
        (work / f"{name}.ts").write_text((FEATURES / f"{name}.ts").read_text())

    (work / "runner.mjs").write_text(RUNNER)
    subprocess.run(
        ["docker", "run", "--rm", "-u", f"{os.getuid()}:{os.getgid()}", "-v", f"{ROOT}:/w",
         "-w", "/w/target/feature-examples", NODE_IMAGE, "node", "runner.mjs", *names],
        check=True,
    )
    outputs = {}

    for name in names:
        output = json.loads((work / f"{name}.out.json").read_text())
        request = folder / f"{name}.json"
        request.write_text(json.dumps(output["layout"]))
        outputs[name] = (request, output["signer"])

    return outputs


def render(binary, source, prefix, environment=None):
    """Renders a source to a PDF and PNG pages; returns the PDF path and the page images."""
    pdf = prefix.with_suffix(".pdf")
    subprocess.run(
        [binary, "render", str(source), "-o", str(pdf), "--png", str(prefix), "--scale", SCALE, "--quiet"],
        check=True,
        env={**os.environ, **(environment or {})},
    )

    return pdf, sorted(prefix.parent.glob(prefix.name + "-*.png"), key=lambda path: int(path.stem.rsplit("-", 1)[1]))


def compose(pages, output):
    """Places page images side by side on a transparent sheet, or copies a single page."""
    images = [Image.open(page).convert("RGB") for page in pages]
    gap = 24
    width = sum(image.width for image in images) + gap * (len(images) - 1)
    height = max(image.height for image in images)
    sheet = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    left = 0

    for image in images:
        sheet.paste(image, (left, 0))
        left += image.width + gap

    sheet.save(output, optimize=True)


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def post(origin, path, body, content_type="application/json"):
    request = urllib.request.Request(
        origin + path,
        data=body,
        headers={"authorization": f"Bearer {API_KEY}", "content-type": content_type},
    )

    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def sign(binary, source, signer, folder):
    """Generates and signs the signature example on a local server; returns the pdfsig report."""
    port = free_port()
    environment = {
        "PRESSJET_HOST": "127.0.0.1",
        "PRESSJET_PORT": str(port),
        "PRESSJET_API_KEY": API_KEY,
        "PRESSJET_ACCESS_LOG": "false",
        "PRESSJET_WORKERS": "1",
        "PRESSJET_SIGNING_P12_BASE64": base64.b64encode((ROOT / "spec/fixtures/test-signer.p12").read_bytes()).decode(),
        "PRESSJET_SIGNING_P12_PASSPHRASE": "pressjet-test",
        "PRESSJET_SIGNING_LOCATION": "Dallas, TX",
        "PATH": os.environ["PATH"],
    }
    server = subprocess.Popen([binary, "serve"], env=environment, stdout=subprocess.DEVNULL)
    origin = f"http://127.0.0.1:{port}"

    try:
        for _ in range(100):
            try:
                urllib.request.urlopen(origin + "/health", timeout=1)
                break
            except OSError:
                time.sleep(0.1)

        pdf = post(origin, "/v1/generate", source.read_bytes())
        # The server signs with its own clock and refuses a time far from it.
        signer = {key: value for key, value in signer.items() if key != "signingTime"}
        signed = post(
            origin,
            "/v1/sign",
            json.dumps({
                "version": 1,
                "pdf": base64.b64encode(pdf).decode(),
                "signature": signer,
            }).encode(),
        )
    finally:
        server.terminate()
        server.wait()

    path = folder / "signed.pdf"
    path.write_bytes(signed)
    report = subprocess.run(["pdfsig", str(path)], capture_output=True, text=True).stdout
    # The test certificate is self-signed, so pdfsig cannot trust its issuer; say so plainly.
    lines = [line.rstrip() for line in report.splitlines() if line.strip() and "Digital Signature Info of" not in line]

    return "$ pdfsig lease-approval.pdf\n" + "\n".join(lines)


def standards(pdf, image):
    lines = []

    for flavour, name in (("2b", "PDF/A-2b"), ("ua1", "PDF/UA-1")):
        ran = subprocess.run(
            ["docker", "run", "--rm", "--network", "none", "-v", f"{pdf.parent}:/data:ro", image,
             "--flavour", flavour, "--format", "text", f"/data/{pdf.name}"],
            capture_output=True, text=True, timeout=300,
        )
        verdict = ran.stdout.split()[0] if ran.stdout else "ERROR"
        lines.append(f"{verdict}  {name}  annual-statement.pdf")

    return "$ verapdf --flavour 2b,ua1 annual-statement.pdf\n" + "\n".join(lines)


def check(binary, source):
    ran = subprocess.run([binary, "check", str(source), "--json"], capture_output=True, text=True)
    report = json.loads(ran.stdout)

    for diagnostic in report["diagnostics"]:
        diagnostic.pop("fix", None)

    return json.dumps(report["diagnostics"], indent=2, ensure_ascii=False)


def fill(page, attribute, name, text):
    pattern = re.compile(rf'(<pre[^>]*{attribute}="{re.escape(name)}"[^>]*>)(.*?)(</pre>)', re.S)

    if not pattern.search(page):
        raise SystemExit(f"web/index.html has no <pre {attribute}=\"{name}\">")

    return pattern.sub(lambda match: match.group(1) + html.escape(text.rstrip("\n"), quote=False) + match.group(3), page)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary")
    parser.add_argument("--verapdf", default="verapdf/cli@sha256:3252b49319482369382ab44bcc661d5f7ac6f14d0d5d84a62df2d89b936c28c0")
    arguments = parser.parse_args()
    binary = str(pathlib.Path(arguments.binary).resolve())
    page = PAGE.read_text()
    results = {}

    with tempfile.TemporaryDirectory() as folder:
        out = pathlib.Path(folder)
        out.chmod(0o755)

        names = sorted(path.stem for path in FEATURES.glob("*.ts"))
        outputs = evaluate(names, out)
        sources = [(name, *outputs[name]) for name in names] + [
            (path.stem, path, None) for path in sorted(FEATURES.glob("*.html"))
        ]

        for name, request, signer in sources:
            original = FEATURES / (f"{name}.ts" if name in outputs else f"{name}.html")
            page = fill(page, "data-source", name, original.read_text())

            # The report example is refused on purpose: its result is the report, not a page.
            if name == "report":
                results[name] = check(binary, request)
                continue

            environment = {"PRESSJET_VERIFICATION_KEY": VERIFICATION_SEED} if name == "verification" else None
            pdf, pages = render(binary, request, out / name, environment)
            compose(pages, IMAGES / f"{name}.png")

            if name == "signature":
                results[name] = sign(binary, request, signer, out)
            elif name == "standards":
                pdf.chmod(0o644)
                results[name] = standards(pdf, arguments.verapdf)

            print(f"{name}: {len(pages)} page{'s' if len(pages) > 1 else ''}")

    for name, text in results.items():
        page = fill(page, "data-result", name, text)

    PAGE.write_text(page)


if __name__ == "__main__":
    main()
