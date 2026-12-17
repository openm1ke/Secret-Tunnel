# Shared tunnel/DNS contract

Stage 3 of CORE-NATIVE-ROADMAP.md. Versioned commands and canonical lifecycle
snapshots belong to `tunnel-core/src/session_api.rs`. Android/iOS supply a Backend
for socket protection, key access, native lifetimes and their existing budgets.
Their production start/stop/status/agent-check wrappers now use that dispatcher.
The old JNI/C symbols remain compatibility entry points.

Commands: start, stop, snapshot, check_agent, validate_dns. Start/check use the
same typed config and hop validation. Local DNS validation does not make a network
probe; check_agent performs the existing real SSH/agent preflight, including its
DoT query when configured. Internal native startup errors that still arrive as
strings remain explicit operation_failed, not guessed typed authentication causes.

Canonical state: stopped, stopping, connecting, reconnecting, connected, failed;
revision and generation are process-scoped. Old startup results and worker exits
cannot resurrect an older session. Stopping is separate from completed cleanup.
The worker publishes terminal state before runtime shutdown can wait for tasks;
an unwind guard also notifies on unexpected exit.

Configured DNS and negotiated active DNS are separate. Active policy disappears
when the session fails/stops. It attests to the SSH session's configuration, not
a physical packet capture, OS DNS enforcement, or an independently measured DoT
connection. OS interception and privacy probe results remain in their native owners.

Notifications hold one latest full snapshot. Slow consumers do not queue packets
or block producers. Idle listeners wait on a Condvar, no timer. JNI/C admission is
bounded to 16 subscriptions; unsubscribe wakes and joins the callback worker before
releasing its GlobalRef/C context. Callbacks must only copy/enqueue, and must not
unsubscribe themselves. Kotlin/Swift each keep a single pending UI value and discard
queued delivery after close. Intermediate revisions/phases may be coalesced.

The Android screen consumes lifecycle events; native traffic statistics keep their
existing sampling cadence. The iOS provider subscribes to lifecycle events and
retains its native diagnostic/IPC cadence. Advanced diagnostics retain a legacy
projection, while basic phase/counters/DNS have the shared typed model. This is not
a conversion of every diagnostic field or a rewrite of platform reconnect policy.

Shared fixtures cover phase/DNS decoding on Rust/Kotlin/Swift. Local SSH tests cover
real SOCKS readiness, agent checks, worker-exit events and reconnect on Android,
and C start/DNS/stop events on iOS Simulator. These do not prove VPN enforcement,
Doze or Network Extension operation on a physical device.
