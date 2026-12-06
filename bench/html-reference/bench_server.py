"""Private single-worker benchmark adapter; use only on the internal Docker bridge."""

import json
import subprocess
from http.server import BaseHTTPRequestHandler, HTTPServer

from print_html import compile_html
from print_input import MAX_BYTES


class Benchmark(BaseHTTPRequestHandler):
    def do_POST(self):
        if self.path != "/render":
            self.send_error(404)
            return
        size = int(self.headers.get("Content-Length", "0"))
        if not 0 < size <= MAX_BYTES:
            self.send_error(413)
            return
        try:
            tree, _ = compile_html(self.rfile.read(size))
            pdf = subprocess.run(
                ["/pressjet", "render", "-"],
                input=json.dumps(tree).encode(),
                stdout=subprocess.PIPE,
                check=True,
                timeout=20,
            ).stdout
        except (ValueError, OSError, subprocess.SubprocessError):
            self.send_error(422)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/pdf")
        self.send_header("Content-Length", str(len(pdf)))
        self.end_headers()
        self.wfile.write(pdf)


if __name__ == "__main__":
    HTTPServer(("", 8080), Benchmark).serve_forever()
