//! An invitation carries only a short-lived claim credential. The durable key
//! is generated on the receiving device and never sent to the issuer or agent.
use super::{authenticate_ssh, EmbeddedOptions, EmbeddedServer, TcpObserver};
use crate::profile_transfer as transfer;
use russh::keys::ssh_key::{Algorithm, LineEnding, PrivateKey};
use secret_tunnel_mux::agent::devices::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub const PREFIX: &str = "secrettunnel://pair#stp1.";
#[path = "device_hardware.rs"]
mod hardware;
#[path = "installation.rs"]
mod installation;
const MARK: &str = "st-device-v1-";
const BAD: &str = "Приглашение повреждено. Попросите владельца создать новое.";
const REJECTED:&str="Не удалось активировать приглашение. Проверьте сеть и срок действия. Если устройство уже появилось у владельца, отзовите его и создайте новое приглашение.";
const UNSUPPORTED:&str="Управление недоступно. Проверьте версию агента и права владельца. Обновите список перед повтором.";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    List,
    Invite {
        access: Access,
        #[serde(default)]
        role: Option<Role>,
    },
    Limit {
        id: String,
        tunnel: bool,
        revision: u64,
    },
    Change {
        id: String,
        paused: bool,
        revision: u64,
        affected: usize,
    },
    Remove {
        id: String,
        revision: u64,
        affected: usize,
    },
    Revoke {
        id: String,
        pending: bool,
    },
}

fn public(key: &PrivateKey) -> Result<String, String> {
    key.public_key().to_openssh().map_err(|_| BAD.into())
}
fn fresh() -> Result<PrivateKey, String> {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
        .map_err(|_| "Не удалось создать ключ устройства".into())
}

fn decode(data: &str) -> Result<Reply, String> {
    let reply: Reply = serde_json::from_str(data).map_err(|_| UNSUPPORTED)?;
    if reply.version != 1
        || reply.devices.len() > LIMIT
        || reply.last_started.len() > reply.devices.len()
        || reply.last_started.iter().any(|(id, time)| {
            *time > 253402300799
                || !reply
                    .devices
                    .iter()
                    .any(|d| d.id == *id && d.expires.is_none())
        })
        || reply
            .devices
            .iter()
            .any(|d| !valid_id(&d.id) || !d.access.valid())
    {
        return Err(UNSUPPORTED.into());
    }
    Ok(reply)
}

const PARTIAL:&str="Проверьте доступ на каждом сервере цепочки. Отзовите оставшиеся записи с тем же идентификатором.";
const NEED_OWNER: &str =
    "Для приглашения нужны обновлённый агент и права владельца на каждом сервере цепочки.";
enum RelayError {
    Unreachable(String),
    Management,
}

impl From<RelayError> for String {
    fn from(error: RelayError) -> Self {
        match error {
            RelayError::Unreachable(message) => message,
            RelayError::Management => NEED_OWNER.into(),
        }
    }
}

