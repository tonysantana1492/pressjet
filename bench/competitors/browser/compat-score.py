"""Compare all pages with PDFium, including text multiplicities and local SSIM."""
from collections import Counter, defaultdict
import json
from pathlib import Path
import re
import sys
import subprocess
import unicodedata

import numpy as np
import pypdfium2 as pdfium


def read(path):
    # Use Poppler with spatial layout. PDFium can join adjacent table cells.
    text = subprocess.check_output(["pdftotext", "-layout", str(path), "-"], encoding="utf8")
    words = Counter(re.findall(r"\w+", unicodedata.normalize("NFKC", text)))
    pages = []
    with pdfium.PdfDocument(path) as doc:
        for page in doc:
            bitmap = page.render(scale=0.5, grayscale=True)
            pages.append(bitmap.to_numpy().copy())
            bitmap.close()
            page.close()
    return words, pages


def similarity(a, b):
    if any(abs(i-j) > 1 for i, j in zip(a.shape, b.shape)):
        return 0
    h, w = (min(i, j)//8 for i, j in zip(a.shape, b.shape))
    def tiles(image):
        return image[:h*8, :w*8].reshape(h, 8, w, 8).astype(float)
    def mean(x):
        return x.mean(axis=(1, 3))
    x, y = tiles(a), tiles(b)
    u, v = mean(x), mean(y)
    luminance = (2*u*v + 6.5025)/(u*u + v*v + 6.5025)
    contrast = (2*(mean(x*y)-u*v) + 58.5225)/(mean(x*x+y*y)-u*u-v*v + 58.5225)
    return float(np.mean(luminance*contrast))


def score(base):
    expected, left = read(base.with_suffix(".chrome.pdf"))
    actual, right = read(base.with_suffix(".pj.pdf"))
    diff = max(sum((expected-actual).values()), sum((actual-expected).values()))
    error = diff/max(1, sum(expected.values()))
    distance = abs(len(left)-len(right))
    visual = sum(map(similarity, left, right))/max(len(left), len(right))
    return dict(text=error, pages=distance, ssim=visual)


def summary(rows):
    return dict(count=len(rows), text_ok=sum(r["text"] <= .01 for r in rows),
                exact_pages=sum(r["pages"] == 0 for r in rows),
                within_one=sum(r["pages"] <= 1 for r in rows),
                both=sum(r["pages"] <= 1 and r["text"] <= .01 for r in rows),
                mean_ssim=round(sum(r["ssim"] for r in rows)/len(rows), 5))


if __name__ == "__main__":
    folder = Path(sys.argv[1])
    scores = {p.stem: score(p) for p in sorted(folder.glob("*.html"))}
    if len(scores) != 1000:
        raise SystemExit("Expected 1000 complete pairs")
    (folder/"scores.json").write_text(json.dumps(scores, indent=2))
    groups = defaultdict(list)
    for name, row in scores.items():
        groups[name.split("-")[0]].append(row)
    print(json.dumps({"all": summary(scores.values()), **{k: summary(v) for k, v in groups.items()}}, indent=2))
    if len(sys.argv) > 2:
        baseline = json.loads(Path(sys.argv[2]).read_text())
        if set(groups) != set(baseline) - {"all"}:
            raise SystemExit("Family set changed")
        for name, rows in groups.items():
            actual, expected = summary(rows), baseline[name]
            if actual["count"] != expected["count"]:
                raise SystemExit(f"{name} sample count changed")
            for key in ("text_ok", "within_one", "both", "exact_pages", "mean_ssim"):
                if actual[key] < expected[key]:
                    raise SystemExit(f"{name} {key} fell from {expected[key]} to {actual[key]}")
