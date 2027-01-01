"""Verify the deployed hosting catalog, allowing overlapping Pages builds."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time
from urllib.request import Request, urlopen


def wait_for_catalog(repo, commit, url, expected):
    endpoint = f"repos/{repo}/pages/builds"
    start = time.monotonic()
    requested = False
    attempt = 0
    last = "no response"
    while time.monotonic() - start < 480:
        attempt += 1
        builds = json.loads(subprocess.check_output(["gh", "api", endpoint]))
        statuses = [b["status"] for b in builds if b["commit"] == commit]
        status = "built" if "built" in statuses else (statuses[0] if statuses else "other commit")
        last = f"Pages status: {status}"
        # A cancelled build can report errored before another build of this SHA succeeds.
        if status == "built":
            try:
                query = f"?commit={commit}&attempt={attempt}"
                request = Request(url + query, headers={"Cache-Control": "no-cache"})
                with urlopen(request, timeout=15) as response:
                    actual = hashlib.sha256(response.read(262145)).hexdigest()
                if actual == expected:
                    return
                last += f", public SHA-256: {actual}"
            except OSError as error:
                last += f", download failed: {error}"
        elif not requested and all(s == "errored" for s in statuses) and time.monotonic() - start >= 60:
            # Some token pushes don't trigger Pages. Give automatic builds time to start.
            requested = True
            print("Requesting one fallback Pages build", flush=True)
            subprocess.run(["gh", "api", "--method", "POST", endpoint], check=True)
        print(last, flush=True)
        time.sleep(10)
    raise SystemExit(f"Catalog verification timed out for {commit}. Expected SHA-256: {expected}. {last}")


if __name__ == "__main__":
    repo = os.environ["GITHUB_REPOSITORY"]
    owner, name = repo.split("/")
    url = f"https://{owner}.github.io/{name}/catalog/hosting-v1.json"
    digest = hashlib.sha256(Path(os.environ["CANDIDATE"]).read_bytes()).hexdigest()
    wait_for_catalog(repo, sys.argv[1], url, digest)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
        summary.write(f"Published and verified: [{url}]({url})\n\nSHA-256: {digest}\n")