type Controls<'a> = &'a [Option<super::EmbeddedJump>];
fn relay_call(
    server: &EmbeddedServer,
    controls: Controls<'_>,
    options: &EmbeddedOptions,
    index: usize,
    op: &Request,
) -> Result<Reply, RelayError> {
    let jump = &options.jumps[index];
    let mut route = options.clone();
    route.host_key_sha256 = jump.host_key_sha256.clone();
    route.jumps.truncate(index);
    let call = |server: EmbeddedServer, command: &str, request: &Request| {
        let (rc, out, _) = super::run_on_server_blocking(
            server,
            route.clone(),
            command,
            serde_json::to_vec(request).map_err(|_| RelayError::Management)?,
            Duration::from_secs(12),
        )
        .map_err(RelayError::Unreachable)?;
        if rc != 0 {
            return Err(RelayError::Management);
        }
        Ok(out)
    };
    let out = if let Some(Some(control)) = controls.get(index) {
        let a = &jump.server;
        let b = &control.server;
        if a.host != b.host
            || a.port != b.port
            || a.user != b.user
            || a.key_path == b.key_path
            || jump.host_key_sha256 != control.host_key_sha256
            || control.host_key_sha256.is_none()
        {
            return Err(RelayError::Management);
        }
        let delegated = match op {
            Request::CheckRelay => {
                let info = decode(&call(a.clone(), WHO, &Request::Inspect)?)
                    .map_err(|_| RelayError::Management)?;
                if !matches!(info.devices.as_slice(), [d] if d.relay.as_ref()==Some(&next_target(server, options, index)) && d.expires.is_none() && d.setup_until.is_none())
                {
                    return Err(RelayError::Management);
                }
                Request::CheckDelegate
            }
            Request::InviteRelay {
                id,
                name,
                public,
                target,
            } => {
                let raw = call(
                    a.clone(),
                    WHO,
                    &Request::RelayProof {
                        target: target.clone(),
                        id: id.clone(),
                        public: public.clone(),
                    },
                )?;
                #[derive(Deserialize)]
                struct Approval {
                    source: String,
                    proof: String,
                }
                let Approval { source, proof } =
                    serde_json::from_str(&raw).map_err(|_| RelayError::Management)?;
                if !valid_id(&source) || !valid_id(&proof) {
                    return Err(RelayError::Management);
                }
                Request::DelegateRelay {
                    source,
                    proof,
                    id: id.clone(),
                    name: name.clone(),
                    public: public.clone(),
                    target: target.clone(),
                }
            }
            Request::RemoveRelay { id, target } => Request::RemoveRelay {
                id: id.clone(),
                target: target.clone(),
            },
            _ => return Err(RelayError::Management),
        };
        call(b.clone(), MANAGE, &delegated)?
    } else {
        call(jump.server.clone(), MANAGE, op)?
    };
    let reply = decode(&out).map_err(|_| RelayError::Management)?;
    if !reply.owner {
        return Err(RelayError::Management);
    }
    Ok(reply)
}

// A failed capability check must not hide existing grants or block revocation.
// Never expose remote stderr, endpoints or key paths in the list response.
fn invitation_block(
    server: &EmbeddedServer,
    controls: Controls<'_>,
    options: &EmbeddedOptions,
) -> Option<Value> {
    for index in 0..options.jumps.len() {
        if let Err(error) = relay_call(server, controls, options, index, &Request::CheckRelay) {
            let reason = match error {
                RelayError::Management => "management",
                RelayError::Unreachable(_) => "unreachable",
            };
            return Some(json!({"hop": index + 1, "reason": reason}));
        }
    }
    None
}

fn next_target(server: &EmbeddedServer, options: &EmbeddedOptions, index: usize) -> Target {
    let next = options
        .jumps
        .get(index + 1)
        .map(|h| &h.server)
        .unwrap_or(server);
    Target {
        host: next.host.clone(),
        port: next.port,
    }
}

fn remove_relays(
    controls: Controls<'_>,
    server: &EmbeddedServer,
    options: &EmbeddedOptions,
    id: &str,
) -> bool {
    let mut clean = true;
    for index in (0..options.jumps.len()).rev() {
        let op = Request::RemoveRelay {
            id: id.into(),
            target: next_target(server, options, index),
        };
        clean &= relay_call(server, controls, options, index, &op).is_ok();
    }
    clean
}

