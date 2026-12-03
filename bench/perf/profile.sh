#!/bin/sh
# Usage:
#   bench/perf/profile.sh <case> [<case> ...]          stage profile of the `speed` example (glibc)
#   bench/perf/profile.sh --worker <case> [<case> ...] the server's worker, glibc and static musl
#   bench/perf/profile.sh --dhat <case>                 heap bytes at peak by call site (dhat)
#
# Stage profile: builds `speed` with symbols (CARGO_PROFILE_RELEASE_DEBUG=1, STRIP=false, into
# target/profile so the plain release build stays untouched), then runs
# `perf record -F 1500 --call-graph dwarf` on `speed --only <case>` in a container started with
# `--cap-add PERFMON` (root inside: the host has perf_event_paranoid=4), pinned to one P-core
# (PERF_CPU, default 2; the hybrid CPU needs the cpu_core PMU). It prints, over the samples taken
# inside a render, the share of each stage, self time by crate and the inclusive time of the named
# functions. Raw perf.data and `perf script` output stay in target/profile/perf (git-ignored).
# No `-g` before `--call-graph dwarf`: with it, perf 6.12 stops every stack at the first glibc
# frame (malloc, memcpy), which hides the allocator's callers.
#
# Worker: builds the server with symbols for glibc (dev image) and as the static musl binary
# (rust:1.100-alpine, like scripts/build-binary.sh, into target/profile-musl), feeds each the same
# job frames for the case through `pressjet worker` (the process that renders in production) and
# prints self time by crate for both, so the allocator's and the kernel's share can be compared.
#
# dhat: builds `speed` with the `dhat-heap` feature (the example's global allocator becomes
# dhat's), renders the case once after the two warm-ups, and prints the call sites holding the
# most bytes at the moment of peak heap.
#
# PROFILE_SECONDS (default 4) sets how long the renders of each case run under perf; the number of
# runs comes from the case's median in baseline-c05ade5.json.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
image=${PRESSJET_DEV_IMAGE:-pressjet-dev:1.100}
cpu=${PERF_CPU:-2}
seconds=${PROFILE_SECONDS:-4}
out=$root/target/profile/perf
mode=stage

