"""Add a verified release executable to an otherwise universal SDK wheel.

    package-python-wheel.py <universal wheel> <x86_64|aarch64> <gnu|musl|darwin> <executable> <output dir>

The glibc build (gnu, glibc 2.28 and later) makes a manylinux_2_28 wheel, the static build (musl)
a musllinux_1_2 wheel and the macOS build (darwin, macOS 12 and later) a macosx_12_0 wheel. Each
binary gets exactly one platform tag, so pip on glibc picks the glibc build, pip on musl the
static one and pip on macOS the macOS one.
"""
import shutil
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

wheel, architecture, libc, executable, output = sys.argv[1:]
wheel = Path(wheel).resolve()
output = Path(output).resolve()
root = Path(__file__).resolve().parents[1]

if (architecture not in {"x86_64", "aarch64"} or libc not in {"gnu", "musl", "darwin"}
        or not wheel.name.endswith("-py3-none-any.whl")):
    sys.exit("Expected a universal Pressjet wheel and an x86_64 or aarch64, gnu, musl or darwin release binary")
if libc == "darwin":
    # Python's macOS platform tags name Apple silicon arm64.
    platform = f"macosx_12_0_{'arm64' if architecture == 'aarch64' else architecture}"
    system = "Operating System :: MacOS"
else:
    platform = f"manylinux_2_28_{architecture}" if libc == "gnu" else f"musllinux_1_2_{architecture}"
    system = "Operating System :: POSIX :: Linux"

with TemporaryDirectory() as tmp:
    subprocess.run([sys.executable, "-m", "wheel", "unpack", "--dest", tmp, wheel], check=True)
    package = Path(tmp) / wheel.name.removesuffix("-py3-none-any.whl")
    info = package / f"{package.name}.dist-info"
    scripts = package / f"{package.name}.data" / "scripts"
    scripts.mkdir(parents=True)
    shutil.copyfile(executable, scripts / "pressjet")
    (scripts / "pressjet").chmod(0o755)

    licenses = {
        path.name: path
        for path in (
            root / "LICENSE.md",
            root / "NOTICE",
            root / "THIRD-PARTY-LICENSES.txt",
            *(root / "crates/pressjet-engine/fonts" / name for name in (
                "OFL.txt", "LIBERATION-COPYRIGHT.txt", "DEJAVU-LICENSE.txt"
            )),
        )
    }
    renderer_licenses = info / "licenses" / "renderer"
    renderer_licenses.mkdir(parents=True)
    for name, source in licenses.items():
        shutil.copyfile(source, renderer_licenses / name)

    metadata = info / "METADATA"
    headers, body = metadata.read_text().split("\n\n", 1)
    headers = headers.replace(
        "License-Expression: Apache-2.0",
        "License-Expression: Apache-2.0 AND LicenseRef-FSL-1.1-ALv2",
    ).replace("Operating System :: OS Independent", system)
    license_headers = "\n".join(f"License-File: renderer/{name}" for name in sorted(licenses))
    metadata.write_text(f"{headers}\n{license_headers}\n\n{body}")

    wheel_info = info / "WHEEL"
    wheel_info.write_text(wheel_info.read_text().replace(
        "Tag: py3-none-any", f"Tag: py3-none-{platform}",
    ).replace("Root-Is-Purelib: true", "Root-Is-Purelib: false"))
    subprocess.run([sys.executable, "-m", "wheel", "pack", "--dest-dir", output, package], check=True)
