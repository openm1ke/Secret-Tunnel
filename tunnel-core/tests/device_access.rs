//! Real Rust SSH signatures, encrypted profile transfer and the actual agent.
//! Only the SSH daemon's authorized_keys options are simulated here.
#![cfg(unix)]
use russh::keys::ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey};
use russh::{
    server::{self, Msg, Session},
    Channel, ChannelId,
};
use secret_tunnel_core::{
    agent_update,
    embedded_ssh::{devices, EmbeddedJump, EmbeddedOptions, EmbeddedServer, HostTrust},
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
                && (row.contains(&format!("\" {public} st-device-v1:"))
                    || row.contains(&format!("\" {public} st-relay-v1:")))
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
        if self.role.len() != 1
            || !matches!(host, "exit.invalid" | "127.0.0.1")
            || port != u32::from(self.target)
        {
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
        // Model a key that may forward SSH but cannot execute the agent.
        if self.home.join("forward-only").exists() {
            session.channel_success(id)?;
            session.exit_status_request(id, 1)?;
            session.eof(id)?;
            session.close(id)?;
            return Ok(());
        }
        let mut process = agent_process(&self.home);
        process
            .args(&self.role)
            .env("SSH_ORIGINAL_COMMAND", command);
        let mut stream = self.channel.take().unwrap().into_stream();
        session.channel_success(id)?;
        if command == agent::devices::RELAY {
            let mut child = process.spawn().unwrap();
            let mut input = child.stdin.take().unwrap();
            let mut output = child.stdout.take().unwrap();
            let (mut reader, writer) = tokio::io::split(stream);
            tokio::spawn(async move {
                let mut buf = [0; 8192];
                while let Ok(n) = reader.read(&mut buf).await {
                    if n == 0 || input.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
            let rt = tokio::runtime::Handle::current();
            std::thread::spawn(move || {
                let _guard = rt.enter();
                let mut writer = writer;
                let mut buf = [0; 8192];
                while let Ok(n) = std::io::Read::read(&mut output, &mut buf) {
                    if n == 0 || rt.block_on(writer.write_all(&buf[..n])).is_err() {
                        break;
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            });
            return Ok(());
        }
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
    // ADB reverse must reserve this port on Android as well. Stay outside
    // Android's ephemeral client range to avoid colliding with recent flows.
    let listen = || {
        (21000u16..21100)
            .find_map(|port| {
                rt.block_on(tokio::net::TcpListener::bind(("127.0.0.1", port)))
                    .ok()
            })
            .expect("free lab port")
    };
    let listener = listen();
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
    // Repeated endpoints and missing pins must fail before an invitation is issued.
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
            assert!(devices::manage(server.clone(), options.clone(), &op.to_string()).is_err());
        };
        rejected(&invite);
        if relay_pin.is_none() {
            rejected(&list);
        }
    }
    let launch_relay = |target: u16| {
        let relay_home = tempfile::tempdir().unwrap();
        let relay_root = relay_home.path().to_owned();
        fs::create_dir(relay_root.join(".ssh")).unwrap();
        fs::write(relay_root.join(".ssh/authorized_keys"), &initial).unwrap();
        let entry = listen();
        let relay = EmbeddedServer {
            port: entry.local_addr().unwrap().port(),
            ..server.clone()
        };
        let relay_host = fresh();
        let relay_pin = relay_host
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();

        rt.spawn(async move {
            let config = Arc::new(server::Config {
                keys: vec![relay_host],
                ..Default::default()
            });
            while let Ok((socket, _)) = entry.accept().await {
                let handler = Handler {
                    home: relay_root.clone(),
                    role: vec![],
                    channel: None,
                    target,
                };
                let config = config.clone();
                tokio::spawn(async move {
                    if let Ok(session) = server::run_stream(config, socket, handler).await {
                        let _ = session.await;
                    }
                });
            }
        });
        (relay_home, relay, relay_pin)
    };
    let (relay_home, relay, relay_pin) = launch_relay(server.port);
    let route = |key: &str| {
        let mut hop = relay.clone();
        hop.key_path = key.to_string();
        EmbeddedOptions {
            host_key_sha256: Some(pin.clone()),
            jumps: vec![EmbeddedJump {
                server: hop,
                host_key_sha256: Some(relay_pin.clone()),
            }],
            ..Default::default()
        }
    };
    let manage =
        |op: Value| devices::manage(server.clone(), route(&relay.key_path), &op.to_string());
    assert!(manage(list.clone())
        .unwrap()
        .get("invitation_block")
        .is_none());
    let restricted = relay_home.path().join("forward-only");
    fs::write(&restricted, []).unwrap();
    let limited = manage(list.clone()).unwrap();
    assert_eq!(limited["owner"], true);
    assert_eq!(
        limited["invitation_block"],
        json!({"hop":1,"reason":"management"})
    );
    assert!(manage(invite.clone()).is_err());
    assert_eq!(fs::read_to_string(&keys).unwrap(), initial);
    if let Ok(serial) = std::env::var("ST_ROUTE_TEST_ANDROID") {
        assert!(!serial.is_empty());
        let mut bridge = Command::new("bash")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../scripts/test-device-route-android.sh"
            ))
            .arg(relay.port.to_string())
            .arg(home.join("owner"))
            .env("ANDROID_SERIAL", serial)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let config = json!({
            "name":"Exit","user":"fixture","host":"127.0.0.1","port":server.port,"host_key_sha256":pin,
            "ssh_jumps":[{"name":"Relay","user":"fixture","host":"127.0.0.1","port":relay.port,"host_key_sha256":relay_pin}]
        });
        bridge
            .stdin
            .take()
            .unwrap()
            .write_all(config.to_string().as_bytes())
            .unwrap();
        assert!(bridge.wait().unwrap().success());
        assert_eq!(fs::read_to_string(&keys).unwrap(), initial);
    }
    fs::remove_file(restricted).unwrap();
    // A bad exit pin must leave only a time-limited relay. The owner
    // cancels the still-pending exit and cleans up the partial activation.
    let partial = manage(invite.clone()).unwrap();
    let mut broken = devices::decrypt(
        partial["link"].as_str().unwrap(),
        partial["code"].as_str().unwrap(),
    )
    .unwrap();
    broken.servers[1].host_key_sha256 = relay_pin.clone();
    assert!(devices::accept(&mut broken).is_err());
    let partial_id = partial["device"]["id"].as_str().unwrap();
    let relay_list = devices::manage(
        relay.clone(),
        EmbeddedOptions {
            host_key_sha256: Some(relay_pin.clone()),
            ..Default::default()
        },
        &list.to_string(),
    )
    .unwrap();
    assert_eq!(relay_list["devices"][0]["id"], partial_id);
    assert!(relay_list["devices"][0]["setup_until"].is_u64());
    manage(json!({"op":"revoke","id":partial_id,"pending":true})).unwrap();
    assert_eq!(
        fs::read_to_string(relay_home.path().join(".ssh/authorized_keys")).unwrap(),
        initial
    );
    assert_eq!(fs::read_to_string(&keys).unwrap(), initial);
    let chain = manage(invite.clone()).unwrap();
    let link = chain["link"].as_str().unwrap();
    let code = chain["code"].as_str().unwrap();
    let mut doc = devices::decrypt(link, code).unwrap();
    assert_eq!(doc.servers.len(), 2);
    for hop in &doc.servers {
        assert_ne!(
            PrivateKey::from_openssh(&hop.private_key)
                .unwrap()
                .public_key(),
            owner.public_key()
        );
    }
    devices::accept(&mut doc).unwrap();
    assert!(devices::accept(&mut devices::decrypt(link, code).unwrap()).is_err());
    let mut new_profiles = Vec::new();
    for (i, s) in doc.servers.iter().enumerate() {
        let path = home.join(format!("guest-{i}"));
        fs::write(&path, &s.private_key).unwrap();
        new_profiles.push(path.display().to_string());
    }
    let endpoint = EmbeddedServer {
        key_path: new_profiles[1].clone(),
        ..server.clone()
    };
    let via_guest =
        || devices::manage(endpoint.clone(), route(&new_profiles[0]), &list.to_string());
    assert_eq!(via_guest().unwrap()["owner"], false);
    let cancel = json!({"op":"revoke","id":chain["device"]["id"],"pending":true});
    assert!(manage(cancel).is_err());
    assert_eq!(via_guest().unwrap()["owner"], false);
    manage(json!({"op":"revoke","id":chain["device"]["id"],"pending":false})).unwrap();
    assert_eq!(
        fs::read_to_string(relay_home.path().join(".ssh/authorized_keys")).unwrap(),
        initial
    );
    assert_eq!(fs::read_to_string(&keys).unwrap(), initial);
    // Exercise the full supported depth, including activation in reverse order.
    // Phone has a fixed forwarder plus an independent master on the jump.
    // The control key must never be substituted into the forwarding chain.
    let master_request = json!({"op":"invite","role":"master","access":{"name":"Phone","tunnel":true,"files":false}});
    let jump_owner = |op: Value| {
        devices::manage(
            relay.clone(),
            EmbeddedOptions {
                host_key_sha256: Some(relay_pin.clone()),
                ..Default::default()
            },
            &op.to_string(),
        )
        .unwrap()
    };
    let direct = jump_owner(master_request.clone());
    let phone = manage(master_request).unwrap();
    let activate = |grant: &Value, label: &str| {
        let mut doc = devices::decrypt(
            grant["link"].as_str().unwrap(),
            grant["code"].as_str().unwrap(),
        )
        .unwrap();
        devices::accept(&mut doc).unwrap();
        doc.servers
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let path = home.join(format!("phone-{label}-{i}"));
                fs::write(&path, &s.private_key).unwrap();
                path.display().to_string()
            })
            .collect::<Vec<_>>()
    };
    let direct_keys = activate(&direct, "direct");
    let phone_keys = activate(&phone, "chain");
    let phone_server = EmbeddedServer {
        key_path: phone_keys[1].clone(),
        ..server.clone()
    };
    let control = route(&direct_keys[0]).jumps.remove(0);
    let issue = |op: Value| {
        devices::manage_with_controls(
            &[Some(control.clone())],
            phone_server.clone(),
            route(&phone_keys[0]),
            &op.to_string(),
        )
    };
    let child =
        json!({"op":"invite","role":"guest","access":{"name":"TV","tunnel":true,"files":false}});
    assert!(devices::manage(
        phone_server.clone(),
        route(&phone_keys[0]),
        &child.to_string()
    )
    .is_err());
    assert!(issue(list.clone())
        .unwrap()
        .get("invitation_block")
        .is_none());
    if let Ok(serial) = std::env::var("ST_ROUTE_TEST_ANDROID") {
        let fixture = |name: &str, port: u16, pin: &str, jump: Option<&str>, path: &str| {
            json!({
                "name":name,"id":name,"host":"127.0.0.1","user":"fixture","port":port,
                "host_key_sha256":pin,"jump_id":jump,"private_key":fs::read_to_string(path).unwrap()
            })
        };
        let config = json!({"roots":["exit","control"],"servers":[
            fixture("control",relay.port,&relay_pin,None,&direct_keys[0]),
            fixture("forward",relay.port,&relay_pin,None,&phone_keys[0]),
            fixture("exit",server.port,&pin,Some("forward"),&phone_keys[1])
        ]});
        let mut bridge = Command::new("bash")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../scripts/test-device-route-android.sh"
            ))
            .arg(relay.port.to_string())
            .arg("delegation")
            .env("ANDROID_SERIAL", serial)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        bridge
            .stdin
            .take()
            .unwrap()
            .write_all(config.to_string().as_bytes())
            .unwrap();
        assert!(bridge.wait().unwrap().success());
    }
    // A paired phone can read the exit version without shell privileges.
    let (report, _) = rt
        .block_on(agent_update::execute(
            phone_server.clone(),
            route(&phone_keys[0]),
            HostTrust::Pinned,
            None,
            |_| {},
        ))
        .unwrap();
    assert!(report.installed.is_some());
    let phone_id = phone["device"]["id"].as_str().unwrap();
    let direct_id = direct["device"]["id"].as_str().unwrap();
    if std::env::var("ST_ROUTE_TEST_ANDROID").is_err() {
        // A pre-upgrade master signs only its own grant when opening the center.
        let dir = tempfile::tempdir().unwrap();
        for (profile, options) in [
            (phone_server.clone(), route(&phone_keys[0])),
            (
                control.server.clone(),
                EmbeddedOptions {
                    host_key_sha256: Some(relay_pin.clone()),
                    ..Default::default()
                },
            ),
        ] {
            devices::manage_installed(&[], profile, options, &list.to_string(), Some(dir.path()))
                .unwrap();
        }
    }
    let linked =
        manage(list.clone()).unwrap()["dashboard"]["states"][phone_id]["installation"].clone();
    assert!(linked.is_string());
    assert_eq!(
        jump_owner(list.clone())["dashboard"]["states"][direct_id]["installation"],
        linked
    );
    let tv = issue(child).unwrap();
    let tv_keys = activate(&tv, "tv");
    let tv_server = EmbeddedServer {
        key_path: tv_keys[1].clone(),
        ..server.clone()
    };
    let tv_list = || devices::manage(tv_server.clone(), route(&tv_keys[0]), &list.to_string());
    assert_eq!(tv_list().unwrap()["owner"], false);
    issue(json!({"op":"remove","id":tv["device"]["id"],"revision":0,"affected":0})).unwrap();
    assert!(tv_list().is_err());
    manage(json!({"op":"remove","id":phone["device"]["id"],"revision":0,"affected":0})).unwrap();
    assert_eq!(
        jump_owner(list.clone())["dashboard"]["states"][direct_id]["installation"],
        linked
    );
    jump_owner(json!({"op":"remove","id":direct["device"]["id"],"revision":0,"affected":0}));
    assert_eq!(
        fs::read_to_string(relay_home.path().join(".ssh/authorized_keys")).unwrap(),
        initial
    );
    let (middle_dir, middle, middle_pin) = launch_relay(relay.port);
    let (outer_dir, outer, outer_pin) = launch_relay(middle.port);
    let mut full = route(&relay.key_path);
    for (node, fingerprint) in [(middle, middle_pin), (outer, outer_pin)] {
        full.jumps.insert(
            0,
            EmbeddedJump {
                server: node,
                host_key_sha256: Some(fingerprint),
            },
        );
    }
    let full_owner = |op: Value| devices::manage(server.clone(), full.clone(), &op.to_string());
    let package = full_owner(invite.clone()).unwrap();
    let mut grant = devices::decrypt(
        package["link"].as_str().unwrap(),
        package["code"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(grant.servers.len(), 4);
    devices::accept(&mut grant).unwrap();
    let mut full_guest = full.clone();
    let mut destination = server.clone();
    for (i, s) in grant.servers.iter().enumerate() {
        let path = home.join(format!("long-{i}"));
        fs::write(&path, &s.private_key).unwrap();
        let node = if i < 3 {
            &mut full_guest.jumps[i].server
        } else {
            &mut destination
        };
        node.key_path = path.display().to_string();
    }
    assert_eq!(
        devices::manage(destination, full_guest, &list.to_string()).unwrap()["owner"],
        false
    );
    full_owner(json!({"op":"revoke","id":package["device"]["id"],"pending":false})).unwrap();
    for dir in [&outer_dir, &middle_dir, &relay_home] {
        assert_eq!(
            fs::read_to_string(dir.path().join(".ssh/authorized_keys")).unwrap(),
            initial
        );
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
    // Delegation runs over actual restricted SSH sessions, including role
    // confirmation, transfer of custody and rotation of the master key.
    let installation = tempfile::tempdir().unwrap();
    let enroll = |issuer: &EmbeddedServer, kind: &str| {
        let q =
            json!({"op":"invite","role":kind,"access":{"name":kind,"tunnel":true,"files":false}});
        let issued = send(issuer, q).unwrap();
        let link = issued["link"].as_str().unwrap();
        let code = issued["code"].as_str().unwrap();
        let preview: Value =
            serde_json::from_str(&profile_exchange::open(link, code, true).unwrap()).unwrap();
        assert_eq!(preview["invitation"]["metadata"], true);
        if kind != "guest" {
            assert_eq!(preview["invitation"][kind], true);
        }
        let doc: Value = serde_json::from_str(
            &profile_exchange::open_installed(link, code, false, Some(installation.path()))
                .unwrap(),
        )
        .unwrap();
        let path = home.join(format!("grant-{kind}"));
        fs::write(&path, doc["servers"][0]["private_key"].as_str().unwrap()).unwrap();
        (
            EmbeddedServer {
                key_path: path.display().to_string(),
                ..server.clone()
            },
            issued["device"]["id"].as_str().unwrap().to_string(),
        )
    };
    let (master, mid) = enroll(&server, "master");
    let (manager, pid) = enroll(&master, "manager");
    let (child, cid) = enroll(&manager, "guest");
    let root = send(&server, list.clone()).unwrap();
    assert_eq!(root["dashboard"]["role"], "owner");
    let card = &root["dashboard"]["states"][&mid]["installation"];
    assert_eq!(card.as_str().unwrap().len(), 44);
    for id in [&mid, &pid, &cid] {
        assert_eq!(&root["dashboard"]["states"][id]["installation"], card);
        assert_eq!(
            &send(&master, list.clone()).unwrap()["dashboard"]["states"][id]["installation"],
            card
        );
    }
    assert_eq!(root["devices"][2]["policy"]["issuer"], pid);
    assert!(!root["devices"][2]["policy"]["hardware"]
        .as_str()
        .unwrap()
        .is_empty());
    assert_eq!(
        send(&manager, list.clone()).unwrap()["devices"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        send(&child, list.clone()).unwrap()["devices"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let elevate = json!({"op":"invite","role":"master","access":{"name":"extra","tunnel":true,"files":false}});
    for profile in [&master, &manager, &child] {
        assert!(send(profile, elevate.clone()).is_err());
    }
    assert!(send(
        &manager,
        json!({"op":"invite","role":"guest","access":{"name":"extra","tunnel":false,"files":true}})
    )
    .is_err());
    let pause = |id: &str, paused: bool, revision: u64, affected: usize| json!({"op":"change","id":id,"paused":paused,"revision":revision,"affected":affected});
    assert!(send(&master, pause(&mid, true, 0, 1)).is_err());
    assert!(send(&master, pause(&pid, true, 0, 0)).is_err());
    send(&master, pause(&pid, true, 0, 1)).unwrap();
    assert!(send(&manager, list.clone()).is_err());
    assert_eq!(send(&child, list.clone()).unwrap()["owner"], false);
    assert_eq!(
        send(&server, list.clone()).unwrap()["devices"][2]["policy"]["detached"],
        true
    );
    send(&master, pause(&pid, false, 1, 0)).unwrap();
    assert!(send(&manager, pause(&cid, true, 1, 0)).is_err());
    assert!(send(&master, pause(&pid, true, 0, 1)).is_err());
    let remove = |id: &str, revision: u64, affected: usize| json!({"op":"remove","id":id,"revision":revision,"affected":affected});
    send(&server, remove(&mid, 0, 1)).unwrap();
    assert!(send(&master, list.clone()).is_err());
    let remaining = send(&server, list.clone()).unwrap();
    assert!(remaining["dashboard"]["states"].get(&mid).is_none());
    assert_eq!(
        &remaining["dashboard"]["states"][&pid]["installation"],
        card
    );
    assert!(!home.join(".ssh").join(format!(".st-card-{mid}")).exists());
    assert_eq!(
        send(&manager, list.clone()).unwrap()["dashboard"]["role"],
        "manager"
    );
    send(&server, remove(&pid, 3, 0)).unwrap();
    send(&server, remove(&cid, 1, 0)).unwrap();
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
    let doc: Value = serde_json::from_str(
        &profile_exchange::open_installed(link, code, false, Some(installation.path())).unwrap(),
    )
    .unwrap();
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
    for command in [
        agent_update::AGENT_VERSION_COMMAND,
        &agent_update::agent_install_command("1.2.3"),
    ] {
        assert_eq!(
            process(id, command)
                .wait_with_output()
                .unwrap()
                .status
                .code(),
            Some(1)
        );
    }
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
    assert_eq!(registry["dashboard"]["states"][id]["online"], true);
    assert!(registry["last_started"][files_id].is_u64());
    let own = send(&guest, list.clone()).unwrap();
    assert!(own["last_started"][id].is_u64());
    assert!(own["last_started"].get(files_id).is_none());
    // Even a quick resume must invalidate the old, still-running session.
    send(&server, pause(id, true, 0, 0)).unwrap();
    assert!(send(&guest, list.clone()).is_err());
    send(&server, pause(id, false, 1, 0)).unwrap();
    assert!(!send(&guest, list.clone()).unwrap()["owner"]
        .as_bool()
        .unwrap());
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
    assert_eq!(
        via(list.clone()).unwrap()["dashboard"]["states"][id]["online"],
        false
    );
    via(revoke).unwrap();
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
    assert_eq!(send(&server, list.clone()).unwrap()["devices"], json!([]));
    if let Ok(serial) = std::env::var("ST_DEVICE_TEST_EMULATOR") {
        for chained in [false, true] {
            let mut issue =
                json!({"op":"invite","access":{"name":"Android","tunnel":false,"files":true}});
            if !chained {
                issue["role"] = json!("master");
            }
            let issued = if chained {
                manage(issue)
            } else {
                send(&server, issue)
            }
            .unwrap();
            let mut bridge = Command::new("bash")
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../scripts/test-device-invite-android.sh"
                ))
                .arg(&serial)
                .arg(if chained { relay.port } else { server.port }.to_string())
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            let data = json!({"chained":chained,"link":issued["link"], "code":issued["code"]});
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
            let revoke = if chained {
                json!({"op":"revoke","id":id,"pending":false})
            } else {
                let snapshot = send(&server, list.clone()).unwrap();
                assert!(snapshot["devices"][0]["policy"]["hardware"]
                    .as_str()
                    .unwrap()
                    .starts_with("Android"));
                json!({"op":"remove","id":id,"revision":0,"affected":0})
            };
            if chained {
                manage(revoke)
            } else {
                send(&server, revoke)
            }
            .unwrap();
            assert_eq!(
                fs::read_to_string(relay_home.path().join(".ssh/authorized_keys")).unwrap(),
                initial
            );
        }
    }
    assert_eq!(fs::read_to_string(keys).unwrap(), initial);
}
