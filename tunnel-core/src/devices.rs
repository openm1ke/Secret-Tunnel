//! An invitation carries only a short-lived claim credential. The durable key
//! is generated on the receiving device and never sent to the issuer or agent.
use super::{authenticate_ssh, handshake, EmbeddedOptions, EmbeddedServer, TcpObserver};
use crate::profile_transfer as transfer;
use russh::keys::ssh_key::{Algorithm, LineEnding, PrivateKey};
use secret_tunnel_mux::agent::devices::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub const PREFIX: &str = "secrettunnel://pair#stp1.";
const MARK: &str = "st-device-v1-";
const BAD: &str = "Приглашение повреждено. Попросите владельца создать новое.";
const REJECTED:&str="Не удалось активировать приглашение. Проверьте сеть и срок действия. Если устройство уже появилось у владельца, отзовите его и создайте новое приглашение.";
const UNSUPPORTED:&str="Управление недоступно. Проверьте версию агента и права владельца. Обновите список перед повтором.";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    List,
    Invite { access: Access },
    Revoke { id: String, pending: bool },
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

fn package(
    server: &EmbeddedServer,
    pin: String,
    key: &PrivateKey,
    d: &Device,
) -> Result<Value, String> {
    let mask = usize::from(d.access.tunnel) + 2 * usize::from(d.access.files);
    let id = format!("{MARK}{mask}-{}", d.id);
    let doc = transfer::Document {
        version: 1,
        roots: vec![id.clone()],
        servers: vec![transfer::Server {
            id,
            name: server.name.clone(),
            host: server.host.clone(),
            port: server.port,
            user: server.user.clone(),
            host_key_sha256: pin,
            jump_id: None,
            private_key: key.to_openssh(LineEnding::LF).map_err(|_| BAD)?.to_string(),
        }],
    };
    let code = transfer::generate_code();
    let link = transfer::encrypt(&doc, &code)?.replacen(transfer::LINK_PREFIX, PREFIX, 1);
    Ok(json!({"device":d,"link":link,"code":code,"qr_svg":transfer::qr_svg(&link)}))
}

pub fn manage(
    mut server: EmbeddedServer,
    mut options: EmbeddedOptions,
    raw: &str,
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
    // Never turn a chained route into a direct invitation or transfer relay keys.
    // Listing and revocation run over the owner's original, pinned route.
    if !options.jumps.is_empty()
        && (matches!(action, Action::Invite { .. })
            || options.jumps.iter().any(|hop| {
                !hop.host_key_sha256
                    .as_deref()
                    .is_some_and(transfer::valid_pin)
            }))
    {
        return Err("Для управления устройствами выберите прямой профиль сервера.".into());
    }
    if super::is_local_ssh_endpoint(&server.host) {
        options.bind_physical_interface = false;
    }
    server.strict_host_key_checking = "yes".into();
    let mut credentials = None;
    let request = match action {
        Action::List => Request::ListWithActivity,
        Action::Invite { access } => {
            if !access.valid() {
                return Err("Укажите имя до 40 символов и выберите права доступа.".into());
            }
            let key = fresh()?;
            let public = public(&key)?;
            credentials = Some((key, access.clone()));
            Request::Invite { access, public }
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
    if exit != 0 && matches!(request, Request::ListWithActivity) {
        (exit, out, _) = run(&Request::List)?;
    }
    if exit != 0 {
        return Err("Для управления нужен ключ владельца. Ключ только для пересылки не подходит. Проверьте также версию агента.".into());
    }
    let reply = decode(&out)?;
    match credentials {
        Some((key, access)) => {
            let [device] = reply.devices.as_slice() else {
                return Err(UNSUPPORTED.into());
            };
            if !reply.owner || device.access != access || device.expires.is_none() {
                return Err(UNSUPPORTED.into());
            }
            package(&server, pin, &key, device)
        }
        None => Ok(json!(reply)),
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
    if rest.len() > 4096 {
        return Err(BAD.into());
    }
    let doc = transfer::decrypt(&format!("{}{rest}", transfer::LINK_PREFIX), code)?;
    if invitation(&doc)?.is_none() {
        return Err(BAD.into());
    }
    Ok(doc)
}
fn invitation(doc: &transfer::Document) -> Result<Option<(&str, bool, bool)>, String> {
    let [s] = doc.servers.as_slice() else {
        return Ok(None);
    };
    let Some(meta) = s.id.strip_prefix(MARK) else {
        return Ok(None);
    };
    let (mask, id) = meta.split_once('-').ok_or(BAD)?;
    if !valid_id(id) || s.jump_id.is_some() || !matches!(mask, "1" | "2" | "3") {
        return Err(BAD.into());
    }
    Ok(Some((
        id,
        matches!(mask, "1" | "3"),
        matches!(mask, "2" | "3"),
    )))
}
pub fn preview(doc: &transfer::Document, value: &mut Value) -> Result<(), String> {
    if let Some((_, tunnel, files)) = invitation(doc)? {
        value["invitation"] = json!({"tunnel":tunnel,"files":files});
    }
    Ok(())
}

async fn exchange(
    server: &EmbeddedServer,
    pin: &str,
    key: PrivateKey,
    command: &str,
    request: Request,
) -> Result<Device, String> {
    let options = EmbeddedOptions {
        host_key_sha256: Some(pin.to_owned()),
        bind_physical_interface: !super::is_local_ssh_endpoint(&server.host),
        ..Default::default()
    };
    let mut session = handshake(
        server,
        (server.host.as_str(), server.port),
        options,
        Arc::new(TcpObserver::default()),
        None,
    )
    .await?;
    let result = async {
        authenticate_ssh(server, &mut session, key).await?;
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
    .await;
    let _ = session
        .disconnect(russh::Disconnect::ByApplication, "", "English")
        .await;
    result
}

/// Call only after explicit confirmation of the decrypted preview.
pub fn accept(doc: &mut transfer::Document) -> Result<(), String> {
    let Some((id, tunnel, files)) = invitation(doc)? else {
        return Ok(());
    };
    let s = &doc.servers[0];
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
        return Err(BAD.into());
    }
    let key = fresh()?;
    let request = Request::Claim {
        id: id.to_owned(),
        public: public(&key)?,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| REJECTED)?;
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(45), async {
            let d = exchange(&server, &s.host_key_sha256, temporary, CLAIM, request).await?;
            if d.id != id || d.access.tunnel != tunnel || d.access.files != files {
                return Err(REJECTED.to_owned());
            }
            let verified =
                exchange(&server, &s.host_key_sha256, key.clone(), WHO, Request::Who).await?;
            if verified != d {
                return Err(REJECTED.to_owned());
            }
            Ok(())
        })
        .await
        .map_err(|_| REJECTED)?
        .map_err(|_| REJECTED)
    })?;
    doc.servers[0].replace_key(key.to_openssh(LineEnding::LF).map_err(|_| BAD)?.to_string());
    Ok(())
}
