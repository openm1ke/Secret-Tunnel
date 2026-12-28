#!/usr/bin/env bash
# Called by tunnel-core/tests/device_access.rs on a disposable emulator only.
set -eu
[[ "$1" =~ ^emulator-[0-9]+$ && "$2" =~ ^[0-9]+$ ]]
export ANDROID_SERIAL="$1"
pkg=dev.secrettunnel.android.testbuild
[[ "$(adb shell getprop ro.kernel.qemu </dev/null | tr -d '\r')" == 1 ]]
adb reverse --no-rebind "tcp:$2" "tcp:$2" </dev/null
trap 'adb reverse --remove "tcp:$2"; adb shell run-as "$pkg" rm -f cache/p2-local-fixture' EXIT
# The one-use fixture stays out of argv, logcat and the shared filesystem.
adb shell -T "run-as $pkg sh -c 'umask 077; cat >cache/p2-local-fixture'"
result=$(adb shell am instrument -w -e class dev.secrettunnel.android.DeviceAccessTest -e fixture true "$pkg.test/androidx.test.runner.AndroidJUnitRunner")
printf '%s\n' "$result"
grep -Fq 'OK (1 test)' <<<"$result"
