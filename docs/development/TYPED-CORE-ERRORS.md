# Typed Drive/SSH failures

Stage 2 of CORE-NATIVE-ROADMAP.md; no version, wire or journal migration.

`drive/error.rs` owns stable error codes, safe messages and retry decisions.
File protocol rejections, OS I/O kinds, Drive-key envelope validation and the SSH
route/channel boundary preserve structural causes. JNI/C carry the same codes;
the shared response fixtures cover every code in Kotlin and Swift.

The recovery controller retries transient network/timeout/SSH availability errors
with the existing bounded backoff. Key mismatch, rejected host trust, explicit SSH
public-key refusal, quota, integrity, local permission and other definitive failures
pause the current generation immediately. It retains the intent and encrypted
partial data for manual resume. Cancellation and OS suspension retain their
existing distinct policies. No retry decision uses a translated error message.

Route setup records an explicit failed key load or public-key refusal; a host-key
rejection flag is carried through all hops. Other handshake errors remain
`ssh_unavailable` rather than guessing authentication failures from strings.
Existing desktop string-returning entry points remain wrappers. Buffered command
execution keeps its previous overall timeout budget; streaming commands retain
their route and channel deadlines. SSH transport/crypto settings are unchanged.

Legacy layout validation and some bootstrap messages can still fall back to
`operation_failed`, with the existing bounded retries. This is explicit unknown
classification, not a claim that every low-level error has already been typed.
A failed authenticated unwrap cannot prove whether the key or ciphertext changed;
`key_mismatch` means that this key cannot authenticate that envelope.

Tests: cause mappings without secret echo, permanent failure single-attempt policy,
transient bounded retry, unchanged queue journal and opt-in real pinned SSH errors.
Run `ST_TYPED_DRIVE_FIXTURE=<private loopback JSON> cargo test --manifest-path
 tunnel-core/Cargo.toml --test drive_error_causes --locked -- --ignored` only on a
disposable account. Mobile fixtures exercise the same failures across real JNI/C.