case ${1:-} in
--worker | --dhat) mode=${1#--}; shift ;;
esac
[ $# -gt 0 ] || { sed -n '2,5p' "$0" >&2; exit 2; }
mkdir -p "$out"

# The cargo registry cache; CARGO_HOME_DIR points at a shared one. Made here so Docker does not
# create it as root.
cargo_home=${CARGO_HOME_DIR:-$root/target/cargo-home}
mkdir -p "$cargo_home"

docker_run() {
    docker run --rm --user "$(id -u):$(id -g)" --cap-add PERFMON \
        -e CARGO_HOME=/cargo-home -e CARGO_TARGET_DIR=/app/target/profile \
        -e CARGO_PROFILE_RELEASE_DEBUG=1 -e CARGO_PROFILE_RELEASE_STRIP=false \
        -v "$cargo_home:/cargo-home" \
        -v "$root:/app" -w /app "$@"
}

# Renders per profile: PROFILE_SECONDS divided by the case's baseline median, at least 3.
runs_for() {
    python3 - "$root/bench/perf/baseline-c05ade5.json" "$1" "$seconds" <<'PY'
import json, sys
path, name, seconds = sys.argv[1:]
cases = {case["name"]: case for case in json.load(open(path))["cases"]}
median = cases[name]["median_ms"] if name in cases else 50.0
print(max(3, round(float(seconds) * 1000 / median)))
PY
}

# glibc's internal symbols (_int_malloc, __memmove_*) come from Debian's libc6-dbg for the image's
# libc, unpacked once into target/profile/libc-debug and mounted at /usr/lib/debug.
libc_debug() {
    [ -d "$root/target/profile/libc-debug/root/usr/lib/debug" ] && return
    mkdir -p "$root/target/profile/libc-debug"
    docker run --rm --user 0 -v "$root/target/profile/libc-debug:/out" "$image" sh -c '
        cd /out && apt-get update -qq >/dev/null && apt-get download -qq libc6-dbg 2>/dev/null &&
        dpkg -x libc6-dbg_*.deb root && chown -R "$1" /out' sh "$(id -u):$(id -g)"
}

# perf record then perf script (inline frames, demangled), as root in a pinned container; the files
# are handed back to the user. IPC_LOCK lets perf use a larger buffer, so fewer samples are lost.
# perf 6.12 unwinds through glibc in only some processes (it depends on where libc is mapped, and
# the container may not turn address randomisation off), so a recording in which fewer than 80 %
# of the samples that stop in glibc unwind past it is taken again, up to six times.
record() { # <label> <command...>
    label=$1
    shift
    docker_run --user 0 --cap-add IPC_LOCK --cpuset-cpus "$cpu" \
        -v "$root/target/profile/libc-debug/root/usr/lib/debug:/usr/lib/debug:ro" "$image" sh -c '
        name=$1; uid=$2; cpu=$3; shift 3
        data=target/profile/perf/$name.data
        for attempt in 1 2 3 4 5 6; do
            perf record -q -N -m 1024 -e cpu_core/cycles/ -F 1500 --call-graph dwarf,32768 \
                -o "$data" -- taskset -c "$cpu" "$@" > /dev/null
            unwound=$(perf script -f -i "$data" -F ip,dso 2> /dev/null | awk "
                /^\$/ { if (libc) { total++; if (user > 3) deep++ } libc = 0; user = 0; leaf = 1; next }
                \$1 !~ /^ffff/ { user++; if (leaf && /libc[.]so/) libc = 1; leaf = 0 }
                END { print (total ? int(100 * deep / total) : 100) }")
            echo "$name: attempt $attempt, $unwound % of the samples in glibc unwound" >&2
            [ "$unwound" -ge 80 ] && break
        done
        perf script -f -i "$data" -F period,ip,sym,dso --inline 2> /dev/null | c++filt |
            sed -E "s/\[[0-9a-f]{16}\]//g" > "target/profile/perf/$name.txt"
        chown "$uid" "$data" "$data.old" "target/profile/perf/$name.txt" 2> /dev/null || true
    ' sh "$label" "$(id -u):$(id -g)" "$cpu" "$@"
}

analyze() { # <view> <render-frame-regex> <perf script file...>
    python3 - "$@" <<'PY'
import re, sys
from collections import Counter

view, render_frame, *paths = sys.argv[1:]
MALLOC = re.compile(r"^(__GI_)?(__libc_)?(malloc|free|cfree|realloc|calloc|posix_memalign|"
                    r"aligned_alloc|memalign)$|^_int_|^malloc_|^unlink_chunk|^tcache|^sysmalloc|"
                    r"^systrim|^alloc_perturb|^__rust_(alloc|dealloc|realloc|alloc_zeroed)$|^__rdl_|"
                    r"^__rg_|^alloc_(slot|group)$|^get_meta$|^enframe$|^nontrivial_free$|^__malloc_|"
                    r"^__brk$|^__sbrk$|^brk$|^sbrk$")
MEMORY = re.compile(r"^(__)?(mem|str|wmem)[a-z0-9]*(_[a-z0-9_]+)?(@.*)?$")
PRIMITIVE = re.compile(r"^(f32|f64|u8|u16|u32|u64|usize|i8|i16|i32|i64|isize|bool|char|str)\b")


def crate_of(symbol):
    """The crate of a demangled Rust symbol; drop glue counts for the dropped type's crate."""
    drop = re.match(r"core::ptr::drop_in_place::<(.*)>$", symbol)
    if drop:
        symbol = drop.group(1)
    while True:
        stripped = re.sub(r"^(<|&|mut |dyn |impl |\(|\[|\*const |\*mut )", "", symbol)
        if stripped == symbol:
            break
        symbol = stripped
    if PRIMITIVE.match(symbol):
        return "core"
    return re.split(r"::|<| |\[|\]|;|\)|,", symbol, maxsplit=1)[0] or "unknown"


def bucket(symbol, dso, address):
    """Self-time bucket: kernel, allocator and memory primitives apart, else the symbol's crate."""
    if address.startswith("ffff"):
        return "kernel"
    if re.match(r"^_*pthread_mutex_(lock|unlock)$", symbol):
        return "pthread mutex (dlmalloc's global lock on musl)"
    if MALLOC.search(symbol) or symbol.startswith(("dlmalloc::", "<dlmalloc::", "__rustc::__rust_")):
        return "malloc/free/realloc"
    if "::" not in symbol and MEMORY.match(symbol):
        return "memcpy/memmove/memset/memcmp"
    if symbol == "[unknown]" or "::" not in symbol:
        return "libc and other unnamed"
    crate = crate_of(symbol)
    return "std (core/alloc/std)" if crate in ("core", "alloc", "std") else crate


# Inclusive markers: a sample counts once for each marker any of its frames (inline or not) matches.
END = r"(::\{closure.*|::<.*>)?$"
NAMED = [
    ("tree::build", r"layout::tree::build(_with)?" + END),
    ("lay_out (layout and pagination)", r"pressjet_engine::layout::lay_out" + END),
    ("run_pass (one Taffy pass)", r"layout::engine::run_pass" + END),
    ("taffy compute", r"^<?taffy::compute::|compute_layout_with_measure"),
    ("Shaped::new", r"layout::text::Shaped>::new" + END),
    ("shaping (Shaped::new, shape_segment, harfrust)",
     r"layout::text::Shaped>::new|layout::text::shape_segment|^<?harfrust::"),
    ("line breaking (measure_text, TextBlock::lines)",
     r"engine::measure_text|engine::text_lines|TextBlock>::lines|text::Shaped>::lines"),
    ("paint::write (painting and PDF)", r"pressjet_engine::layout::paint::write" + END),
    ("paint_text", r"layout::paint::paint_text" + END),
    ("draw_glyphs (krilla)", r"krilla::surface::Surface>::draw_glyphs"),
    ("krilla Document::finish", r"krilla::document::Document>::finish" + END),
    ("serde_json", r"serde_json::"),
    ("deflate", r"zlib_rs::deflate|<?flate2::.*(Encoder|deflate|compress)|miniz_oxide::deflate"),
    ("pressjet_html::compile", r"^pressjet_html::compile" + END),
]


def stage(symbols):
    """The stage a sample belongs to: the first rule below that one of its frames satisfies."""
    def has(pattern):
        return any(re.search(pattern, symbol) for symbol in symbols)

    if has(r"layout::text::Shaped>::new|layout::text::shape_segment|^<?harfrust::"):
        return "shaping"
    if has(r"zlib_rs::deflate|<?flate2::.*(Encoder|deflate|compress)|miniz_oxide::deflate"):
        return "deflate"
    if has(r"^<?(png|image|zune_[a-z]+|fdeflate)::|zlib_rs::inflate|miniz_oxide::inflate"):
        return "image decode"
    if has(r"layout::paint::paint_text" + END):
        return "glyph emission: paint_text"
    if has(r"pressjet_engine::layout::paint::write" + END):
        if has(r"krilla::document::Document>::finish" + END):
            return "painting: PDF assembly (krilla finish)"
        return "painting: other (borders, backgrounds, tags)"
    if has(r"layout::engine::run_pass" + END):
        if has(r"engine::measure_text|engine::text_lines|TextBlock>::lines|text::Shaped>::lines"):
            return "layout: line breaking and text measure"
        if has(r"^<?taffy::compute::|compute_layout_with_measure"):
            return "layout: taffy compute"
        return "layout: TaffyTree rebuild per pass"
    if has(r"pressjet_engine::layout::lay_out" + END + "|layout::paginate::"):
        return "layout: windows, pagination, numbering"
    if has(r"layout::tree::build(_with)?" + END):
        return "input: tree build"
    if has(r"^pressjet_html::"):
        return "html: compile"
    if has(r"serde_json::de::|serde_json::value::de::|serde_json::read::"):
        return "input: request parse (serde_json)"
    if has(r"serde_json::ser::|serde_json::value::ser|<serde_json::value::Value as core::fmt::Display>"):
        return "html: serialize the compiled request"
    return "other in render (drops, glue)"


LINE = re.compile(r"^\s*([0-9a-f]+) (.*?)(?: \(([^()]*)\))?$")


def samples(path):
    """(period, [(symbol, dso, address, inlined)]) per sample, innermost frame first."""
    period, frames = None, []
    for line in open(path, errors="replace"):
        if not line.strip():
            if period is not None:
                yield period, frames
            period, frames = None, []
        elif period is None:
            period = int(line.split()[0])
        else:
            match = LINE.match(line.rstrip("\n"))
            if match:
                address, symbol, dso = match.groups()
                frames.append((symbol.strip(), dso or "", address, dso == "inlined"))
    if period is not None:
        yield period, frames


def table(title, counter, total, limit=None):
    print(f"\n{title}\n\n| | share |\n|---|---:|")
    for name, value in counter.most_common(limit):
        print(f"| {name} | {100 * value / total:.1f} % |")


for path in paths:
    total = inside = 0
    by_crate, by_stage, named = Counter(), Counter(), Counter()
    for period, frames in samples(path):
        total += period
        # The first frame that is not inlined is the function the sample's address belongs to.
        physical = next((frame for frame in frames if not frame[3]), frames[-1] if frames else
                        ("[unknown]", "", "0", False))
        by_crate[bucket(physical[0], physical[1], physical[2])] += period
        symbols = [frame[0] for frame in frames]
        if not any(re.search(render_frame, symbol) for symbol in symbols):
            continue
        inside += period
        by_stage[stage(symbols)] += period
        for name, pattern in NAMED:
            if any(re.search(pattern, symbol) for symbol in symbols):
                named[name] += period
        if any(bucket(s, d, a) == "malloc/free/realloc" for s, d, a, _ in frames):
            named["malloc/free/realloc (with callees)"] += period
    print(f"\n### {path.rsplit('/', 1)[-1]}\n")
    print(f"{total / 1e9:.2f} G cycles sampled. "
          f"{100 * inside / max(total, 1):.1f} % of the process's cycles have a stack that reaches a "
          "render; the rest is setup, exit and stacks perf could not unwind (often inside malloc).")
    if inside and view == "stage":
        table("Stages (share of the cycles inside a render)", by_stage, inside)
        print("\nInclusive time (share of the cycles inside a render)\n\n| function | inclusive |\n|---|---:|")
        for name in [name for name, _ in NAMED] + ["malloc/free/realloc (with callees)"]:
            print(f"| {name} | {100 * named[name] / inside:.1f} % |")
    table("Self time by crate (share of all the process's cycles)", by_crate, total, 16)
PY
}

libc_debug
case $mode in
stage)
    docker_run "$image" cargo build --release --locked -p pressjet-engine --example speed
    for name in "$@"; do
        record "$name.speed" target/profile/release/examples/speed --only "$name" --runs "$(runs_for "$name")"
        analyze stage 'speed::Input>::render$' "$out/$name.speed.txt"
    done
    ;;
worker)
    docker_run "$image" cargo build --release --locked -p pressjet-server
    docker run --rm -e CARGO_HOME=/cargo-home -e CARGO_TARGET_DIR=/app/target/profile-musl \
        -e CARGO_PROFILE_RELEASE_DEBUG=1 -e CARGO_PROFILE_RELEASE_STRIP=false \
        -v "$cargo_home:/cargo-home" -v "$root:/app" -w /app \
        rust:1.100-alpine sh -c "apk add --no-cache musl-dev >/dev/null &&
            cargo build --release --locked -p pressjet-server; status=\$?;
            chown -R $(id -u):$(id -g) /app/target/profile-musl /cargo-home; exit \$status"
    for name in "$@"; do
        python3 - "$name" "$(runs_for "$name")" "$out/$name.frames" <<'PY'
import base64, json, struct, sys, zlib

# The same documents as examples/speed.rs, as worker job frames (crates/pressjet-server/src/protocol.rs).
name, runs, path = sys.argv[1], int(sys.argv[2]), sys.argv[3]


def node(kind, properties, children):
    return {"type": kind, "properties": properties, "children": children}


def text(style, content):
    return node("text", {"style": style}, [content])


def page(children):
    footer = node("text", {"fixed": True, "pageNumberText": "Page {pageNumber} of {totalPages}",
                           "style": {"position": "absolute", "bottom": 24, "left": 48, "right": 48,
                                     "textAlign": "right", "fontSize": 8}}, [])
    page = node("page", {"size": "A4", "style": {"fontFamily": "Archivo", "fontSize": 10, "lineHeight": 1.4,
                                                 "padding": 48, "paddingBottom": 60}}, [footer, *children])
    return {"version": 1, "layout": node("document", {"title": "Speed"}, [page])}


def invoice(rows):
    def cell(value, width):
        return text({"flex": 1} if width is None else {"width": width}, value)

    def row(values, fixed):
        return node("view", {"fixed": fixed, "wrap": False,
                             "style": {"flexDirection": "row", "gap": 8, "paddingVertical": 4,
                                       "borderBottomWidth": 0.5, "borderBottomColor": "#dddddd"}},
                    [cell(values[0], None), cell(values[1], 40.0), cell(values[2], 70.0)])

    table = [row(["Item", "Qty", "Price"], True)]
    table += [row([f"Freight charge {i}, pallet and handling", "2", f"{i}.50"], False) for i in range(rows)]
    return page([node("view", {}, table)])


def report(sections):
    paragraph = ("The carrier shall deliver the goods in the condition received, and any claim for "
                 "loss or damage must be made in writing within nine months of delivery, with the bill of lading "
                 "and the invoice attached. Charges not paid within thirty days carry interest at the rate stated.")
    body = []
    for i in range(sections):
        body += [text({"fontSize": 12, "fontWeight": "bold", "marginTop": 10}, f"{i}. Terms"),
                 text({"textAlign": "justify", "marginBottom": 6}, f"{paragraph} {paragraph}"),
                 text({"textAlign": "justify", "marginBottom": 6}, paragraph)]
    return page(body)


def logo_png():
    # The 200x80 gradient of speed.rs's logo_png; the pixels match, the zlib stream may not.
    rows = b"".join(b"\0" + bytes(v for x in range(200) for v in (x * 255 // 199, y * 255 // 79, (x + y) % 256, 255))
                    for y in range(80))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    return base64.b64encode(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 200, 80, 8, 6, 0, 0, 0))
                            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")).decode()


def html_invoice(rows, logo=None):
    logo = f"<img src='data:image/png;base64,{logo}' width='200' height='80' alt='Logo'>" if logo else ""
    body = "".join(f"<tr><td>Freight charge {i}, pallet and handling</td><td>2</td><td>{i}.50</td></tr>"
                   for i in range(rows))
    return ("<meta charset='utf-8'><style>@page { size: A4; margin: 36pt }\n"
            "body { font-family: Archivo; font-size: 10pt }\n"
            "table { width: 100%; border-collapse: collapse }\n"
            "td, th { padding: 4pt; text-align: left; border-bottom: 0.5pt solid #dddddd }\n"
            "tr { break-inside: avoid }</style>\n"
            f"{logo}<table><thead><tr><th>Item</th><th>Qty</th><th>Price</th></tr></thead><tbody>{body}</tbody></table>")


kind, _, size = name.rpartition("-")
if kind == "invoice":
    operation, body = 1, invoice(int(size))
elif kind == "report":
    operation, body = 1, report(int(size))
elif kind == "html-invoice":
    operation, body = 7, {"version": 1, "html": html_invoice(int(size))}
elif name == "invoice-logo-png":
    operation, body = 7, {"version": 1, "html": html_invoice(30, logo_png())}
else:
    raise SystemExit(f"--worker has no job frames for {name}")
data = json.dumps(body, separators=(",", ":")).encode()
frame = struct.pack("<BQQQQI", operation, 2000, 24_000_000, 1_000_000, 1 << 30, len(data)) + data
frame += struct.pack("<I", 0) + b"\0"
with open(path, "wb") as out:
    out.write(frame * (runs + 2))
PY
        record "$name.worker-glibc" sh -c 'target/profile/release/pressjet worker < "$0"' "target/profile/perf/$name.frames"
        record "$name.worker-musl" sh -c 'target/profile-musl/release/pressjet worker < "$0"' "target/profile/perf/$name.frames"
        analyze crate 'worker::run_job$' "$out/$name.worker-glibc.txt" "$out/$name.worker-musl.txt"
    done
    ;;
dhat)
    [ $# -eq 1 ] || { echo "--dhat takes one case" >&2; exit 2; }
    # Its own target dir, so the dhat build does not replace the `speed` binary the stages profile.
    docker_run -e CARGO_TARGET_DIR=/app/target/profile-dhat "$image" \
        cargo build --release --locked -p pressjet-engine --example speed --features dhat-heap
    docker_run -w /app/target/profile/perf "$image" \
        /app/target/profile-dhat/release/examples/speed --only "$1" --runs 1
    mv "$out/dhat-heap.json" "$out/$1.dhat.json"
    python3 - "$out/$1.dhat.json" <<'PY'
import json, re, sys

# dhat-heap.json: "pps" are allocation sites, "gb" their bytes live at the global peak (t-gmax),
# "fs" their frames (innermost first) as indices into "ftbl". Each site is named by the first
# frame in the engine or the example (whose code asked for the memory) and by the first frame
# outside the allocator and the standard library (the container that allocated).
data = json.load(open(sys.argv[1]))
frames = [re.sub(r" \(.*\)$", "", re.sub(r"^0x[0-9a-f]+: ", "", frame)) for frame in data["ftbl"]]
library = re.compile(r"^<?(dhat|alloc|core|std|hashbrown)::|^<<?(alloc|core|std)::|^\[root\]|^__rust")
ours = re.compile(r"^<*(pressjet_engine|pressjet_html|speed)::")
closure = re.compile(r"::\{closure#\d+\}")
peak = sum(site["gb"] for site in data["pps"])
print(f"\nheap at peak (t-gmax): {peak / 1024 / 1024:.1f} MiB in {sum(s['gbk'] for s in data['pps'])} blocks; "
      f"total allocated over the run: {sum(s['tb'] for s in data['pps']) / 1024 / 1024:.0f} MiB "
      f"in {sum(s['tbk'] for s in data['pps'])} blocks\n")
sites = {}
for site in data["pps"]:
    names = [frames[index] for index in site["fs"]]
    own = next((name for name in names if ours.match(name)), "(no engine frame)")
    container = next((name for name in names if not library.match(name)), names[-1])
    key = (closure.sub("", own), closure.sub("", container))
    sites[key] = sites.get(key, 0) + site["gb"]
print("| engine call site | allocated by | bytes at peak | share |\n|---|---|---:|---:|")
for (own, container), value in sorted(sites.items(), key=lambda item: -item[1])[:15]:
    container = "" if container == own else f"`{container[:110]}`"
    print(f"| `{own[:110]}` | {container} | {value / 1024 / 1024:.1f} MiB | {100 * value / peak:.1f} % |")
PY
    ;;
esac
