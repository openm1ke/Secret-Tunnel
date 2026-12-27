# SSH transport comparison

`matrix.py` compares the actual shared embedded SSH engine with the same TCP
and UDP workload, directly and through configured jump hosts. It changes only
the requested SSH queue size and optional TCP budget. The cipher is Auto,
the default benchmark receive window is 2 MiB, and UDP windows come from the input configuration.

The local bridge adds a pipelined propagation delay and a rate limit to the
physical entry byte stream. It never drops encrypted bytes. It is **not** an
IP packet-loss emulator or a replacement for real mobile testing. Real network
conditions beyond this bridge can still vary. The explicit bridge queue is
bounded at 64 KiB per direction, in addition to stream/OS buffers.

Defaults:

| Scenario | Added delay, each direction | Rate limit, each direction |
|---|---:|---:|
| unshaped | 0 | none |
| mobile | 50 ms | 5 Mbit/s |
| long | 150 ms | 2 Mbit/s |

Each measurement concurrently downloads two deterministic, hash-checked 2 MiB
TCP bodies and sends 160-byte UDP echoes at 50 packets/second for 12 seconds.
The report separates all received echoes from those received within 700 ms.
It records full-route heartbeats and both client/server mux diagnostics.
Quantiles over received responses do not include missing responses.
`voice_during_tcp` separately reports packets sent between TCP start and the
last completed body. This excludes both the warmup and the unloaded tail.
`--tcp-streams 16` splits the same total 4 MiB over sixteen 256 KiB downloads;
this exercises more concurrent flow windows without increasing total bytes.
`--tcp-budget-kib 64` negotiates the per-session budget with a QoS-capable
agent. The default `0` leaves the TCP budget disabled. `--voice-lead-seconds 3`
starts the UDP stream three seconds before the TCP downloads. Keep both flags
fixed across repeats and use a separate output directory per combination.

Queue order reverses between repeats, and adjacent pairs use the same route
and impairment. The reports are experiments, not a guarantee that a profile is
optimal on every network. Build activity should finish before measuring.

## Run

1. Build `cargo build --manifest-path tunnel-core/Cargo.toml --release --example check_route --locked`.
2. Start `echo-server.py --seconds 1800` as your SSH user on the destination.
   It binds only loopback, prints TCP/UDP ports and PID, creates no files or
   services, and exits at its deadline. Keep its SSH session open during the
   measurement and stop that helper afterwards. Do not kill unrelated agents.
3. Create an **untracked** JSON file from this shape, using the printed ports:

```json
{
  "server": {
    "name": "Exit", "host": "exit.example", "port": 2222,
    "user": "my-user", "key_path": "/private/path/device-key",
    "host_key_sha256": "SHA256:verified-exit-fingerprint"
  },
  "jumps": [{
    "name": "Entry", "host": "entry.example", "port": 2222,
    "user": "my-user", "key_path": "/private/path/entry-key",
    "host_key_sha256": "SHA256:verified-entry-fingerprint"
  }],
  "udp_receive_window": {"bytes": 262144, "slots": 192},
  "targets": {"host": "127.0.0.1", "tcp_port": 12345, "udp_port": 23456}
}
```

The proxy changes the entry address to loopback but retains its explicit SSH
fingerprint. Both server fingerprints must be independently verified.

4. Run, with no other listener on SOCKS 1082:

```sh
python benchmarks/ssh-transport/matrix.py \
  --probe tunnel-core/target/release/examples/check_route \
  --config artifacts/my-matrix.json --output artifacts/matrix --repeats 2
```

On Windows the probe path ends in `.exe`. Use `--routes chain` if the exit
cannot be reached directly. `--scenarios mobile,long`, `--duration 12`,
`--queues 32,8` and `--first-repeat 2` can select/resume a bounded series.
Output includes local configurations containing key **paths**, traces and JSON
metrics; keep it outside tracked source directories. Private key contents are
never read by the Python benchmark.

The benchmark closes the probe's stdin to request normal SSH shutdown; a hung
shutdown fails the run rather than silently leaving it successful.

The shared example uses ring. The production Windows GUI uses aws-lc, so a
separate GUI smoke test and Android per-app VPN test are still required.

