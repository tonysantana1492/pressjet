"""Add the verified static release executable to an otherwise universal SDK wheel."""
import shutil
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

wheel, architecture, executable, output = sys.argv[1:]
wheel = Path(wheel).resolve()
output = Path(output).resolve()
root = Path(__file__).resolve().parents[1]

if architecture not in {"x86_64", "aarch64"} or not wheel.name.endswith("-py3-none-any.whl"):
    sys.exit("Expected a universal Pressjet wheel and an x86_64 or aarch64 release binary")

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
    ).replace("Operating System :: OS Independent", "Operating System :: POSIX :: Linux")
    license_headers = "\n".join(f"License-File: renderer/{name}" for name in sorted(licenses))
    metadata.write_text(f"{headers}\n{license_headers}\n\n{body}")

    wheel_info = info / "WHEEL"
    wheel_info.write_text(wheel_info.read_text().replace(
        "Tag: py3-none-any",
        f"Tag: py3-none-manylinux_2_17_{architecture}\nTag: py3-none-musllinux_1_2_{architecture}",
    ).replace("Root-Is-Purelib: true", "Root-Is-Purelib: false"))
    subprocess.run([sys.executable, "-m", "wheel", "pack", "--dest-dir", output, package], check=True)
