# Server management v1

The mobile worker calls NativeBridge.serverApi or st_ios_server_api with three
separate strings. Only the trusted host supplies the endpoint JSON and local
archive path. The middle argument is a request with version 1 and action.
Use ServerApi.kt or ServerApi.swift. The desktop uses the same Rust jobs with
saved routes and its existing known_hosts policy. Mobile requires pins on all
hops. None of the management commands accepts a shell command or download URL.

| action.op | Fields | Result |
| --- | --- | --- |
| inspect | id, include_updates | MonitorSnapshot with services, counters, disks and update cache |
| cancel | id | cancelled indicates signal delivery to an in-flight read |
| check | optional id | CoreAgentReport with optional installed version |
| download | version | CoreAgentDownload with exact archive name and size ceiling |
| install | version | CoreAgentReport after verification and remote confirmation |
| diagnostics | none | CoreDiagnostics for the process owning the engine |

Read ids are 32 hexadecimal characters from a fresh UUID. Duplicate active ids
are rejected. Dropping the operation releases the registration and monitor slot.
The limit is two concurrent collectors, eight registered reads, 4 KiB command,
1 MiB endpoint, 32 KiB monitor response, 64 KiB SSH command output. Cancellation
is best effort after admission. The UI also ignores obsolete completions. A
cancel acknowledgement does not certify remote process termination.

Responses have version, status (ok/error) and value. Failures contain code and
message in value and an optional top-level stage. The signed release download
uses each host's existing proxy and TLS adapter. Abort downloads there. Rust
checks mobile archive evidence again, desktop reads its verified asset with a
fresh digest check. Agent jobs report check/install, confirm and complete through
a Rust callback. Native callers receive a final report or the failed stage.
There is no second push stream for installation. Never abort a remote install
mid-replacement or retry it blindly after a lost response. Read the version first.

Diagnostics events carry the projection of the same session revision as their
parent snapshot. Source.measured updates Android counters and probe results
together. Desktops sample the current runtime by generation at tunnel_status.
Probe timestamps are part of the evidence. Unsupported and unverified probes
are unknown. Negotiated DNS and proxy probes do not establish OS capture or
fail-closed enforcement. Existing OS-specific status remains authoritative;
the common projection defaults to unknown without matching evidence.

## Offline and disposable checks

Use the core-api and monitor entries in scripts/dev-map.json. For optional live
tests, ST_MONITOR_QA points to a dedicated pinned loopback account with a name
starting with stmonitorqa. Run the monitor_reads test alone before installing
an agent. The separate ignored signed_agent_install_and_readback test modifies
only a disposable stmonitorqa_core account. Pass ST_QA_INSTALL_AGENT pointing
to a signed archive with the two evidence sidecars and ST_QA_AGENT_VERSION.
Never set these to an existing personal or production profile.