## One versus two SSH connections on Linux

`session-load.py` starts the real embedded client and server agent on two
private network namespaces joined by a veth pair. Both SSH connections share
one `netem` qdisc per direction. The direct topology uses one SSH hop. The
chain adds an SSH forwarding hop on server loopback, with the impairment
applied to the outer client-to-entry TCP link. A disposable sshd and temporary
keys are created for each invocation. All payload endpoints bind to loopback.

Run in a disposable Linux VM with Python 3.9+, sshd,
`iproute2`, `ethtool`, `unshare`, and `nsenter`. Use Linux builds of the
client example and agent. The server needs its usual runtime directory
(`/run/sshd` on Ubuntu). The benchmark needs root for namespace and qdisc
setup. The output directory must be new.

```sh
cargo build --manifest-path tunnel-core/Cargo.toml --release --example check_route --locked
cargo build --manifest-path udp-agent/Cargo.toml --release --locked
cargo build --manifest-path tunnel-core/Cargo.toml --release --example core_ssh --locked
sudo env ST_CORE_SSH="$PWD/tunnel-core/target/release/examples/core_ssh" unshare --net -- python3 benchmarks/ssh-transport/session-load.py \
  --probe tunnel-core/target/release/examples/check_route \
  --agent udp-agent/target/release/secret-tunnel-agent \
  --output /tmp/secret-tunnel-ssh-load \
  --scenarios lossy --routes chain --loads idle download upload udp udp-shared \
  --bulk-udp-pps 600 --repeats 2
```

The `lossy` profile adds 50 ms one way, 10 ms of jitter, 0.3% random packet
loss and a 5 Mbit/s limit per direction. `clean` removes jitter and loss.
`narrow` uses 100 ms one way, 20 ms of jitter, 0.3% loss and 2 Mbit/s.
The voice model is 160-byte UDP echoes at 50 packets/s. The benchmark counts
missing echoes and echoes above the deadline (200 ms RTT, 350 ms for
`narrow`) in addition to quantiles over received packets. For TCP it includes
only packets sent before the last transfer completes. Four downloads or
uploads verify their payloads by SHA-256. `udp` offers a separate 1200-byte
echo workload at the specified packet rate. `udp-shared` deliberately puts both
UDP streams on the second SSH connection. At 600 packets/s, the offered UDP
payload alone is 5.76 Mbit/s in each direction if all packets are echoed.

The output records mux queue peaks, Linux TCP counters, and sampled qdisc
backlog. Netem's backlog includes packets waiting for the configured
propagation delay. The test measures transport under controlled load. Actual
voice codec behavior, mobile radio and Android VPN routing require device tests.

## Agent DNS isolation

On Linux or WSL, run the production agent locally without SSH:

```sh
python3 benchmarks/ssh-transport/agent-dns-isolation.py \
  udp-agent/target/x86_64-unknown-linux-musl/release/secret-tunnel-agent
```

The command needs `unshare`, `ip`, `mount` and working user namespaces. It
starts loopback-only DNS and UDP echo in private network and mount namespaces.
It supplies the resolver configuration only inside that namespace. The fixture
sends IP-addressed packets in two associations while one waits on a deliberately
slow domain lookup. It also checks whether a delayed positive DNS answer leads
to UDP egress after the agent processed `Abort`. The JSON is a measurement and
reports the observed behavior, including `udp_sent_after_abort`.

### Paired UDP priority test

Use the release build of check_route on macOS or Windows and an isolated SSH fixture as above. The default experiment uses one SSH connection. With `--dual`, the same Rust client opens the existing priority transport and sends voice through its loopback UDP listener. Use a 64 KiB budget in both runs. Two sockets share the same directional rate limit. The bridge keeps separate per-socket buffers and does not model packet loss. Results are not directly comparable to earlier versions of this shaper.

Use a new private output directory and keep it outside version control. The example runs four exploratory pairs with reversed order. Do not mix builds, target hosts, durations or other workloads in this directory.

