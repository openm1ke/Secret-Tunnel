#!/usr/bin/env bash
# Called only by the opt-in device_access lab with disposable loopback keys.
set -eu
pkg=dev.secrettunnel.android.protectionlab
[[ "$1" =~ ^21[0-9]{3}$ ]]
adb shell pm path --user 0 "$pkg" </dev/null | grep -q '^package:'
port="$1"
adb reverse --no-rebind "tcp:$1" "tcp:$1" </dev/null
cleanup() {
  local rc=0
  adb reverse --remove "tcp:$port" || rc=1
  adb shell run-as "$pkg" rm -f cache/route-lab-key cache/route-lab.json || rc=1
  return "$rc"
}
trap cleanup EXIT
adb shell run-as "$pkg" mkdir -p cache </dev/null
if [[ "$2" == delegation ]]; then
  adb shell -T "run-as $pkg sh -c 'umask 077; cat >cache/route-lab.json'"
  result=$(adb shell am instrument -w --user 0 -e centerLab true -e class dev.secrettunnel.android.DeviceCenterTest "$pkg.test/androidx.test.runner.AndroidJUnitRunner")
  printf '%s\n' "$result"
  grep -Fq 'OK (1 test)' <<<"$result"
  exit 0
fi
adb shell -T "run-as $pkg sh -c 'umask 077; cat >cache/route-lab-key'" <"$2"
adb shell -T "run-as $pkg sh -c 'umask 077; cat >cache/route-lab.json'"
result=$(adb shell am instrument -w --user 0 -e routeLab true -e class dev.secrettunnel.android.RouteDiagnosticsTest "$pkg.test/androidx.test.runner.AndroidJUnitRunner")
printf '%s\n' "$result"
grep -Fq 'OK (2 tests)' <<<"$result"