fn package(
    controls: Controls<'_>,
    server: &EmbeddedServer,
    options: &EmbeddedOptions,
    pin: String,
    key: &PrivateKey,
    d: &Device,
) -> Result<Value, String> {
    let mut servers = Vec::new();
    let mut parent = None;
    let mut summary = d.clone();
    let mut append =
        |s: &EmbeddedServer, pin: String, key: &PrivateKey, id: String| -> Result<(), String> {
            servers.push(transfer::Server {
                id: id.clone(),
                name: s.name.clone(),
                host: s.host.clone(),
                port: s.port,
                user: s.user.clone(),
                host_key_sha256: pin,
                jump_id: parent.replace(id),
                private_key: key.to_openssh(LineEnding::LF).map_err(|_| BAD)?.to_string(),
            });
            Ok(())
        };
    for (i, hop) in options.jumps.iter().enumerate() {
        let claim = fresh()?;
        let target = next_target(server, options, i);
        let reply = relay_call(
            server,
            controls,
            options,
            i,
            &Request::InviteRelay {
                id: d.id.clone(),
                name: d.access.name.clone(),
                public: public(&claim)?,
                target: target.clone(),
            },
        )?;
        let [row] = reply.devices.as_slice() else {
            return Err(NEED_OWNER.into());
        };
        if row.id != d.id || row.relay.as_ref() != Some(&target) || row.expires.is_none() {
            return Err(NEED_OWNER.into());
        }
        summary.expires = summary.expires.min(row.expires);
        append(
            &hop.server,
            hop.host_key_sha256.clone().ok_or(BAD)?,
            &claim,
            format!("{MARK}relay{i}-{}", d.id),
        )?;
    }
    let mask = usize::from(d.access.tunnel) + 2 * usize::from(d.access.files);
    let kind = match d.policy.as_ref().map(|p| p.role) {
        None => "",
        Some(Role::Guest) => "g",
        Some(Role::Manager) => "m",
        Some(Role::Master) => "a",
    };
    let id = format!("{MARK}{kind}{mask}-{}", d.id);
    append(server, pin, key, id.clone())?;
    let doc = transfer::Document {
        version: 1,
        roots: vec![id],
        servers,
    };
    let code = transfer::generate_code();
    let link = transfer::encrypt(&doc, &code)?.replacen(transfer::LINK_PREFIX, PREFIX, 1);
    Ok(json!({"device":summary,"link":link,"code":code,"qr_svg":transfer::qr_svg(&link)}))
}

pub fn manage(
    server: EmbeddedServer,
    options: EmbeddedOptions,
    raw: &str,
) -> Result<Value, String> {
    manage_with_controls(&[], server, options, raw)
}

/// Separate management credentials are never passed to the forwarding path.
pub fn manage_with_controls(
    controls: Controls<'_>,
    server: EmbeddedServer,
    options: EmbeddedOptions,
    raw: &str,
) -> Result<Value, String> {
    manage_installed(controls, server, options, raw, None)
}

