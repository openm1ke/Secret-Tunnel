//! Run with an isolated HOME, disposable loopback account and matching known_hosts.
use base64::{engine::general_purpose::STANDARD, Engine};
use secret_tunnel_core::{
    embedded_ssh::{EmbeddedJump, EmbeddedOptions, EmbeddedServer},
    server_monitor,
    ssh_terminal::{self, Action, Size},
};
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant},
};
fn value(frame: ssh_terminal::Frame) -> Value {
    serde_json::to_value(frame).unwrap()
}
fn wait(id: &str, expected: &str) -> String {
    let end = Instant::now() + Duration::from_secs(30);
    let mut output = vec![];
    let mut ack = 0;
    loop {
        let f = value(ssh_terminal::action(Action::Poll { id: id.into(), ack }).unwrap());
        output.extend(STANDARD.decode(f["data"].as_str().unwrap()).unwrap());
        ack = f["next"].as_u64().unwrap();
        if f["phase"] == expected {
            return String::from_utf8_lossy(&output).into_owned();
        }
        assert!(f["phase"] != "failed" || expected == "failed", "{f}");
        assert!(Instant::now() < end, "{f}");
        sleep(Duration::from_millis(20));
    }
}
#[test]
#[ignore = "Requires a disposable SSH fixture and isolated HOME"]
fn terminal_and_monitor_accept_existing_known_hosts_direct_and_jump_but_reject_changed_keys() {
    let config: Value =
        serde_json::from_slice(&fs::read(std::env::var("ST_DESKTOP_TOOLS_QA").unwrap()).unwrap())
            .unwrap();
    assert_eq!(config["host"], "127.0.0.1");
    assert!(config["user"].as_str().unwrap().starts_with("stterminalqa"));
    let home = PathBuf::from(config["qa_home"].as_str().unwrap());
    assert_eq!(std::env::home_dir().unwrap(), home);
    let server = EmbeddedServer {
        name: "Ubuntu QA".into(),
        host: "127.0.0.1".into(),
        port: config["port"].as_u64().unwrap() as u16,
        user: config["user"].as_str().unwrap().into(),
        key_path: config["key_path"].as_str().unwrap().into(),
        strict_host_key_checking: "accept-new".into(),
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for (n, (target, options)) in [
        (
            server.clone(),
            EmbeddedOptions {
                bind_physical_interface: true,
                ..Default::default()
            },
        ),
        {
            let mut target = server.clone();
            target.port = 22;
            (
                target,
                EmbeddedOptions {
                    host_key_sha256: Some(String::new()),
                    bind_physical_interface: true,
                    jumps: vec![EmbeddedJump {
                        server: server.clone(),
                        host_key_sha256: None,
                    }],
                    ..Default::default()
                },
            )
        },
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("{:032x}", std::process::id() as u128 * 256 + n as u128);
        assert!(
            ssh_terminal::start(
                id.clone(),
                target.clone(),
                options.clone(),
                Size { cols: 93, rows: 29 }
            )
            .is_err(),
            "Mobile route unexpectedly accepted a missing pin"
        );
        ssh_terminal::start_desktop(
            id.clone(),
            target.clone(),
            options.clone(),
            Size { cols: 93, rows: 29 },
        )
        .unwrap();
        wait(&id, "ready");
        ssh_terminal::action(Action::Input {
            id: id.clone(),
            data: STANDARD.encode(b"stty -echo; printf 'KNOWN_%s\\n' HOSTS; stty size; exit 0\r"),
        })
        .unwrap();
        let output = wait(&id, "closed");
        assert!(output.contains("KNOWN_HOSTS"), "{output}");
        assert!(output.contains("29 93"), "{output}");
        ssh_terminal::close(&id);
        let snapshot = runtime
            .block_on(server_monitor::inspect_desktop(target, options, false))
            .unwrap();
        assert!(snapshot.memory_total.unwrap() > 0);
        println!(
            "PASS: terminal PTY and monitor with {} jumps and no profile pin",
            n
        );
    }
    let path = home.join(".ssh/known_hosts");
    let original = fs::read(&path).unwrap();
    fs::write(&path, config["wrong_known_hosts"].as_str().unwrap()).unwrap();
    let id = format!("{:032x}", std::process::id() as u128 * 256 + 90);
    ssh_terminal::start_desktop(
        id.clone(),
        server.clone(),
        EmbeddedOptions::default(),
        Size { cols: 80, rows: 24 },
    )
    .unwrap();
    wait(&id, "failed");
    ssh_terminal::close(&id);
    assert!(runtime
        .block_on(server_monitor::inspect_desktop(
            server.clone(),
            EmbeddedOptions::default(),
            false
        ))
        .is_err());
    fs::remove_file(&path).unwrap();
    let missing = ssh_terminal::start_desktop(
        id,
        server,
        EmbeddedOptions::default(),
        Size { cols: 80, rows: 24 },
    )
    .unwrap_err();
    assert!(missing.contains("Не подтверждён ключ"));
    assert!(!path.exists(), "unknown host was silently learned");
    fs::write(path, original).unwrap();
    println!("PASS: changed host key rejected by terminal/monitor; unknown host not learned");
}