```bash
set -e
umask 077
out=$(mktemp -d)
for n in 0 1 2 3; do
  modes=(single dual)
  if (( n % 2 )); then modes=(dual single); fi
  for mode in "${modes[@]}"; do
    flags=()
    if [[ $mode == dual ]]; then flags=(--dual); fi
    python3 benchmarks/ssh-transport/matrix.py --config "$config" --probe "$probe" \
      --routes direct --scenarios mobile --queues 32 --tcp-budget-kib 64 --duration 10 \
      --tcp-streams 2 --repeats 1 --socks-port 31948 --first-repeat "$n" \
      --output "$out" "${flags[@]}"
  done
done
python3 benchmarks/ssh-transport/paired.py "$out"
```

The report uses median pairwise relative changes (dual over single) and a percentile bootstrap over pairs. Keep failed attempts. A missing pair, recorded failure, missing priority traffic or inconsistent workload invalidates the comparison. Inspect loss and loaded packet counts separately. The results are exploratory until replicated on independent links with resource measurements.

### TCP budget and UDP work per datagram

To match the current Core receive window, pass `--window-mib 4`. The historical matrix defaults to 2 MiB. For a budget-only comparison use a fresh directory, a single SSH connection and the same route, queue, duration, workload and shaper. Alternate `--tcp-budget-kib 96` and `--tcp-budget-kib 64` within each pair, reversing order on odd repetitions. Use the same `--first-repeat` within a pair and `--repeats 1` per command. With a 4 MiB window the result filenames include both the window and budget. Run `python3 benchmarks/ssh-transport/paired.py "$out" --budgets`. It verifies the recorded runtime tuning and reports changes from 96 to 64 KiB.

For isolated encoder timing, build the same `stream-mux/examples/udp_encode.rs` with each version of the library, including the baseline. Use `cargo build --manifest-path stream-mux/Cargo.toml --release --example udp_encode --locked` and save separate executables. Run them sequentially in ABBA BAAB order. Each JSONL row times 100,000 calls after warm-up. Measure the median time per call within each process and then the median across processes. This excludes encryption and network I/O.

For full UDP forwarding compare two already running pinned check_route builds, each bound to its own numeric loopback SOCKS port. Use the guest UDP port reported by the corresponding loopback-only echo-server.py. For a client-only comparison both clients can use the same exit and echo port. Use isolated guests for burst loads.

```sh
python3 benchmarks/ssh-transport/udp_burst.py --base "$socks_a" "$echo_a" \
  --candidate "$socks_b" "$echo_b" --out "$out/burst.jsonl"
python3 benchmarks/ssh-transport/udp_report.py "$out/burst.jsonl"
```

Ten paired runs alternate order at each packet size. Each new association receives one warm-up group and 100 measured groups of 32 packets. Timings cover complete groups and include Python, sockets and both ends of SSH. Partial, duplicate and invalid groups invalidate the series. Use a new output file for every attempt. Keep the report outside the input directory.

### Two live exits on a shared clock

Use two pinned `check_route` processes, each with a separate numeric loopback SOCKS port. Set `seconds` to at least 60 and leave both running for the whole measurement. Set `jumps` to the verified entry list in order. On macOS, `bind_physical_interface: true` in the probe JSON requests the same first-hop binding as the desktop setting. The default is false. READY records the request and jump count. Verify the actual SSH peer independently on the exit and entry. A second VPN can otherwise put both comparisons on the same path.

Start a bounded `echo-server.py --seconds 90` on each authorized exit using the pinned Rust SSH helper. Use the printed TCP and UDP ports of each corresponding exit. The loopback destinations below are reached through SSH. A host egress policy can disallow this test. Preserve that policy and record the refusal.

```sh
umask 077
python3 benchmarks/ssh-transport/synchronized.py \
  --left "$left_socks" "$left_tcp" "$left_udp" \
  --right "$right_socks" "$right_tcp" "$right_udp" \
  --pps 50 --out "$out/pair.jsonl"
```

The two 34-second UDP streams start together. Eight stages load both, left, right, both, right, left, both and both exits. Each load verifies two 512 KiB bodies. Rates use the interval from the earliest start to the last completion. The loaded p95 includes responses to packets sent during that interval. The outside p95 can include load on the other route. Loss is reported separately. Use fresh SSH sessions for `--pps 8` so the earlier call detection hold cannot carry over. Save the check_route traces privately. Do not mix an unfinished run into successful pairs.

