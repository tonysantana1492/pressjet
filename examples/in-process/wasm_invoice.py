"""Run the PressJet WebAssembly engine in a Python application."""
import argparse
import json
from pathlib import Path
import tempfile

from wasmtime import Config, Engine, Linker, Module, Store, WasiConfig


class Renderer:
    def __init__(self, path):
        config = Config()
        config.consume_fuel = True
        self.engine = Engine(config)
        self.module = Module.from_file(self.engine, path)

    def render(self, html):
        payload = json.dumps({"version": 1, "html": html}).encode()
        if len(payload) > 4 * 1024 * 1024:
            raise ValueError("Render input exceeds 4 MiB")
        with tempfile.TemporaryDirectory(prefix="pressjet-wasi-") as folder:
            input_file, output_file, diagnostics = (
                Path(folder) / name for name in ("request.json", "output.pdf", "diagnostics.txt")
            )
            input_file.write_bytes(payload)
            wasi = WasiConfig()
            wasi.stdin_file = str(input_file)
            wasi.stdout_file = str(output_file)
            wasi.stderr_file = str(diagnostics)
            store = Store(self.engine)
            store.set_fuel(1_000_000_000)
            store.set_limits(memory_size=256 * 1024 * 1024)
            store.set_wasi(wasi)
            linker = Linker(self.engine)
            linker.define_wasi()
            exports = linker.instantiate(store, self.module).exports(store)
            initialize = exports.get("_initialize")
            if initialize:
                initialize(store)
            status = exports["pressjet_render"](store, 1)
            detail = diagnostics.read_text()
            if status != 0:
                raise ValueError(detail.strip() or "Render failed")
            return output_file.read_bytes(), json.loads(detail) if detail else []


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("module", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    renderer = Renderer(args.module)
    pdf, diagnostics = renderer.render("<h1>Invoice 42</h1><p>Total: $24</p>")
    args.output.write_bytes(pdf)
    print(json.dumps(diagnostics))


if __name__ == "__main__":
    main()
