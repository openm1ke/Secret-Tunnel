#!/usr/bin/env python3
"""Serve the built UI with the production CSP for an isolated browser check."""
import http.server
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
POLICY = json.loads((ROOT / "src-tauri/tauri.conf.json").read_text())["app"]["security"]["csp"]
CSP = "; ".join(key + " " + value for key, value in POLICY.items())


class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(ROOT / "dist"), **kwargs)

    def end_headers(self):
        self.send_header("Content-Security-Policy", CSP)
        super().end_headers()


if __name__ == "__main__":
    http.server.ThreadingHTTPServer(("127.0.0.1", 18443), Handler).serve_forever()