### Paired congestion control and idle restart

Use the [FR experiment](../../docs/benchmarks/fr-bbr-2026-12-27/README.md) to replay the recorded comparisons without credentials or network access.

```sh
lab=docs/benchmarks/fr-bbr-2026-12-27
python3 benchmarks/ssh-transport/congestion.py --archive "$lab/raw.zip" | cmp - "$lab/summary.json"
python3 -m unittest discover -s benchmarks/ssh-transport
```

For a new load window use the pinned two-hop route and a bounded loopback responder on the exit as above. With a fresh interactive `check_route` session, record READY and the agent identity before the following command and the endpoint samples afterwards. Use unique output files for every attempt. This command only sends the workload. It has no server administration or key management functions.

```sh
python3 benchmarks/ssh-transport/congestion.py --measure restart \
  --ports "$socks" "$echo_tcp" "$echo_udp" > "$out/restart-$attempt.jsonl"
```

- `mac1` runs one 50 pps stream alongside two bursts of 2 × 512 KiB. `bulk` runs one 8 pps stream with 4 × 1 MiB. Compare CUBIC and BBR only on independent, verified sockets of the same isolated listener. Record TCP_CONGESTION and TCP_INFO from each accepted socket with a unique id at open, during transfer and at close. The default congestion control on the machine is insufficient evidence.
- `variant` and `restart` each run three offset 8 pps streams and two bursts of 4 × 1 MiB, 3.15 seconds apart. Use ABBA order with a new session at each step. Use 21c2f94 for the control agent and the client. Build the candidate agent from this branch after running the mux tests. Compare against an agent with the same build flags and check the executable of each process. Use `path` for six windows on the installed agent.
- For Android QA, install a fresh protectionlab APK, its instrumentation APK and the selected traffic probe. Place a private `lab-chain.json` containing objects `entry` and `exit` (each with host, numeric port, user and independently trusted fingerprint) and disposable `entry-test.key`, `exit-test.key` under the QA app's files directory. Run `ContinuousLeakFixtureTest#importPinnedLabChain` with `physicalLeakFixture=true`. Confirm the protected probe UID and VPN owner before traffic, the actual exit and DNS during the run, and the original VPN after cleanup. Never use working private keys or a direct fallback. A physical run needs separate authorization for changing VPN ownership.

For a two-burst test on Android, use the protected probe UID after verifying VPN ownership. Launch the selected probe with `--ez after_idle true`. It checks VPN capture, makes four parallel HTTPS downloads of 1 MiB, idles for two seconds and repeats the four downloads. Each window has separate UDP DNS counters and RTT percentiles. Collect `files/result.json` from the test UID and replace the observed address with an equality check against the pinned exit before archiving. Check both window results, the exit, UID capture and process continuity. The top-level connectivity flag alone is insufficient.

For a separate outage trial, the optional `dns_resolver` in the QA chain manifest selects the authorized DNS witness. Use disposable profiles and independent control and selected UIDs. Keep the control running before and after the entire selected interval. Verify the source of each token on the witness, including packets from timed-out attempts. Repeat with a normal resolver before benchmarking performance. See the [realme evidence](../../docs/benchmarks/realme-agent-2026-12-27/README.md).

### Locate stalls after idle on a physical Android route

Use the [paired Android logs and diagnostic fixture](../../docs/benchmarks/realme-idle-2026-12-27/README.md) to compare a CDN with an in-memory source on the same SSH path. The selected probe accepts `--ez after_idle true --ez paired_fixture true` only with VPN capture. It requests two additional windows of 4 × 1 MiB from the isolated agent. No listener or extra port is required on a host. Never run this mode against a production binary. The ordinary `after_idle` flag still uses only HTTPS. Individual DNS samples include send time and elapsed RTT, with null RTT for a missing or invalid reply.

On each hop, identify the exact TCP connection by both ports and peer address. Verify its byte delta covers the application payload. Sample TCP counters concurrently and estimate clock offsets with several midpoint exchanges before loading the connection. Preserve failed attempts. Compare both the duration and location of delays against the agent's restart and resize events. A cumulative retransmission count alone cannot identify the cause of an individual DNS timeout.
