"""Check selective reuse against an unmodified worker, including scope and size transitions."""
import argparse
import hashlib
import struct
import subprocess
import sys
from pathlib import Path

bench = Path(__file__).resolve().parents[2] / "bench"
sys.path[:0] = [str(bench), str(bench / "perf")]
from bench import request_for
from worker_frames import LIMITS, frame


def native_frame(body, scope):
    header = struct.pack("<BQQQQB8s8sI", 1, *LIMITS, 0, bytes(8),
                         scope.to_bytes(8, "little"), len(body))
    return header + body + bytes(5)


def jobs():
    for scope in (1, 1, 2, 1):
        for index in range(24):
            body = request_for("pressjet", 1 + index % 4, "")[1]
            if index in (12, 13, 14):
                body = body.ljust(8192 + index - 13)
            yield native_frame(body, scope)
        for case in ("invoice-30", "report-12", "html-invoice-1", "invoice-logo-png", "invoice-1650"):
            yield frame(case)

    # Alternate recurring and changing content in one scope, long enough for
    # admission, expiry, and re-admission. Each request has its own title.
    for index in range(500):
        body = request_for("pressjet", 1, "")[1]
        if (index // 50) % 2:
            body = body.replace(b"Item 0001:", f"Item {index:04d}:".encode())
        yield native_frame(body, 3)


def render(binary, frames, enabled=False):
    result = subprocess.run([binary, "worker", "512"], input=b"".join(frames), check=True,
                            env={"GLIBC_TUNABLES": "glibc.malloc.tcache_count=0",
                                 **({} if enabled else {"PRESSJET_RENDER_MODE": "legacy"})},
                            stdout=subprocess.PIPE, timeout=120)
    offset = 0
    outputs = []
    for index in range(len(frames)):
        status, size = struct.unpack_from("<BI", result.stdout, offset)
        offset += 5
        pdf = result.stdout[offset:offset + size]
        if status or len(pdf) != size or not pdf.startswith(b"%PDF"):
            raise ValueError(f"{binary}: failed job {index}")
        outputs.append(hashlib.sha256(pdf).digest())
        offset += size
    if offset != len(result.stdout):
        raise ValueError(f"{binary}: extra output")
    return outputs


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference")
    parser.add_argument("candidates", nargs="+")
    parser.add_argument("--enable", type=Path, help="Test this candidate with its default settings")
    args = parser.parse_args()
    if args.enable and str(args.enable) not in args.candidates:
        parser.error("--enable must name a candidate")
    frames = list(jobs())
    reference = render(args.reference, frames)
    for candidate in args.candidates:
        for index, digest in enumerate(render(candidate, frames, candidate == str(args.enable))):
            if digest != reference[index]:
                raise SystemExit(f"{candidate}: bytes changed in job {index}")
        print(f"{candidate}: {len(frames)} matching PDFs")
