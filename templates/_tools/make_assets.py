"""Draw the neutral sample images the template catalog embeds in its sample data.

Logos are simple geometric marks, photos are plain image placeholders (a light panel with a picture
or person icon) and signatures are pen strokes. Everything is grayscale. Run with Pillow from the repository root:

    python3 templates/_tools/make_assets.py
"""

import math
import random
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

OUT = Path(__file__).resolve().parents[1] / "_assets"
OUT.mkdir(exist_ok=True)
rng = random.Random(7)


def save(image, name, quality=82):
    path = OUT / name
    if name.endswith(".jpg"):
        image.convert("L").save(path, quality=quality, optimize=True, progressive=True)
    else:
        image.save(path, optimize=True)


INK, GREY = 17, 140
SS = 4  # supersampling factor: draw large, then shrink for smooth edges


def logo_mark(name, kind):
    """A simple geometric company mark on a transparent background."""
    s = 240 * SS
    image = Image.new("LA", (s, s), (0, 0))
    d = ImageDraw.Draw(image)
    u = s / 240
    if kind == "stack":      # three rounded bars, stepped like a fast-moving stack
        for i, (x0, x1) in enumerate([(40, 200), (64, 200), (88, 200)]):
            y = 58 + i * 46
            d.rounded_rectangle([x0 * u, y * u, x1 * u, (y + 30) * u], radius=15 * u, fill=(INK, 255))
    elif kind == "ring":     # an eclipse: a solid disc with an offset cut-out
        d.ellipse([24 * u, 24 * u, 216 * u, 216 * u], fill=(INK, 255))
        d.ellipse([92 * u, 44 * u, 196 * u, 148 * u], fill=(0, 0))
    elif kind == "grid":     # a rounded square with a diagonal cut
        d.rounded_rectangle([28 * u, 28 * u, 212 * u, 212 * u], radius=40 * u, fill=(INK, 255))
        d.polygon([(120 * u, 28 * u), (150 * u, 28 * u), (120 * u, 212 * u), (90 * u, 212 * u)], fill=(0, 0))
    elif kind == "leaf":     # two overlapping discs, ink and gray
        d.ellipse([20 * u, 50 * u, 160 * u, 190 * u], fill=(GREY, 255))
        d.ellipse([80 * u, 50 * u, 220 * u, 190 * u], fill=(INK, 255))
    image = image.resize((240, 240), Image.LANCZOS)
    save(image, name)


def placeholder(name, w, h, icon="image"):
    """An honest image placeholder: a light panel with a small picture or person icon."""
    big = Image.new("L", (w * SS, h * SS), 238)
    d = ImageDraw.Draw(big)
    k = min(w, h) * SS
    cx, cy = w * SS / 2, h * SS / 2
    line = 196
    if icon == "person":
        r = k * 0.13
        d.ellipse([cx - r, cy - k * 0.24, cx + r, cy - k * 0.24 + 2 * r], fill=line)
        d.pieslice([cx - k * 0.27, cy + k * 0.04, cx + k * 0.27, cy + k * 0.58], 180, 360, fill=line)
    else:
        fw, fh = k * 0.30, k * 0.22
        box = [cx - fw / 2, cy - fh / 2, cx + fw / 2, cy + fh / 2]
        d.rounded_rectangle(box, radius=k * 0.025, outline=line, width=max(2, int(k * 0.012)))
        d.polygon([(box[0] + fw * 0.10, box[3] - fh * 0.14), (box[0] + fw * 0.40, box[1] + fh * 0.40),
                   (box[0] + fw * 0.60, box[3] - fh * 0.34), (box[0] + fw * 0.72, box[3] - fh * 0.48),
                   (box[2] - fw * 0.10, box[3] - fh * 0.14)], fill=line)
        sr = fh * 0.11
        d.ellipse([box[2] - fw * 0.30 - sr, box[1] + fh * 0.28 - sr, box[2] - fw * 0.30 + sr, box[1] + fh * 0.28 + sr], fill=line)
    save(big.resize((w, h), Image.LANCZOS), name, quality=90)


def _catmull(points, steps=14):
    out, pts = [], [points[0]] + points + [points[-1]]
    for i in range(1, len(pts) - 2):
        p0, p1, p2, p3 = pts[i - 1], pts[i], pts[i + 1], pts[i + 2]
        for n in range(steps):
            t = n / steps
            out.append(tuple(0.5 * (2 * p1[k] + (-p0[k] + p2[k]) * t + (2 * p0[k] - 5 * p1[k] + 4 * p2[k] - p3[k]) * t * t
                                    + (-p0[k] + 3 * p1[k] - 3 * p2[k] + p3[k]) * t ** 3) for k in range(2)))
    return out + [points[-1]]


