"""Peak memory of one render against page count, with and without one distinct photo per page.

Each page has a heading, a paragraph and, with images, a distinct 640x480 JPEG (noise over a
gradient, quality 85, about 110 KiB). Every size runs in a fresh container limited to one CPU;
one warm-up render, then three measured ones, sampling the container's cgroup memory every 5 ms.
The middle of the three peaks is reported.

    python3 bench/image-memory/image_memory.py IMAGE [SIZES] [text|images]
    python3 bench/image-memory/image_memory.py local:/path/to/pressjet 1,100,500 images

IMAGE is a Pressjet image, or local:PATH to run a Linux binary in debian:trixie-slim.
Limits are raised so a 500-page document with 500 photos is accepted.
"""
import base64, io, json, random, subprocess, sys, time, urllib.request
sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parent.parent))
from cgroup_metrics import Sample, container_group
from PIL import Image

import os
IMAGE = sys.argv[1]
NAME = f"pj-memscale-{os.getpid()}"
PORT = 18099
KEY = "memscale-" + "a" * 40
PARA = ("Lessee shall keep the premises in good repair and return them in the same condition, "
        "ordinary wear excepted. Notices go to the addresses above. ") * 6

def jpeg(i):
    rnd = random.Random(i)
    im = Image.effect_noise((640, 480), 40 + i % 30).convert("RGB")
    grad = Image.linear_gradient("L").resize((640, 480)).convert("RGB")
    im = Image.blend(im, grad, 0.5)
    im = Image.blend(im, Image.new("RGB", (640, 480), (rnd.randrange(256), rnd.randrange(256), rnd.randrange(256))), 0.3)
    buf = io.BytesIO(); im.save(buf, "JPEG", quality=85)
    return base64.b64encode(buf.getvalue()).decode()

def doc(n, images, cache):
    pages = []
    for i in range(n):
        kids = [{"type": "text", "properties": {"style": {"fontSize": 18, "fontWeight": "bold"}}, "children": [f"Section {i+1}"]},
                {"type": "text", "properties": {"style": {"marginTop": 8, "fontSize": 10}}, "children": [PARA]}]
        if images:
            if i not in cache: cache[i] = jpeg(i)
            kids.append({"type": "view", "properties": {"style": {"marginTop": 12}}, "children": [
                {"type": "image", "properties": {"src": cache[i], "style": {"width": 400, "height": 300}}, "children": []}]})
        pages.append({"type": "page", "properties": {"size": "A4", "style": {"padding": 40}}, "children": kids})
    return {"version": 1, "layout": {"type": "document", "properties": {"title": "Scale"}, "children": pages}}

def post(body):
    req = urllib.request.Request(f"http://127.0.0.1:{PORT}/v1/generate", data=body, method="POST",
        headers={"authorization": f"Bearer {KEY}", "content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=300) as r:
        return r.status, r.read()

def image_args():
    if IMAGE.startswith("local:"):
        path = IMAGE.removeprefix("local:")
        return ["-e", "PRESSJET_PORT=8080", "--user", "65532", "-v", f"{path}:/usr/local/bin/pressjet:ro",
                "debian:trixie-slim", "/usr/local/bin/pressjet", "serve"]
    return [IMAGE]

def start():
    subprocess.run(["docker", "rm", "-f", NAME], capture_output=True)
    subprocess.check_call(["docker", "run", "-d", "--name", NAME, "--cpus=1", "-p", f"127.0.0.1:{PORT}:8080",
        "-e", "PRESSJET_EXPERIMENTAL_REUSE", "-e", f"PRESSJET_API_KEY={KEY}", "-e", "PRESSJET_MAX_PAGES=2000", "-e", "PRESSJET_MAX_PIXELS=200000000",
        "-e", "PRESSJET_MAX_NODES=500000", "-e", f"PRESSJET_MAX_REQUEST_BYTES={256*2**20}",
        "-e", f"PRESSJET_MAX_RESPONSE_BYTES={512*2**20}", "-e", "PRESSJET_WORKER_HEAP_MB=8192",
        "-e", "PRESSJET_TIMEOUT_MS=300000", "-e", "PRESSJET_CACHE_BYTES=0", *image_args()], stdout=subprocess.DEVNULL)
    for _ in range(200):
        try:
            urllib.request.urlopen(f"http://127.0.0.1:{PORT}/health", timeout=1); return
        except Exception: time.sleep(0.05)
    raise SystemExit("server did not start")

cache = {}
out = []
SIZES = [int(x) for x in (sys.argv[2].split(",") if len(sys.argv) > 2 else "1,50,100,200,500".split(","))]
KINDS = [False, True] if len(sys.argv) <= 3 else [sys.argv[3] == "images"]
for images in KINDS:
    for n in SIZES:
        body = json.dumps(doc(n, images, cache)).encode()
        start()  # fresh container per size, so earlier peaks don't carry over
        group = container_group(NAME)
        post(json.dumps(doc(1, images, cache)).encode())  # warm-up
        runs = []
        for _ in range(3):
            with Sample(group) as s:
                status, pdf = post(body)
            runs.append((s.metrics(), s.elapsed_ms, len(pdf), status))
        runs.sort(key=lambda r: r[0]["ram_peak_sampled_mib"])
        m, ms, size, status = runs[1]
        row = {"images": images, "pages": n, "status": status, "request_mib": round(len(body)/2**20, 2),
               "pdf_mib": round(size/2**20, 2), "ram_before_mib": m["ram_before_mib"],
               "ram_peak_mib": m["ram_peak_sampled_mib"], "max_peak_mib": runs[-1][0]["ram_peak_sampled_mib"],
               "ms": round(ms, 1), "cpu_ms": round(m["cpu_ms"], 1)}
        print(json.dumps(row), flush=True); out.append(row)
subprocess.run(["docker", "rm", "-f", NAME], capture_output=True)