pub fn manage_installed(
    controls: Controls<'_>,
    mut server: EmbeddedServer,
    mut options: EmbeddedOptions,
    raw: &str,
    dir: Option<&std::path::Path>,
) -> Result<Value, String> {
    if raw.len() > 1024 {
        return Err(BAD.into());
    }
    let action: Action = serde_json::from_str(raw).map_err(|_| BAD)?;
    let pin = options
        .host_key_sha256
        .clone()
        .filter(|s| transfer::valid_pin(s))
        .ok_or("Сначала проверьте и сохраните отпечаток сервера")?;
    if options.jumps.iter().any(|hop| {
        !hop.host_key_sha256
            .as_deref()
            .is_some_and(transfer::valid_pin)
    }) {
        return Err("Сначала проверьте и сохраните отпечаток сервера".into());
    }
    if matches!(action, Action::Invite { .. }) {
        for i in 0..options.jumps.len() {
            relay_call(&server, controls, &options, i, &Request::CheckRelay)
                .map_err(|_| NEED_OWNER)?;
        }
    }
    if super::is_local_ssh_endpoint(&server.host) {
        options.bind_physical_interface = false;
    }
    server.strict_host_key_checking = "yes".into();
    let mut credentials = None;
    let request = match action {
        Action::List => Request::Registry,
        Action::Limit {
            id,
            tunnel,
            revision,
        } if valid_id(&id) => Request::Limit {
            id,
            tunnel,
            revision,
        },
        Action::Change {
            id,
            paused,
            revision,
            affected,
        } if valid_id(&id) => Request::Change {
            id,
            paused,
            revision,
            affected,
        },
        Action::Remove {
            id,
            revision,
            affected,
        } if valid_id(&id) => Request::Remove {
            id,
            revision,
            affected,
        },
        Action::Invite { access, role } => {
            if !access.valid() {
                return Err("Укажите имя до 40 символов и выберите права доступа.".into());
            }
            let key = fresh()?;
            let public = public(&key)?;
            credentials = Some((key, access.clone(), role));
            match role {
                Some(role) => Request::Grant {
                    access,
                    public,
                    role,
                },
                None => Request::Invite { access, public },
            }
        }
        Action::Revoke { id, pending } if valid_id(&id) => Request::Revoke { id, pending },
        _ => return Err(BAD.into()),
    };
    let run = |op: &Request| {
        super::run_on_server_blocking(
            server.clone(),
            options.clone(),
            MANAGE,
            serde_json::to_vec(op).map_err(|_| BAD)?,
            Duration::from_secs(12),
        )
    };
    let (mut exit, mut out, _) = run(&request)?;
    // Older agents reject the new read. Never retry a mutation.
    if exit != 0 && matches!(request, Request::Registry) {
        (exit, out, _) = run(&Request::ListWithActivity)?;
    }
    if exit != 0 && matches!(request, Request::Registry) {
        (exit, out, _) = run(&Request::List)?;
    }
    if exit != 0 {
        return Err("Для управления нужен ключ владельца. Ключ только для пересылки не подходит. Проверьте также версию агента.".into());
    }
    let mut reply = decode(&out)?;
    // Backfill only our own grant on updated agents. The server chooses the
    // grant from the authenticated SSH key, never from a caller-supplied ID.
    if let (Request::Registry, Some(dir), Some(dash)) = (&request, dir, &mut reply.dashboard) {
        let _ = installation::migrate(dash, dir, run);
    }
    match credentials {
        Some((key, access, role)) => {
            let [device] = reply.devices.as_slice() else {
                return Err(UNSUPPORTED.into());
            };
            if !reply.owner
                || device.relay.is_some()
                || device.setup_until.is_some()
                || device.policy.as_ref().map(|p| p.role) != role
                || device.access != access
                || device.expires.is_none()
            {
                return Err(UNSUPPORTED.into());
            }
            match package(controls, &server, &options, pin, &key, device) {
                Ok(value) => Ok(value),
                Err(e) => {
                    let rollback = run(&Request::Revoke {
                        id: device.id.clone(),
                        pending: true,
                    });
                    if remove_relays(controls, &server, &options, &device.id)
                        && matches!(rollback, Ok((0, _, _)))
                    {
                        Err(e)
                    } else {
                        Err(PARTIAL.into())
                    }
                }
            }
        }
        None => {
            if let Request::Revoke { id, .. } | Request::Remove { id, .. } = &request {
                if !reply.owner || !remove_relays(controls, &server, &options, id) {
                    return Err(PARTIAL.into());
                }
            }
            let mut list = json!(reply);
            if reply.owner && matches!(request, Request::Registry) {
                if let Some(block) = invitation_block(&server, controls, &options) {
                    list["invitation_block"] = block;
                }
            }
            Ok(list)
        }
    }
}

