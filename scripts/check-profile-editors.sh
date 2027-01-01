#!/usr/bin/env bash
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo"
command -v npx >/dev/null
mkdir -p output/playwright
ui_cli=(npx --yes --package @playwright/cli@0.1.25 playwright-cli)
ui_session="profile-editors-$$"
ui_port="$(python3 - <<'PY'
import socket
with socket.socket() as sock:
    sock.bind(('127.0.0.1', 0))
    print(sock.getsockname()[1])
PY
)"
python3 scripts/serve-csp-check.py --port "$ui_port" > output/playwright/editor-server.log 2>&1 &
ui_server_pid=$!
cleanup() {
  kill "$ui_server_pid" 2>/dev/null || true
  wait "$ui_server_pid" 2>/dev/null || true
  "${ui_cli[@]}" --session "$ui_session" close >/dev/null 2>&1 || true
}
trap cleanup EXIT
python3 - "$ui_port" <<'PY'
import sys, time, urllib.error, urllib.request
deadline = time.monotonic() + 15
while True:
    try:
        with urllib.request.urlopen(f'http://127.0.0.1:{sys.argv[1]}/__test_ready', timeout=1) as response:
            assert response.read() == b'ready'
        break
    except urllib.error.URLError:
        if time.monotonic() >= deadline:
            raise
        time.sleep(0.1)
PY
ui_suites=(profile-editors overview-ui ssh-traffic-ui workspace-layout dns-ui windows-dns-ui route-failover-ui transport-health-ui connection-observations-ui privacy-status-ui macos-guard-ui files-ui server-monitor-ui terminal-ui)
if (( $# )); then ui_suites=("$@"); fi
for ui_fixture in "${ui_suites[@]}"; do
  case "$ui_fixture" in
    profile-editors|overview-ui|ssh-traffic-ui|workspace-layout|dns-ui|windows-dns-ui|route-failover-ui|transport-health-ui|connection-observations-ui|privacy-status-ui|macos-guard-ui|files-ui|server-monitor-ui|terminal-ui) ;;
    *) echo "Unknown UI suite: $ui_fixture" >&2; exit 2 ;;
  esac
  ui_script="scripts/check-$ui_fixture.js"
  "${ui_cli[@]}" --session "$ui_session" open "http://127.0.0.1:$ui_port/__test_ready" > "output/playwright/$ui_fixture-browser.log" 2>&1
  if ! "${ui_cli[@]}" --session "$ui_session" run-code --filename "$ui_script" > "output/playwright/$ui_fixture-checks.log" 2>&1; then
    head -45 "output/playwright/$ui_fixture-checks.log"
    exit 1
  fi
  "${ui_cli[@]}" --session "$ui_session" close >/dev/null
done
python3 - "${ui_suites[@]}" <<'PY'
import json, pathlib, sys
results = {}
for suite in sys.argv[1:]:
    path = pathlib.Path(f'output/playwright/{suite}-checks.log')
    result = json.loads(path.read_text().split('### Result\n', 1)[1].splitlines()[0])
    if suite == 'profile-editors':
        assert result['passed'] >= 24, result
    else:
        assert result.startswith('PASS:'), result
    results[suite] = result
pathlib.Path('output/playwright/editor-checks.json').write_text(json.dumps(results, indent=2) + '\n')
print(f"PASS: {len(results)} desktop suites; production CSP, isolated IPC; details in editor-checks.json")
PY