def signature(name, seed, words=(1, 6)):
    """A pen signature: a looped capital, cursive humps and loops, and an underline flourish."""
    r = random.Random(seed)
    strokes, x, base, height = [], 14.0, 60.0, 14.0
    for letters in words:
        cap = height * r.uniform(1.9, 2.3)
        variant = r.randrange(3)
        if variant == 0:    # looped capital
            pts = [(x, base), (x + 4, base - cap * 0.6), (x + 10, base - cap), (x + 16, base - cap * 0.7),
                   (x + 8, base - cap * 0.35), (x + 2, base - cap * 0.55), (x + 14, base)]
        elif variant == 1:  # tall stroke with a bowl
            pts = [(x, base), (x + 5, base - cap), (x + 18, base - cap * 0.75), (x + 16, base - cap * 0.2),
                   (x + 3, base - cap * 0.1), (x + 15, base)]
        else:               # double hump
            pts = [(x, base), (x + 5, base - cap), (x + 9, base - cap * 0.3), (x + 14, base - cap * 0.9),
                   (x + 18, base - cap * 0.2), (x + 20, base)]
        x += 18
        for _ in range(letters):
            w = r.uniform(7, 11)
            kind = r.random()
            if kind < 0.22:
                pts += [(x + w * 0.3, base - height * 2.1), (x + w * 0.1, base - height * 1.6), (x + w * 0.6, base)]
            elif kind < 0.36:
                pts += [(x + w * 0.4, base - height), (x + w * 0.6, base + height * 1.1),
                        (x + w * 0.2, base + height * 0.9), (x + w * 0.8, base - height * 0.2)]
            else:
                pts += [(x + w * 0.35, base - height * r.uniform(0.85, 1.15)), (x + w * 0.75, base)]
            x += w
        strokes.append([(px - (base - py) * 0.32, py) for px, py in pts])
        x += r.uniform(10, 16)
    strokes.append([(x - 6, base - 10), (x + 6, base + 6), (x - 30, base + 18), (40, base + 15), (16, base + 21)])
    curves = [_catmull(s) for s in strokes]
    xs = [p[0] for c in curves for p in c]
    ys = [p[1] for c in curves for p in c]
    W, H = 600, 160
    k = min(W * 0.92 / (max(xs) - min(xs)), H * 0.86 / (max(ys) - min(ys)))
    ox, oy = (W - (max(xs) - min(xs)) * k) / 2 - min(xs) * k, (H - (max(ys) - min(ys)) * k) / 2 - min(ys) * k
    big = Image.new("LA", (W * SS, H * SS), (0, 0))
    d = ImageDraw.Draw(big)
    for c in curves:
        c = [((px * k + ox) * SS, (py * k + oy) * SS) for px, py in c]
        for i in range(len(c) - 1):
            p = math.sin(math.pi * i / max(1, len(c) - 1)) ** 0.6
            width = (0.9 + 1.4 * p) * k * SS * 0.9
            d.line([c[i], c[i + 1]], fill=(24, 255), width=max(1, round(width)))
            b = c[i + 1]
            d.ellipse([b[0] - width / 2, b[1] - width / 2, b[0] + width / 2, b[1] + width / 2], fill=(24, 255))
    save(big.resize((W, H), Image.LANCZOS), name)


for name, kind in [("logo-stack.png", "stack"), ("logo-ring.png", "ring"), ("logo-grid.png", "grid"), ("logo-leaf.png", "leaf")]:
    logo_mark(name, kind)
for name in ["product-bottle.jpg", "product-chair.jpg", "product-lamp.jpg", "product-mug.jpg",
             "product-headphones.jpg", "product-watch.jpg"]:
    placeholder(name, 600, 450)
for name, size in [("photo-facade.jpg", (960, 600)), ("photo-pipe.jpg", (480, 360)), ("photo-concrete.jpg", (480, 360)),
                   ("photo-panel.jpg", (480, 360)), ("photo-landscape.jpg", (1200, 600)), ("photo-hall.jpg", (1200, 600))]:
    placeholder(name, *size)
placeholder("portrait.jpg", 360, 360, icon="person")
signature("signature-a.png", 4, (2, 6))
signature("signature-b.png", 18, (7,))
print(sorted(p.name for p in OUT.iterdir()))