pub fn decrypt(payload: &str, code: &str) -> Result<transfer::Document, String> {
    let text = payload.trim().trim_start_matches('\u{feff}');
    let Some(rest) = text.strip_prefix(PREFIX) else {
        let doc = transfer::decrypt(payload, code)?;
        if doc.servers.iter().any(|s| s.id.starts_with(MARK)) {
            return Err(BAD.into());
        }
        return Ok(doc);
    };
    if rest.len() > 16384 {
        return Err(BAD.into());
    }
    let doc = transfer::decrypt(&format!("{}{rest}", transfer::LINK_PREFIX), code)?;
    if invitation(&doc)?.is_none() {
        return Err(BAD.into());
    }
    Ok(doc)
}
fn invitation(
    doc: &transfer::Document,
) -> Result<Option<(&str, bool, bool, Option<Role>)>, String> {
    let Some(s) = doc.servers.last() else {
        return Ok(None);
    };
    let Some(meta) = s.id.strip_prefix(MARK) else {
        return Ok(None);
    };
    let (mask, id) = meta.split_once('-').ok_or(BAD)?;
    if doc.roots.as_slice() != [s.id.clone()] || doc.servers.len() > 4 {
        return Err(BAD.into());
    }
    for (i, hop) in doc.servers.iter().enumerate() {
        if hop.jump_id.as_ref() != i.checked_sub(1).map(|j| &doc.servers[j].id)
            || (i + 1 < doc.servers.len() && hop.id != format!("{MARK}relay{i}-{id}"))
            || doc.servers[..i]
                .iter()
                .any(|h| h.port == hop.port && h.host.eq_ignore_ascii_case(&hop.host))
        {
            return Err(BAD.into());
        }
    }
    let (mask, role) = match mask.as_bytes().first() {
        Some(b'g') => (&mask[1..], Some(Role::Guest)),
        Some(b'm') => (&mask[1..], Some(Role::Manager)),
        Some(b'a') => (&mask[1..], Some(Role::Master)),
        _ => (mask, None),
    };
    if !valid_id(id) || !matches!(mask, "1" | "2" | "3") {
        return Err(BAD.into());
    }
    Ok(Some((
        id,
        matches!(mask, "1" | "3"),
        matches!(mask, "2" | "3"),
        role,
    )))
}
pub fn preview(doc: &transfer::Document, value: &mut Value) -> Result<(), String> {
    if let Some((_, tunnel, files, role)) = invitation(doc)? {
        value["invitation"] = json!({"tunnel":tunnel,"files":files});
        if let Some(role) = role {
            value["invitation"]["metadata"] = json!(true);
            value["invitation"]["master"] = json!(role == Role::Master);
            value["invitation"]["manager"] = json!(role == Role::Manager);
        }
    }
    Ok(())
}

async fn exchange(
    previous: Option<&russh::client::Handle<super::SshClient>>,
    server: &EmbeddedServer,
    pin: &str,
    key: PrivateKey,
    command: &str,
    request: Request,
) -> Result<(Device, russh::client::Handle<super::SshClient>), String> {
    let options = EmbeddedOptions {
        host_key_sha256: Some(pin.to_owned()),
        bind_physical_interface: !super::is_local_ssh_endpoint(&server.host),
        ..Default::default()
    };
    let mut session = super::handshake_via(
        true,
        server,
        options,
        previous,
        Arc::new(TcpObserver::default()),
        &super::RouteProgress::new(1, None),
        1,
    )
    .await?;
    authenticate_ssh(server, &mut session, key).await?;
    let result = device_command(&session, command, request).await?;
    Ok((result, session))
}
async fn device_command(
    session: &russh::client::Handle<super::SshClient>,
    command: &str,
    request: Request,
) -> Result<Device, String> {
    let mut channel = session.channel_open_session().await.map_err(|_| REJECTED)?;
    channel.exec(true, command).await.map_err(|_| REJECTED)?;
    channel
        .data_bytes(serde_json::to_vec(&request).map_err(|_| BAD)?)
        .await
        .map_err(|_| REJECTED)?;
    channel.eof().await.map_err(|_| REJECTED)?;
    let mut out = Vec::new();
    let mut success = false;
    while let Some(msg) = channel.wait().await {
        match msg {
            russh::ChannelMsg::Data { data } if out.len() + data.len() <= 4096 => {
                out.extend_from_slice(&data)
            }
            russh::ChannelMsg::ExitStatus { exit_status: 0 } => success = true,
            russh::ChannelMsg::Data { .. }
            | russh::ChannelMsg::Failure
            | russh::ChannelMsg::ExitStatus { .. } => return Err(REJECTED.to_owned()),
            _ => {}
        }
    }
    if !success {
        return Err(REJECTED.to_owned());
    }
    let reply = decode(std::str::from_utf8(&out).map_err(|_| REJECTED)?)?;
    let [device] = reply.devices.as_slice() else {
        return Err(REJECTED.into());
    };
    if reply.owner || device.expires.is_some() {
        return Err(REJECTED.into());
    }
    Ok(device.clone())
}

