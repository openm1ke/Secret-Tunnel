#!/usr/bin/env python3
"""Exercise the published directory layout without deploying or building clients."""
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]
CLI = ["npx", "--yes", "--package", "@playwright/cli@0.1.25", "playwright-cli"]


class Handler(SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def check():
    with tempfile.TemporaryDirectory() as work:
        site = Path(work) / "Secret-Tunnel"
        shutil.copytree(ROOT / "site", site)
        shutil.copyfile(ROOT / "docs/SETUP-FOR-AI.md", site / "setup-for-ai.md")
        handler = partial(Handler, directory=work)
        with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            cli = CLI + ["--session", f"site-{server.server_port}"]
            try:
                url = f"http://127.0.0.1:{server.server_port}/Secret-Tunnel/"
                subprocess.run([*cli, "open", url], cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
                test = subprocess.run([*cli, "run-code", "--filename", "scripts/check-site.js"],
                                      cwd=ROOT, text=True, capture_output=True)
                if test.returncode or "### Result\n" not in test.stdout:
                    raise SystemExit(test.stdout + test.stderr)
                result = json.loads(test.stdout.split("### Result\n", 1)[1].splitlines()[0])
                print("PASS site", result)
            finally:
                subprocess.run([*cli, "close"], cwd=ROOT, stdout=subprocess.DEVNULL)
                server.shutdown()


if __name__ == "__main__":
    check()
