# Shared transfer controller checks

Use an isolated application ID and a disposable pinned SSH account. Keep fixture
JSON, SSH keys and raw traces outside Git. Do not run these helpers against user
profiles: the instrumentation suite creates, uploads and discards QA queues.

## SSH A/B

1. Build `tunnel-core/examples/check_tunnel.rs` at baseline `e2dc706`, with the
   pinned toolchain and default ring backend. Copy the executable before rebuilding
   the candidate. Keep the same Cargo dev/release profile for both.
2. Install the same signed agent on the disposable Ubuntu user for both variants.
   Run `benchmarks/ssh-transport/echo-server.py --seconds 7200` under that user and
   save its first JSON line privately. Both endpoints listen on server loopback.
3. Prepare private JSON with `host`, `port`, `user`, `key_path` and confirmed
   `host_key_sha256`. Ensure port 1082 is free. Stop mobile tests/builds before
   measurement; the five pairs alternate their order to expose timing variation.
4. Run:

```sh
python3 benchmarks/transfer-controller/compare-ssh.py \
  --baseline /private/tmp/baseline-check-tunnel \
  --candidate /private/tmp/candidate-check-tunnel \
  --fixture /private/tmp/qa/server.json --endpoints /private/tmp/qa/echo.json \
  --pairs 5 --output /private/tmp/qa/ssh-results.json
```

This compares actual embedded SSH/SOCKS TCP/UDP, not crypto encoding loops. It
isolates transport regression from mobile background scheduling. It does not
exercise an active transfer-controller job at the same time: the live Drive tests
cover that controller separately. TCP server streams are paced, so the number is
scenario throughput rather than the SSH engine's maximum bandwidth. UDP p95 covers
all five seconds, including the tail after TCP completion.

For this run, the default VM sshd intermittently exceeded the existing four-second
agent channel-open deadline even with the baseline binary. Its cause was not
established. Final A/B uses a separate loopback-only sshd (same host key, sole QA
user, password authentication disabled, UsePAM=no), reached via a fixed admin
forward. Both binaries use that identical path. The default sshd was not changed.

## Process restart

Android: install the `.testbuild` app and instrumentation APK, provision the
existing `files/drive-qa/server.json` fixture/key, and reverse relay/control ports
32022/32023. `restart-android.py --adb <adb> --output <json>` stages the native
queue, launches the real MainActivity, waits for a ciphertext prefix, force-stops
and reopens the app, then runs the independent two-file SHA-256 verification.

On iOS, set private `DriveFixture.local.json` `download_restart` to `stage`; run
`DriveNetworkRecoveryTests/testStageDownloadForRestart`. Then invoke
`restart-ios.py --device <simulator> --bundle dev.secrettunnel.qacontroller.ios
--output <json>`. Change the fixture to `verify` and run
`testVerifyDownloadRestart`. The script's timing result is provisional until that
hash-verification XCTest passes. Remove the fixture, regenerate the project and
clean/rebuild before sharing an app bundle.

The native suites additionally check SSH drops during upload/download, explicit
pause, and the platform's system-suspension callback. Actual Doze or iOS granting
BGProcessing time requires a physical-device run.
