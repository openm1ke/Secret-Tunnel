//! Drive and Share share neither a storage path nor an encryption identity.
//! Verify the current version and encrypted layout again at publication time.
use super::journal::{Item, Journal, Record};
use super::{
    endpoint, fingerprint, health, remote, Operation, Target, CHANGED, INSTALLER, OFFLINE, VERSION,
};
use crate::desktop_files::{
    catalog_on, credentials, embedded_ssh, file_command_on, file_protocol_on, layout, ssh_drive,
    transfer_error,
};
use secret_tunnel_files::{
    crypto::secrecy::ExposeSecret,
    share::{prepare, MAX_FILE},
    share_control::{
        LinkCommand, LinkReply, LinkState, Status, LINK_COMMAND, MAX_RESPONSE, UPLOAD_COMMAND,
    },
    Failure, ObjectId, ObjectSpec,
};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::net::Ipv4Addr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LINK_ERROR: &str = "Сервер не подтвердил состояние ссылки.";
const LOCAL_FILE: &str = "Не удалось прочитать зашифрованную копию для Share.";
const TOO_LARGE: &str = "Размер файла для Share не должен превышать 16 МиБ.";
const PENDING: &str =
    "Публикация не подтверждена. В списке ссылок повторите отправку или отмените её.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub(super) id: ObjectId,
    pub(super) expected: ObjectSpec,
    pub(super) revision: ObjectSpec,
    pub(super) ttl: u32,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    List,
    Create { file: Source, service: String },
    Resume { id: ObjectId },
    Copy { id: ObjectId },
    Check { id: ObjectId },
    Revoke { id: ObjectId },
    Forget { id: ObjectId },
}

#[derive(Serialize)]
pub(crate) struct ResultView {
    items: Vec<Item>,
    unreadable: usize,
    // Returned only on an explicit copy, never in the journal listing.
    url: Option<String>,
}

fn now() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| "Проверьте системное время.".into())
}

pub(super) async fn create(
    target: &Target,
    journal: &Journal,
    file: Source,
    instance: String,
) -> Result<Record, String> {
    if !matches!(file.ttl, 900 | 3600 | 86400 | 604800) {
        return Err("Выберите срок действия ссылки.".into());
    }
    let dir = journal.temp()?;
    let owner = journal.identity()?;
    let reader = journal.identity()?;
    let (temp, record) = file_command_on(target.clone(), move |client| {
        let catalog = catalog_on(client, None, move || Ok(Some(reader)))?;
        if catalog.revision != Some(file.revision)
            || catalog.trash.contains_key(&file.id)
            || catalog.versions.values().any(|ids| ids.contains(&file.id))
        {
            return Err(layout::STALE.into());
        }
        let entry = catalog
            .files
            .into_iter()
            .find(|f| f.id == file.id)
            .ok_or(layout::STALE)?;
        let mut metadata = entry.authenticated.ok_or(layout::STALE)?;
        if metadata.spec != file.expected {
            return Err(layout::STALE.into());
        }
        if metadata.spec.bytes > MAX_FILE + 65536
            || metadata.original_bytes.is_some_and(|n| n > MAX_FILE)
        {
            return Err(TOO_LARGE.into());
        }
        // The layout may contain a newer display name than the original upload.
        metadata.name = entry.name.ok_or(layout::STALE)?;
        let source = tempfile::tempdir_in(dir.path()).map_err(|_| LOCAL_FILE)?;
        let path = source.path().join("drive.age");
        client
            .download(file.id, file.expected, &path)
            .map_err(transfer_error)?;
        let snapshot = prepare(
            File::open(path).map_err(|_| LOCAL_FILE)?,
            &metadata,
            &owner,
            &dir.path().join("snapshot.age"),
        )
        .map_err(transfer_error)?;
        drop(source);
        let item = Item {
            id: ObjectId::new_v4(),
            name: metadata.name,
            created: now()?,
            ttl: file.ttl,
            state: None,
            expires: None,
            instance,
        };
        Ok((dir, Record { item, snapshot }))
    })
    .await?;
    journal.stage(temp, &record)?;
    Ok(record)
}

async fn command(target: &Target, op: LinkCommand) -> Result<LinkReply, String> {
    let input = serde_json::to_vec(&op).map_err(|_| LINK_ERROR)?;
    let (exit, bytes, _) = embedded_ssh::run_on_server(
        target.0.clone(),
        target.1.clone(),
        LINK_COMMAND,
        input,
        Duration::from_secs(12),
    )
    .await?;
    if exit != 0 || bytes.len() > MAX_RESPONSE {
        return Err(LINK_ERROR.into());
    }
    serde_json::from_str(&bytes).map_err(|_| LINK_ERROR.into())
}

fn remember(journal: &Journal, r: &mut Record, reply: LinkReply) -> Result<(), String> {
    let LinkReply::Link {
        id,
        state,
        expires_unix,
    } = reply
    else {
        return Err(LINK_ERROR.into());
    };
    if id != r.item.id
        || r.item.expires.is_some_and(|prior| prior != expires_unix)
        || expires_unix == 0
        || expires_unix > 99_999_999_999
        || (matches!(r.item.state, Some(LinkState::Revoked | LinkState::Expired))
            && state == LinkState::Active)
    {
        return Err(LINK_ERROR.into());
    }
    r.item.state = Some(state);
    r.item.expires = Some(expires_unix);
    journal.finish(r)
}

