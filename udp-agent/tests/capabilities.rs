use secret_tunnel_mux::agent;
use std::{process::Stdio, time::Duration};

// Includes OS launch/code validation under hosted-runner load, not a protocol deadline.
const PROCESS_EXIT_TIMEOUT: Duration = Duration::from_secs(15);

#[tokio::test]
async fn capabilities_exit_without_stdin_eof_and_match_the_shared_contract() {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_secret-tunnel-agent"))
        .arg("--capabilities")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let _open_stdin = child.stdin.take();
    let output = tokio::time::timeout(PROCESS_EXIT_TIMEOUT, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let caps = agent::parse(Some(0), &output.stdout, &output.stderr).unwrap();
    assert_eq!(caps.protocols, vec![3]);
    assert!(caps.diagnostics);
    assert!(caps.flow_control);
    assert!(caps.udp_config);
    assert!(caps.domain_dns);
    assert!(caps.dns_tls);
    assert_eq!(caps.agent_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(caps.arch, std::env::consts::ARCH);
    assert!(caps.max_flows >= 32);
}

#[tokio::test]
async fn udp_configuration_times_out_while_stdin_is_open() {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_secret-tunnel-agent"))
        .arg("--stdio-v3-udp-config")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let _open_stdin = child.stdin.take();
    let output = tokio::time::timeout(PROCESS_EXIT_TIMEOUT, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("UDP configuration timed out"));
}
#[tokio::test]
async fn invalid_v3_arguments_fail_without_opening_the_protocol() {
    for args in [
        vec!["--stdio-v3", "unexpected"],
        vec!["--multiplex"],
        vec!["--capabilities","--syslog-diagnostics"],
        vec!["--version","--elastic-tcp","--syslog-diagnostics"],
        vec!["--stdio-v3","--dns-config","--dns-config"],
        vec!["--capabilities","--dns-config"],
        vec![],
    ] {
        let output = tokio::time::timeout(
            PROCESS_EXIT_TIMEOUT,
            tokio::process::Command::new(env!("CARGO_BIN_EXE_secret-tunnel-agent"))
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Usage: secret-tunnel-agent"));
    }
}
