//! Real Rust SSH signatures, encrypted profile transfer and the actual agent.
//! Only the SSH daemon's authorized_keys options are simulated here.
#![cfg(unix)]
use russh::keys::ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey};
use russh::{
    server::{self, Msg, Session},
    Channel, ChannelId,
};
use secret_tunnel_core::{
    embedded_ssh::{devices, EmbeddedJump, EmbeddedOptions, EmbeddedServer},
    profile_exchange,
};
use secret_tunnel_mux::agent::{self, devices::MANAGE};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Handler {
    home: PathBuf,
    role: Vec<String>,
    channel: Option<Channel<Msg>>,
    target: u16,
}
impl server::Handler for Handler {
    type Error = russh::Error;
    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth, Self::Error> {
        let public = key.public_key.to_openssh().unwrap();
        let data = fs::read_to_string(self.home.join(".ssh/authorized_keys")).unwrap();
        for row in data.lines().filter(|_| user == "fixture") {
            if row == public {
                self.role = vec!["--devices-v1".into()];
            } else if row.starts_with("restrict,")
                && row.contains(&format!("\" {public} st-device-v1:"))
            {
                let forced = row
                    .split_once(" --device-v1 ")
                    .unwrap()
                    .1
                    .split('"')
                    .next()
                    .unwrap();
                self.role = vec!["--device-v1".into()];
                self.role
                    .extend(forced.split_ascii_whitespace().map(str::to_owned));
            } else {
                continue;
            }
            return Ok(server::Auth::Accept);
        }
        Ok(server::Auth::reject())
    }
    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        self.channel = Some(channel);
        Ok(())
    }
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.role.len() != 1 || host != "exit.invalid" || port != u32::from(self.target) {
            return Ok(());
        }
        let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", self.target)).await?;
        reply.accept().await;
        let mut stream = channel.into_stream();
        tokio::spawn(async move {
            let _ = tokio::io::copy_bidirectional(&mut stream, &mut socket).await;
        });
        Ok(())
    }
    async fn exec_request(
        &mut self,
        id: ChannelId,
        command: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let command = std::str::from_utf8(command).unwrap();
        if self.role.is_empty() || (self.role.len() == 1 && command != MANAGE) {
            session.channel_failure(id)?;
            return Ok(());
        }
        let mut process = agent_process(&self.home);
        process
            .args(&self.role)
            .env("SSH_ORIGINAL_COMMAND", command);
        let mut stream = self.channel.take().unwrap().into_stream();
        session.channel_success(id)?;
        let handle = session.handle();
        tokio::spawn(async move {
            let mut input = Vec::new();
            stream.read_to_end(&mut input).await.unwrap();
            let out = tokio::task::spawn_blocking(move || {
                let mut child = process.spawn().unwrap();
                child.stdin.take().unwrap().write_all(&input).unwrap();
                child.wait_with_output().unwrap()
            })
            .await
            .unwrap();
            stream.write_all(&out.stdout).await.unwrap();
            handle
                .exit_status_request(id, out.status.code().unwrap() as u32)
                .await
                .unwrap();
            let _ = handle.eof(id).await;
            let _ = handle.close(id).await;
        });
        Ok(())
    }
}
fn agent_process(home: &std::path::Path) -> Command {
    let mut command = Command::new(
        std::env::var_os("ST_DEVICE_TEST_AGENT")
            .expect("build the agent and pass its absolute path"),
    );
    command
        .env_clear()
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}
fn fresh() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()
}

