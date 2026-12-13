#!/usr/bin/env python3
"""Serve the built UI with the production CSP for an isolated browser check."""
import http.server
import json
import argparse
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
POLICY = json.loads((ROOT / "src-tauri/tauri.conf.json").read_text())["app"]["security"]["csp"]
POLICY["frame-src"] += " 'self'"
CSP = "; ".join(key + " " + value for key, value in POLICY.items())


class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(ROOT / "dist"), **kwargs)

    def end_headers(self):
        self.send_header("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'none'; img-src 'none'" if self.path.startswith("/terminal/") else CSP)
        super().end_headers()

    def do_GET(self):
        if self.path == "/__test_ready":
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"ready")
        else:
            super().do_GET()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=18443)
    args = parser.parse_args()
    http.server.ThreadingHTTPServer(("127.0.0.1", args.port), Handler).serve_forever()