/// Call only after explicit confirmation of the decrypted preview.
pub fn accept(doc: &mut transfer::Document) -> Result<(), String> {
    accept_installed(doc, None)
}

pub fn accept_installed(
    doc: &mut transfer::Document,
    dir: Option<&std::path::Path>,
) -> Result<(), String> {
    let Some((id, tunnel, files, role)) = invitation(doc)? else {
        return Ok(());
    };
    let id = id.to_owned();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| REJECTED)?;
    let (keys, sessions, exit_public) = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(45), async {
            let mut sessions = Vec::new();
            let mut exit_public = None;
            let mut keys = Vec::new();
            for (i, s) in doc.servers.iter().enumerate() {
                let server = EmbeddedServer {
                    name: s.name.clone(),
                    host: s.host.clone(),
                    port: s.port,
                    user: s.user.clone(),
                    key_path: String::new(),
                    strict_host_key_checking: "yes".into(),
                };
                let temporary = PrivateKey::from_openssh(&s.private_key).map_err(|_| BAD)?;
                if temporary.algorithm() != Algorithm::Ed25519 || temporary.is_encrypted() {
                    return Err(BAD.to_string());
                }
                let mut key = fresh()?;
                let expected = doc.servers.get(i + 1).map(|next| Target {
                    host: next.host.clone(),
                    port: next.port,
                });
                let extended = role.filter(|_| expected.is_none());
                let request = match extended {
                    Some(role) => Request::ClaimRole {
                        id: id.clone(),
                        public: public(&key)?,
                        role,
                        hardware: hardware::summary(),
                    },
                    None => Request::Claim {
                        id: id.clone(),
                        public: public(&key)?,
                    },
                };
                let (d, claim) = exchange(
                    sessions.last(),
                    &server,
                    &s.host_key_sha256,
                    temporary,
                    CLAIM,
                    request,
                )
                .await?;
                drop(claim);
                if d.id != id
                    || d.policy.as_ref().map(|p| p.role) != extended
                    || d.relay != expected
                    || (expected.is_none()
                        && (d.access.tunnel != tunnel || d.access.files != files))
                {
                    return Err(REJECTED.into());
                }
                let (verified, live) = exchange(
                    sessions.last(),
                    &server,
                    &s.host_key_sha256,
                    key.clone(),
                    WHO,
                    if extended.is_some() {
                        Request::Inspect
                    } else {
                        Request::Who
                    },
                )
                .await?;
                if verified != d {
                    return Err(REJECTED.into());
                }
                sessions.push(live);
                if expected.is_some() {
                    key.set_comment(RELAY);
                } else {
                    exit_public = public(&key).ok();
                }
                keys.push(key.to_openssh(LineEnding::LF).map_err(|_| BAD)?);
            }
            // Confirm from the exit back to the first hop. A failed exit
            // leaves only relay keys expiring at the invitation deadline.
            for i in (0..sessions.len() - 1).rev() {
                let d = device_command(&sessions[i], WHO, Request::ConfirmRelay).await?;
                if d.id != id || d.setup_until.is_some() || d.relay.is_none() {
                    return Err(REJECTED.into());
                }
            }
            Ok((keys, sessions, exit_public))
        })
        .await
        .map_err(|_| REJECTED)?
        .map_err(|_| REJECTED)
    })?;
    // A legacy agent or lost reply must never invalidate a completed pairing.
    let proof = dir
        .and_then(|dir| installation::proof(dir, &id, exit_public?.strip_prefix("ssh-ed25519 ")?));
    if let (Some(exit), Some(proof)) = (sessions.last(), proof) {
        runtime.block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(3), device_command(exit, WHO, proof))
                .await;
        });
    }
    for (server, key) in doc.servers.iter_mut().zip(keys) {
        server.replace_key(key.to_string());
    }
    Ok(())
}
