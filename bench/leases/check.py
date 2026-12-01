"""Renders the lease set and checks it against Gotenberg's rendering of the same leases.

    python3 bench/leases/check.py <pressjet binary> [--verapdf <docker image>] [--table]

For each lease it renders the print HTML (compiled by Pressjet), the native JSON, the 0.1 port and the PDF/A-2b + PDF/UA-1 version, compares each with reference/<name>.pdf (Gotenberg
8.39, Chromium 156) using poppler only, and fails when the HTML or the native JSON differs from
the reference in page count, text, page starts, footers or stranded headings. With --verapdf, the
standards version must pass veraPDF's PDF/A-2b and PDF/UA-1 profiles. --table prints the results
as a Markdown table.
"""

import argparse
import pathlib
import subprocess
import sys
import tempfile

from compare import compare
from invoice_check import check_invoice

HERE = pathlib.Path(__file__).resolve().parent
NAMES = ["notice", "addendum", "lease10", "lease20", "lease50"]
STRICT = {"html": "print HTML", "json": "native JSON"}


def render(binary, source, output):
    subprocess.run([binary, "render", str(source), "-o", str(output), "--quiet"], check=True, timeout=120)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary")
    parser.add_argument("--verapdf")
    parser.add_argument("--table", action="store_true")
    arguments = parser.parse_args()
    failures = []
    rows = []

    with tempfile.TemporaryDirectory() as folder:
        out = pathlib.Path(folder)
        # veraPDF runs as another user in its container.
        out.chmod(0o755)
        subprocess.run([sys.executable, str(HERE / "build.py"), str(out)], check=True)

        check_invoice(arguments.binary, out)

        for name in NAMES:
            reference = HERE / "reference" / f"{name}.pdf"
            sources = {"html": out / f"{name}.html", "json": out / f"{name}.json", "port": out / f"{name}.port.json"}

            for kind, source in sources.items():
                pdf = out / f"{name}.{kind}.pdf"
                render(arguments.binary, source, pdf)
                result = compare(str(reference), str(pdf))
                rows.append((name, kind, result))

                if kind in STRICT:
                    pages, expected = result["pages"]
                    starts, total = result["page_starts"]
                    footers, pages_with = result["footers"]
                    problems = [
                        what
                        for what, wrong in [
                            (f"{pages} pages, not {expected}", pages != expected),
                            ("different text", not result["same_text"]),
                            ("different signature targets or pages", not result["same_signature_pages"]),
                            (f"{starts} of {total} page starts", starts != total),
                            (f"{footers} of {pages_with} footers", footers != pages_with),
                            (f"{result['stranded_headings']} stranded headings", result["stranded_headings"]),
                        ]
                        if wrong
                    ]

                    if problems:
                        failures.append(f"{name} from {STRICT[kind]}: {', '.join(problems)}")

            standards = out / f"{name}.standards.pdf"
            render(arguments.binary, out / f"{name}.standards.json", standards)
            standards.chmod(0o644)

            if arguments.verapdf:
                for flavour in ("2b", "ua1"):
                    ran = subprocess.run(
                        ["docker", "run", "--rm", "--network", "none", "-v", f"{out}:/data:ro", arguments.verapdf,
                         "--flavour", flavour, "--format", "text", f"/data/{standards.name}"],
                        capture_output=True, text=True, timeout=300,
                    )

                    if not ran.stdout.startswith("PASS"):
                        failures.append(f"{name}: veraPDF {flavour}: {(ran.stdout + ran.stderr).strip()[:300]}")

    if arguments.table:
        print("| Lease | Source | Pages (Gotenberg) | Same text | Page starts | Footers | Stranded headings | Signature places |")
        print("| --- | --- | --- | --- | --- | --- | --- | --- |")

        for name, kind, result in rows:
            pages, expected = result["pages"]
            starts, total = result["page_starts"]
            source = {"html": "print HTML", "json": "native JSON", "port": "0.1 port"}[kind]
            print(
                f"| {name} | {source} | {pages} ({expected}) | {'yes' if result['same_text'] else 'no'} | "
                f"{starts}/{total} | {result['footers'][0]}/{result['footers'][1]} | {result['stranded_headings']} | "
                f"{result['markers']} |"
            )

    for failure in failures:
        print(f"FAIL {failure}", file=sys.stderr)

    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