pub(super) async fn publish(
    target: &Target,
    journal: &Journal,
    mut record: Record,
    status: Status,
) -> Result<(), String> {
    let id = record.item.id;
    if record.item.state.is_some() {
        return Err(LINK_ERROR.into());
    }
    // Ask before retransmitting: the link may have been acknowledged by the
    // worker while the previous SSH channel was closing.
    match command(target, LinkCommand::Inspect { id }).await? {
        live @ LinkReply::Link { .. } => return remember(journal, &mut record, live),
        LinkReply::Error {
            code: Failure::NotFound,
        } => (),
        _ => return Err(LINK_ERROR.into()),
    }
    if now()?
        .checked_sub(record.item.created)
        .is_none_or(|age| age >= 86400)
    {
        return Err("Прошло больше суток. Отмените отправку и создайте ссылку заново.".into());
    }
    if !matches!(status, Status::Online { max_ttl_seconds, .. } if record.item.ttl <= max_ttl_seconds)
    {
        return Err(LINK_ERROR.into());
    }
    let path = journal.payload(id);
    let mut record = file_protocol_on(target.clone(), UPLOAD_COMMAND, move |client| {
        record
            .snapshot
            .stage(
                client,
                id,
                File::open(path).map_err(|_| LOCAL_FILE)?,
                &status,
                |_| Ok(()),
            )
            .map_err(transfer_error)?;
        Ok(record)
    })
    .await?;
    let reply = command(
        target,
        LinkCommand::Publish {
            id,
            spec: record.snapshot.spec,
            token_hash: record.snapshot.token_hash,
            ttl_seconds: record.item.ttl,
        },
    )
    .await
    .map_err(|_| PENDING)?;
    remember(journal, &mut record, reply)
}

pub(super) async fn refresh(
    target: &Target,
    journal: &Journal,
    r: &mut Record,
    revoke: bool,
) -> Result<(), String> {
    let id = r.item.id;
    let op = if revoke {
        LinkCommand::Revoke { id }
    } else {
        LinkCommand::Inspect { id }
    };
    let reply = command(target, op).await?;
    if matches!(
        reply,
        LinkReply::Error {
            code: Failure::NotFound
        }
    ) {
        if r.item.state.is_none() {
            if !revoke {
                return Err(PENDING.into());
            }
            let spec = r.snapshot.spec;
            file_protocol_on(target.clone(), UPLOAD_COMMAND, move |client| {
                client.abort(id, spec).map(|_| ()).map_err(transfer_error)
            })
            .await?;
            // A committed but unpublished snapshot is private until garbage collection.
            r.item.state = Some(LinkState::Revoked);
        } else if r
            .item
            .expires
            .is_some_and(|expiry| expiry <= now().unwrap_or_default())
        {
            r.item.state = Some(LinkState::Expired);
        } else {
            return Err(LINK_ERROR.into());
        }
        return journal.finish(r);
    }
    if revoke
        && !matches!(
            reply,
            LinkReply::Link {
                state: LinkState::Revoked,
                ..
            }
        )
    {
        return Err(LINK_ERROR.into());
    }
    remember(journal, r, reply)
}

pub(super) fn url(record: &Record, ip: Ipv4Addr) -> Result<String, String> {
    let expires = record.item.expires.ok_or(LINK_ERROR)?;
    if record.item.state != Some(LinkState::Active) || expires <= now()? {
        return Err("Ссылка больше не действует.".into());
    }
    Ok(format!(
        "https://{ip}:8443/{}",
        record.snapshot.fragment(expires).expose_secret()
    ))
}

async fn act(target: &Target, journal: &Journal, action: Action) -> Result<Option<String>, String> {
    if let Action::List = action {
        return Ok(None);
    }
    if let Action::Forget { id } = action {
        journal.forget(id)?;
        return Ok(None);
    }
    let ip = endpoint(target)?;
    let report = remote(target, ip, Operation::Inspect, INSTALLER, vec![], None).await?;
    if let Action::Revoke { id } | Action::Check { id } = action {
        // Revocation must still work when the public HTTPS path fails.
        let mut entry = journal.read(id)?;
        if entry.item.instance != report.instance {
            return Err(CHANGED.into());
        }
        refresh(
            target,
            journal,
            &mut entry,
            matches!(action, Action::Revoke { .. }),
        )
        .await?;
        return Ok(None);
    }
    let (true, Some(status)) = health(target, ip, &report).await else {
        return Err(OFFLINE.into());
    };
    if report.version != VERSION {
        return Err(OFFLINE.into());
    }
    let copying = matches!(action, Action::Copy { .. });
    let record = match action {
        Action::Create { file, service } if fingerprint(target, &report) == service => {
            create(target, journal, file, report.instance.clone()).await?
        }
        Action::Resume { id } | Action::Copy { id } => journal.read(id)?,
        _ => return Err(CHANGED.into()),
    };
    if record.item.instance != report.instance {
        return Err(CHANGED.into());
    }
    if copying {
        let mut checked = record;
        refresh(target, journal, &mut checked, false).await?;
        return url(&checked, ip).map(Some);
    }
    publish(target, journal, record, status).await?;
    Ok(None)
}

#[tauri::command]
pub(crate) async fn share_links(server_id: String, action: Action) -> Result<ResultView, String> {
    let target = credentials(&server_id)?;
    let endpoint = target.clone();
    let access = ssh_drive::access(&target).await?;
    let journal =
        tauri::async_runtime::spawn_blocking(move || Journal::open(&endpoint, access.key()?))
            .await
            .map_err(|_| LOCAL_FILE)??;
    let url = act(&target, &journal, action).await?;
    let (items, unreadable) = tauri::async_runtime::spawn_blocking(move || journal.list())
        .await
        .map_err(|_| LOCAL_FILE)??;
    Ok(ResultView {
        items,
        unreadable,
        url,
    })
}
