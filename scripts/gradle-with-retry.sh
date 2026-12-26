#!/usr/bin/env bash
# A shared CI runner can hit Maven Central's request limit during resolution.
# Preserve the Gradle status and logs. Never retry a compilation or test failure.
set -euo pipefail
log=$(mktemp)
trap 'rm -f "$log"' EXIT
for delay in 30 90 0; do
    if "$@" 2>&1 | tee "$log"; then
        exit 0
    else
        status=$?
    fi
    if [[ $delay == 0 ]] || ! grep -Eq 'Could not (GET|HEAD).*https://repo\.maven\.apache\.org/.*Received status code 429' "$log"; then
        exit "$status"
    fi
    echo "Maven Central HTTP 429. Retrying Gradle in $delay seconds." >&2
    sleep "$delay"
done
