# Secret Tunnel — coding agents

For installing/configuring the app, use [docs/SETUP-FOR-AI.md](docs/SETUP-FOR-AI.md).
For development, start with the local map instead of reading whole large files:

```sh
python3 scripts/dev.py investigate "TCP upload latency"  # topic or symptom, --full for history
python3 scripts/dev.py areas
python3 scripts/dev.py context dns
python3 scripts/codegraph.py query "DnsPolicy stream-mux"
python3 scripts/dev.py symbols diagnose_server --path tunnel-core/
python3 scripts/dev.py read tunnel-core/src/embedded_ssh.rs --symbol diagnose_server_with_options
python3 scripts/dev.py checks --changed
```

Windows: `py -3 scripts/dev.py …`. Python 3.11+, Git; no navigation dependencies
or network access. The map resolves current lines from working-tree source.
Read the nearest directory `AGENTS.md` listed in `context` before editing.
Start with investigate or context. Finish with checks --changed and dev.py check.
These commands refresh Graphify offline by content hash when available.
Use dev.py experiments before repeating a measurement. For REVIEW warnings,
verify flow and evidence in scripts/dev-topics.json before accepting the new
fingerprint from dev.py review. See docs/development/NAVIGATION.md.
Use its AST relationships for navigation, Serena/LSP for exact references.
For Rust choose the relevant project skill/section via
[the Rust workflow](docs/development/RUST-WORKFLOW.md); avoid loading both handbooks.
Use `rg` for references and for symbols the lexical index cannot recognize.
A source window is not necessarily a complete function: follow its continuation
when needed. Do not treat this map as a compiler call graph.

## Shared boundaries

- `src/`: React UI → hooks → Tauri IPC in `src-tauri/src/lib.rs`.
- `tunnel-core` owns shared SSH/SOCKS/DNS/Drive sources. Desktop, Android and iOS
  consume the library. Do not include core Rust files with #[path] in adapters;
  run `python3 scripts/check-core-boundary.py`. Check the `ssh` feature map.
  For mobile wire models, generated bindings and the isolated source SDK, use
  `context core-api`; run `scripts/generate-core-bindings.py --check` after Rust DTO changes.
- `stream-mux` is the STMUX003 wire/flow/QoS contract shared by client and agent.
- `file-core` owns file crypto/protocol/store; adapters must preserve host trust
  and the identity used to decrypt existing Drive data.
- OS interception is separate from SSH/SOCKS success. Mocked IPC and a working
  SOCKS probe do not prove fail-closed, DNS capture or network/sleep recovery.

## Working rules

1. Inspect `git status`; preserve unrelated work. Find the feature's entry point,
   then read only relevant methods and their callers. Broaden when evidence needs it.
2. Use `checks --changed` (or `--base origin/main`) for a verification **plan**.
   It never executes checks. Unknown paths need manual coverage review; don't
   interpret an empty/limited plan as a pass. Native/live QA remains separate.
3. Run checks appropriate to the change; repeat only after new edits/failures.
   Existing complete check/build commands and platform pitfalls are in
   [WORKFLOW.md](docs/development/WORKFLOW.md). Read it only as needed.
4. After moving/renaming an indexed entry point, update `scripts/dev-map.json`.
   Run `python3 scripts/dev.py check`; do not commit a giant generated symbol list.
5. Never commit private keys, tokens, real server addresses, local configurations
   or QA credentials. Use documentation IPs in public examples/screenshots.
6. UI copy is Russian with English localization. Keep labels consistent across
   clients, site guide/knowledge and setup instructions. Regenerate help with
   `python3 scripts/build-help.py`; retake guide images when their pictured UI changes.
7. New persisted fields need backward-compatible defaults (`#[serde(default)]`).
   Long Tauri work must use async commands/workers, not synchronous UI-thread commands.
8. App and agent share one version. Change only with `scripts/set-version.py`;
   add CHANGELOG/release notes for releases. A tag `vX.Y.Z` triggers publication.
   Commit/push is not permission to tag, publish, deploy or change live servers.
   Production updates require independently signed sums; never promote candidate
   signatures. Follow the user's explicit release/deployment scope.

Rust is pinned by `rust-toolchain.toml`; Node 22. Start with `npm ci` for a fresh
UI checkout. Keep dependency/toolchain pins consistent across platforms.
