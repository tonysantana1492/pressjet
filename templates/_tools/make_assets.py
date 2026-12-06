"""Draw the neutral sample images the template catalog embeds in its sample data.

Every image is synthetic and grayscale. Run with Pillow from the repository root:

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


def logo_mark(name, kind):
    """A square company mark on a transparent background, 4x the drawn size."""
    s = 240
    image = Image.new("LA", (s, s), (0, 0))
    d = ImageDraw.Draw(image)
    if kind == "stack":
        for i in range(4):
            d.rectangle([24, 36 + i * 46, 216 - i * 34, 62 + i * 46], fill=(17, 255))
    elif kind == "ring":
        d.ellipse([20, 20, 220, 220], outline=(17, 255), width=34)
        d.rectangle([108, 20, 132, 120], fill=(17, 255))
    elif kind == "grid":
        for r in range(3):
            for c in range(3):
                if (r + c) % 2 == 0:
                    d.rectangle([28 + c * 64, 28 + r * 64, 84 + c * 64, 84 + r * 64], fill=(17, 255))
    elif kind == "leaf":
        d.pieslice([10, 10, 230, 230], 200, 340, fill=(17, 255))
        d.pieslice([10, 10, 230, 230], 20, 160, fill=(120, 255))
    image = image.resize((120, 120), Image.LANCZOS)
    save(image, name)


def soft_backdrop(w, h, top, bottom):
    image = Image.new("L", (w, h))
    for y in range(h):
        value = int(top + (bottom - top) * y / h)
        ImageDraw.Draw(image).line([(0, y), (w, y)], fill=value)
    return image


def product(name, shape):
    w, h = 600, 450
    image = soft_backdrop(w, h, 236, 205)
    d = ImageDraw.Draw(image)
    shadow = Image.new("L", (w, h), 0)
    ImageDraw.Draw(shadow).ellipse([170, 360, 430, 410], fill=90)
    image.paste(0, mask=shadow.filter(ImageFilter.GaussianBlur(14)).point(lambda v: v // 3))
    if shape == "bottle":
        d.rounded_rectangle([255, 150, 345, 380], 26, fill=70)
        d.rectangle([282, 95, 318, 155], fill=60)
        d.rectangle([255, 230, 345, 300], fill=210)
    elif shape == "chair":
        d.rectangle([200, 110, 220, 380], fill=55)
        d.rectangle([200, 240, 400, 262], fill=55)
        d.rectangle([380, 240, 400, 380], fill=55)
        d.rounded_rectangle([200, 110, 400, 200], 12, fill=90)
    elif shape == "lamp":
        d.polygon([(220, 230), (380, 230), (340, 120), (260, 120)], fill=80)
        d.rectangle([294, 230, 306, 360], fill=60)
        d.ellipse([240, 350, 360, 385], fill=60)
    elif shape == "mug":
        d.rounded_rectangle([220, 180, 360, 370], 18, fill=225, outline=120, width=6)
        d.arc([330, 220, 410, 320], 270, 90, fill=120, width=14)
    elif shape == "headphones":
        d.arc([200, 110, 400, 330], 180, 360, fill=50, width=22)
        d.rounded_rectangle([188, 220, 238, 330], 18, fill=50)
        d.rounded_rectangle([362, 220, 412, 330], 18, fill=50)
    elif shape == "watch":
        d.rectangle([272, 90, 328, 360], fill=90)
        d.ellipse([230, 160, 370, 300], fill=40)
        d.ellipse([248, 178, 352, 282], fill=230)
        d.line([(300, 230), (300, 196)], fill=40, width=5)
        d.line([(300, 230), (326, 238)], fill=40, width=4)
    save(image.filter(ImageFilter.GaussianBlur(0.6)), name)


def photo(name, w, h, kind):
    image = soft_backdrop(w, h, 200, 120)
    d = ImageDraw.Draw(image)
    if kind == "facade":
        for x in range(0, w, 70):
            d.rectangle([x + 8, 60, x + 58, h], fill=170 - (x // 70) % 3 * 18)
            for y in range(80, h, 55):
                d.rectangle([x + 18, y, x + 48, y + 32], fill=60)
    elif kind == "pipe":
        d.rectangle([0, h * 0.45, w, h * 0.62], fill=110)
        d.rectangle([w * 0.42, h * 0.3, w * 0.5, h * 0.78], fill=90)
        for i in range(40):
            x, y = rng.randrange(w), rng.randrange(int(h * 0.45), int(h * 0.62))
            d.ellipse([x, y, x + 6, y + 4], fill=70)
    elif kind == "concrete":
        for i in range(2500):
            x, y = rng.randrange(w), rng.randrange(h)
            v = rng.randrange(90, 200)
            d.point((x, y), fill=v)
        d.line([(w * 0.1, h * 0.2), (w * 0.4, h * 0.55), (w * 0.38, h * 0.9)], fill=40, width=4)
    elif kind == "panel":
        d.rectangle([w * 0.2, h * 0.15, w * 0.8, h * 0.85], fill=215, outline=80, width=6)
        for i in range(6):
            y = h * 0.25 + i * h * 0.09
            d.rectangle([w * 0.28, y, w * 0.72, y + h * 0.05], fill=120 + i * 12)
    elif kind == "landscape":
        d.polygon([(0, h), (0, h * 0.55), (w * 0.3, h * 0.35), (w * 0.55, h * 0.6), (w * 0.8, h * 0.3), (w, h * 0.5), (w, h)], fill=95)
        d.polygon([(0, h), (0, h * 0.75), (w * 0.4, h * 0.6), (w, h * 0.8), (w, h)], fill=60)
        d.ellipse([w * 0.72, h * 0.08, w * 0.82, h * 0.24], fill=235)
    elif kind == "hall":
        for i in range(12):
            x = w * (0.08 + i * 0.075)
            d.rectangle([x, h * 0.2, x + 10, h], fill=150)
        d.rectangle([0, h * 0.82, w, h], fill=80)
        d.polygon([(w * 0.35, h * 0.82), (w * 0.65, h * 0.82), (w * 0.55, h * 0.5), (w * 0.45, h * 0.5)], fill=225)
    save(image.filter(ImageFilter.GaussianBlur(1.2)), name)


def portrait(name):
    w = h = 360
    image = soft_backdrop(w, h, 228, 190)
    d = ImageDraw.Draw(image)
    d.ellipse([125, 70, 235, 190], fill=95)
    d.pieslice([70, 190, 290, 420], 180, 360, fill=75)
    save(image.filter(ImageFilter.GaussianBlur(1.5)), name)


def signature(name, seed):
    r = random.Random(seed)
    w, h = 900, 240
    image = Image.new("LA", (w, h), (0, 0))
    d = ImageDraw.Draw(image)
    points, x = [], 40
    while x < w - 60:
        y = h / 2 + math.sin(x / r.uniform(18, 34)) * r.uniform(30, 70) + r.uniform(-12, 12)
        points.append((x, y))
        x += r.uniform(6, 14)
    d.line(points, fill=(20, 255), width=7, joint="curve")
    d.line([(60, h * 0.78), (w * 0.82, h * 0.7)], fill=(20, 255), width=5)
    save(image.resize((300, 80), Image.LANCZOS), name)


for name, kind in [("logo-stack.png", "stack"), ("logo-ring.png", "ring"), ("logo-grid.png", "grid"), ("logo-leaf.png", "leaf")]:
    logo_mark(name, kind)
for name, shape in [("product-bottle.jpg", "bottle"), ("product-chair.jpg", "chair"), ("product-lamp.jpg", "lamp"),
                    ("product-mug.jpg", "mug"), ("product-headphones.jpg", "headphones"), ("product-watch.jpg", "watch")]:
    product(name, shape)
for name, size, kind in [("photo-facade.jpg", (960, 600), "facade"), ("photo-pipe.jpg", (480, 360), "pipe"),
                         ("photo-concrete.jpg", (480, 360), "concrete"), ("photo-panel.jpg", (480, 360), "panel"),
                         ("photo-landscape.jpg", (1200, 600), "landscape"), ("photo-hall.jpg", (1200, 600), "hall")]:
    photo(name, *size, kind)
portrait("portrait.jpg")
signature("signature-a.png", 3)
signature("signature-b.png", 11)
print(sorted(p.name for p in OUT.iterdir()))
