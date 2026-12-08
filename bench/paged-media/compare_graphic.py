#!/usr/bin/env python3
"""Draw a three-column comparison from actual PDF pages. Requires Pillow and Poppler."""
import argparse
from pathlib import Path
import subprocess
import tempfile

from PIL import Image, ImageDraw, ImageFont

FONT_DIR = Path("/usr/share/fonts/truetype/dejavu")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("beta", type=Path, help="Directory containing Beta 11 PDFs")
    parser.add_argument("candidate", type=Path, help="Directory containing candidate PDFs")
    parser.add_argument("reference", type=Path, help="Directory containing WeasyPrint PDFs")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()

    canvas = Image.new("RGB", (1440, 1260), "#edf1f6")
    draw = ImageDraw.Draw(canvas)

    def label(x, y, text, size, color="#14253b", bold=False):
        face = "DejaVuSans-Bold" if bold else "DejaVuSans"
        font = ImageFont.truetype(str(FONT_DIR / f"{face}.ttf"), size)
        draw.text((x, y), text, font=font, fill=color)

    with tempfile.TemporaryDirectory() as folder:
        def excerpt(directory, name, page, box, x, y, width):
            destination = Path(folder) / "page"
            subprocess.run(["pdftoppm", "-r", "144", "-png", "-f", str(page), "-l", str(page),
                            "-singlefile", directory / f"{name}.pdf", destination], check=True)
            with Image.open(destination.with_suffix(".png")) as source:
                crop = source.crop(box)
                height = round(crop.height * width / crop.width)
                canvas.paste(crop.resize((width, height), Image.Resampling.LANCZOS), (x, y))
            draw.rectangle((x, y, x + width, y + height), outline="#cbd5e1")

        draw.rectangle((0, 0, 1440, 129), fill="#14253b")
        label(38, 22, "CSS paged media in PressJet", 48, "#ffffff", True)
        label(40, 86, "Same HTML in all three renderers  ·  Excerpts from the generated PDFs", 23, "#d8e2f0")
        columns = [(38, args.beta, "PressJet Beta 11"), (503, args.candidate, "PressJet candidate"),
                   (968, args.reference, "WeasyPrint 70.0")]
        for x, _, title in columns:
            label(x, 155, title, 29, bold=True)

        label(38, 216, "Running heads  ·  string-set", 29, bold=True)
        for x, directory, _ in columns:
            for offset, page in ((0, 1), (224, 2)):
                label(x + offset, 263, f"Page {page}", 19, "#475569")
                excerpt(directory, "string-set", page, (42, 0, 369, 118), x + offset, 294, 207)
        draw.line((38, 405, 1400, 405), fill="#c7d2df", width=2)

        label(38, 425, "Same-page footnotes  ·  float: footnote", 29, bold=True)
        for x, directory, _ in columns:
            label(x, 475, "Page 2", 19, "#475569")
            excerpt(directory, "footnote", 2, (0, 20, 720, 459), x, 506, 431)
        draw.line((38, 800, 1400, 800), fill="#c7d2df", width=2)

        label(38, 824, "Generated page references  ·  target-counter()", 29, bold=True)
        for x, directory, _ in columns:
            for name, number, y in (("target-counter", 2, 875), ("target-counter-extra-page", 3, 1039)):
                label(x, y, f"Target on page {number} · reference on page 1", 18, "#475569")
                excerpt(directory, name, 1, (23, 51, 431, 167), x, y + 29, 431)

    draw.rectangle((0, 1212, 1440, 1260), fill="#14253b")
    label(38, 1224, "Fixtures and PDF verification in bench/paged-media", 19, "#e3edf7")
    canvas.save(args.output, optimize=True)


if __name__ == "__main__":
    main()