#[test]
#[ignore = "uses the agent executable in ST_DEVICE_TEST_AGENT"]
fn pair_approve_use_and_revoke() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    fs::create_dir(home.join(".ssh")).unwrap();
    let keys = home.join(".ssh/authorized_keys");
    let owner = fresh();
    let initial = format!("{}\n", owner.public_key().to_openssh().unwrap());
    fs::write(&keys, &initial).unwrap();
    fs::write(
        home.join("owner"),
        owner.to_openssh(LineEnding::LF).unwrap().as_bytes(),
    )
    .unwrap();
    let listener = rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let server = EmbeddedServer {
        name: "Demo".into(),
        host: "127.0.0.1".into(),
        port: listener.local_addr().unwrap().port(),
        user: "fixture".into(),
        key_path: home.join("owner").display().to_string(),
        strict_host_key_checking: "yes".into(),
    };
    let host = fresh();
    let pin = host.public_key().fingerprint(HashAlg::Sha256).to_string();
    let cfg = Arc::new(server::Config {
        keys: vec![host],
        auth_rejection_time: Duration::ZERO,
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Default::default()
    });
    let root = home.clone();
    rt.spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            socket.set_nodelay(true).unwrap();
            let handler = Handler {
                home: root.clone(),
                role: vec![],
                channel: None,
                target: listener.local_addr().unwrap().port(),
            };
            let cfg = cfg.clone();
            tokio::spawn(async move {
                if let Ok(session) = server::run_stream(cfg, socket, handler).await {
                    let _ = session.await;
                }
            });
        }
    });
    let send = |profile: &EmbeddedServer, request: Value| {
        devices::manage(
            profile.clone(),
            EmbeddedOptions {
                host_key_sha256: Some(pin.clone()),
                ..Default::default()
            },
            &request.to_string(),
        )
    };
    let list = json!({"op":"list"});
    let invite = json!({"op":"invite","access":{"name":"Телефон","tunnel":true,"files":false}});
    // Never package a relay key or silently invite via a direct connection.
    for relay_pin in [None, Some(pin.clone())] {
        let options = EmbeddedOptions {
            host_key_sha256: Some(pin.clone()),
            jumps: vec![EmbeddedJump {
                server: server.clone(),
                host_key_sha256: relay_pin.clone(),
            }],
            ..Default::default()
        };
        let rejected = |op: &Value| {
            assert!(
                devices::manage(server.clone(), options.clone(), &op.to_string())
                    .unwrap_err()
                    .contains("прямой профиль")
            );
        };
        rejected(&invite);
        if relay_pin.is_none() {
            rejected(&list);
        }
    }
    let wrong = fresh()
        .public_key()
        .fingerprint(HashAlg::Sha256)
        .to_string();
    assert!(devices::manage(
        server.clone(),
        EmbeddedOptions {
            host_key_sha256: Some(wrong),
            ..Default::default()
        },
        &invite.to_string()
    )
    .is_err());
    assert_eq!(fs::read_to_string(&keys).unwrap(), initial);
    let issued = send(&server, invite.clone()).unwrap();
    let id = issued["device"]["id"].as_str().unwrap();
    let link = issued["link"].as_str().unwrap();
    let code = issued["code"].as_str().unwrap();
    assert!(issued["qr_svg"].is_string());
    assert!(profile_exchange::open(link, "invalid", false).is_err());
    assert!(profile_exchange::open(&link.replace("//pair", "//import"), code, false).is_err());
    let preview: Value =
        serde_json::from_str(&profile_exchange::open(link, code, true).unwrap()).unwrap();
    assert_eq!(preview["invitation"], json!({"tunnel":true,"files":false}));
    assert!(preview["servers"][0].get("private_key").is_none());
    assert!(send(&server, list.clone()).unwrap()["devices"][0]["expires"].is_number());
    let doc: Value =
        serde_json::from_str(&profile_exchange::open(link, code, false).unwrap()).unwrap();
    assert!(profile_exchange::open(link, code, false).is_err());
    let key = doc["servers"][0]["private_key"].as_str().unwrap();
    assert_ne!(
        PrivateKey::from_openssh(key).unwrap().public_key(),
        owner.public_key()
    );
    fs::write(home.join("guest"), key).unwrap();
    let guest = EmbeddedServer {
        key_path: home.join("guest").display().to_string(),
        ..server.clone()
    };
    let granted = send(&guest, list.clone()).unwrap();
    assert_eq!(granted["owner"], false);
    assert_eq!(granted["devices"][0]["id"], id);
    assert!(send(&guest, invite).is_err());
    let revoke = json!({"op":"revoke","id":id,"pending":false});
    assert!(send(&guest, revoke.clone()).is_err());
    assert!(send(&server, json!({"op":"revoke","id":id,"pending":true})).is_err());
    let folder = home.join(".config/secret-tunnel");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("file-store.json"),
        br#"{"bytes":1048576,"objects":5}"#,
    )
    .unwrap();
    let drive = r#""$HOME/.local/bin/secret-tunnel-agent" --file-stdio-v1"#;
    let process = |id: &str, cmd: &str| {
        agent_process(&home)
            .args(["--device-v1", "active", id])
            .env("SSH_ORIGINAL_COMMAND", cmd)
            .spawn()
            .unwrap()
    };
    assert!(process(id, agent::QUERY_COMMAND)
        .wait_with_output()
        .unwrap()
        .status
        .success());
    assert!(!process(id, "sh")
        .wait_with_output()
        .unwrap()
        .status
        .success());
    assert!(!process(id, drive)
        .wait_with_output()
        .unwrap()
        .status
        .success());
    // Exercise a second, independent file-only grant across revocation of the first.
    let files = send(
        &server,
        json!({"op":"invite","access":{"name":"Drive","tunnel":false,"files":true}}),
    )
    .unwrap();
    let files_id = files["device"]["id"].as_str().unwrap();
    let _ = profile_exchange::open(
        files["link"].as_str().unwrap(),
        files["code"].as_str().unwrap(),
        false,
    )
    .unwrap();
    assert!(!process(files_id, agent::QUERY_COMMAND)
        .wait_with_output()
        .unwrap()
        .status
        .success());
    let mut child = process(files_id, drive);
    let mut client =
        secret_tunnel_files::Client::new(child.stdout.take().unwrap(), child.stdin.take().unwrap());
    assert_eq!(client.info().unwrap().usage.objects, 0);
    let mut running = process(id, agent::START_COMMAND);
    std::thread::sleep(Duration::from_millis(250));
    assert!(running.try_wait().unwrap().is_none());
    // Only the relay knows how to reach exit.invalid. Direct fallback cannot pass.
    let via = |op: Value| {
        devices::manage(
            EmbeddedServer {
                host: "exit.invalid".into(),
                ..server.clone()
            },
            EmbeddedOptions {
                host_key_sha256: Some(pin.clone()),
                jumps: vec![EmbeddedJump {
                    server: server.clone(),
                    host_key_sha256: Some(pin.clone()),
                }],
                ..Default::default()
            },
            &op.to_string(),
        )
    };
    let registry = via(list.clone()).unwrap();
    assert!(registry["last_started"][id].is_u64());
    assert!(registry["last_started"][files_id].is_u64());
    let own = send(&guest, list.clone()).unwrap();
    assert!(own["last_started"][id].is_u64());
    assert!(own["last_started"].get(files_id).is_none());
    via(revoke).unwrap();
    let limit = std::time::Instant::now() + Duration::from_secs(6);
    while running.try_wait().unwrap().is_none() && std::time::Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(100));
    }
    let status = running.try_wait().unwrap();
    if status.is_none() {
        let _ = running.kill();
        let _ = running.wait();
    }
    assert_eq!(status.and_then(|s| s.code()), Some(77));
    assert!(send(&guest, list.clone()).is_err());
    let data = b"private fixture payload";
    let object = secret_tunnel_files::ObjectId::new_v4();
    let spec = secret_tunnel_files::inspect(&data[..]).unwrap();
    client
        .upload(object, spec, std::io::Cursor::new(data))
        .unwrap();
    let dest = home.join("file-roundtrip");
    client.download(object, spec, &dest).unwrap();
    assert_eq!(fs::read(dest).unwrap(), data);
    client.remove(object).unwrap();
    drop(client);
    assert!(child.wait().unwrap().success());
    send(
        &server,
        json!({"op":"revoke","id":files_id,"pending":false}),
    )
    .unwrap();
    assert!(!process(files_id, drive)
        .wait_with_output()
        .unwrap()
        .status
        .success());
    assert_eq!(send(&server, list).unwrap()["devices"], json!([]));
    if let Ok(serial) = std::env::var("ST_DEVICE_TEST_EMULATOR") {
        let issued = send(
            &server,
            json!({"op":"invite","access":{"name":"Android","tunnel":false,"files":true}}),
        )
        .unwrap();
        let mut bridge = Command::new("bash")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../scripts/test-device-invite-android.sh"
            ))
            .arg(serial)
            .arg(server.port.to_string())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let data = json!({"link":issued["link"], "code":issued["code"]});
        bridge
            .stdin
            .take()
            .unwrap()
            .write_all(data.to_string().as_bytes())
            .unwrap();
        assert!(bridge.wait().unwrap().success());
        let id = issued["device"]["id"].as_str().unwrap();
        assert_eq!(
            send(&server, json!({"op":"list"})).unwrap()["devices"][0]["expires"],
            Value::Null
        );
        send(&server, json!({"op":"revoke","id":id,"pending":false})).unwrap();
    }
    assert_eq!(fs::read_to_string(keys).unwrap(), initial);
}
