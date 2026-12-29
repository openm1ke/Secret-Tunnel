//! A single atomic authorized_keys edit both consumes the invitation and grants
//! access. A forced command always re-reads the entry, including on an existing
//! SSH connection. No client-supplied command is evaluated by a shell.
use base64::{engine::general_purpose::STANDARD, Engine};
use secret_tunnel_mux::agent::{self, devices::*};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

mod control;
mod delegation;
mod installation;
const MAX_KEYS: u64 = 1024 * 1024;
const RELAY_MARK: &str = " st-relay-v1:";
const MARK: &str = " st-device-v1:";
fn deny() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "Device access denied")
}
fn require(ok: bool) -> io::Result<()> {
    if !ok {
        return Err(deny());
    }
    Ok(())
}
fn now() -> io::Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| deny())?
        .as_secs())
}
fn id() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn utc(seconds: u64) -> io::Result<String> {
    let raw: libc::time_t = seconds.try_into().map_err(|_| deny())?;
    let mut tm = std::mem::MaybeUninit::uninit();
    // gmtime_r writes into our own buffer and returns null for unrepresentable dates.
    unsafe {
        require(!libc::gmtime_r(&raw, tm.as_mut_ptr()).is_null())?;
        let t = tm.assume_init();
        Ok(format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}Z",
            t.tm_year + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec
        ))
    }
}
fn blob(public: &str) -> io::Result<&str> {
    let b = public.strip_prefix("ssh-ed25519 ").ok_or_else(deny)?;
    require(b.len() == 68)?;
    let bytes = STANDARD.decode(b).map_err(|_| deny())?;
    require(bytes.len() == 51 && bytes.starts_with(b"\0\0\0\x0bssh-ed25519\0\0\0\x20"))?;
    Ok(b)
}
fn line(d: &Device, public: &str) -> io::Result<String> {
    blob(public)?;
    require(valid_id(&d.id) && d.access.valid())?;
    if let Some(t) = &d.relay {
        require(t.valid() && d.access.tunnel && !d.access.files)?;
    }
    let mark = if d.relay.is_some() { RELAY_MARK } else { MARK };
    require(d.setup_until.is_none() || (d.relay.is_some() && d.expires.is_none()))?;
    let (kind, expiry) = match d.expires {
        Some(until) => ("invite", format!("expiry-time=\"{}\",", utc(until)?)),
        None => (
            "active",
            match d.setup_until {
                Some(until) => format!("expiry-time=\"{}\",", utc(until)?),
                None => String::new(),
            },
        ),
    };
    Ok(format!(
        r#"restrict,{expiry}command="exec \"$HOME/.local/bin/secret-tunnel-agent\" --device-v1 {kind} {}" {public}{mark}{}"#,
        d.id,
        serde_json::to_string(d)?
    ))
}
struct Entry<'a> {
    device: Device,
    raw: &'a str,
}
fn entries(text: &str) -> io::Result<Vec<Entry<'_>>> {
    let mut entries: Vec<Entry<'_>> = Vec::new();
    for raw in text.split_terminator('\n') {
        if !raw.starts_with("restrict,") || !(raw.contains(MARK) || raw.contains(RELAY_MARK)) {
            continue;
        }
        let (part, meta) = raw
            .split_once(MARK)
            .or_else(|| raw.split_once(RELAY_MARK))
            .ok_or_else(deny)?;
        let d: Device = serde_json::from_str(meta).map_err(|_| deny())?;
        let public = part.rsplit_once("\" ").ok_or_else(deny)?.1;
        require(line(&d, public)? == raw && !entries.iter().any(|e| e.device.id == d.id))?;
        let encoded = blob(public)?;
        require(text.matches(encoded).take(2).count() == 1)?;
        entries.push(Entry { device: d, raw });
        require(entries.len() <= LIMIT)?;
    }
    Ok(entries)
}
fn check_meta(m: &fs::Metadata) -> io::Result<()> {
    require(m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o022 == 0)
}
fn read(dir: &Path) -> io::Result<String> {
    let meta = dir.symlink_metadata()?;
    check_meta(&meta)?;
    require(meta.is_dir())?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("authorized_keys"))?;
    let meta = file.metadata()?;
    check_meta(&meta)?;
    require(meta.is_file() && meta.nlink() == 1 && meta.len() <= MAX_KEYS)?;
    let mut data = String::new();
    file.take(MAX_KEYS + 1).read_to_string(&mut data)?;
    require(data.len() as u64 <= MAX_KEYS && !data.contains('\0'))?;
    Ok(data)
}
fn replace(dir: &Path, original: &str, data: &str) -> io::Result<()> {
    require(data.len() as u64 <= MAX_KEYS)?;
    let path = dir.join(format!(".st-{}.tmp", id()?));
    let mut file = OpenOptions::new()
        .mode(0o600)
        .write(true)
        .create_new(true)
        .open(&path)?;
    let result = (|| {
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        require(read(dir)? == original)?;
        fs::rename(&path, dir.join("authorized_keys"))?;
        File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}
// Current Drive clients send this fixed script followed by an optional sealed
// envelope. Treat its bytes as a protocol header. Never start an interpreter
// or let a guest access the account owner's drive-key-v1.json.
const DRIVE_HEADER: &[u8] = include_bytes!("../../scripts/drive-key.py");
const ENVELOPE_LIMIT: usize = 2048;

fn drive_command() -> String {
    format!(
        r#"python3 -I -c 'import sys; exec(compile(sys.stdin.buffer.read({}),"drive-key","exec"))'"#,
        DRIVE_HEADER.len()
    )
}

fn binding_path(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join(format!(".st-drive-{id}.json"))
}

fn drive_binding(dir: &Path, id: &str, input: impl Read) -> io::Result<Vec<u8>> {
    // Read before taking the registry lock. A stalled client must never hold
    // up revocation. Check the current grant again under that same lock.
    let mut request = Vec::new();
    input
        .take((DRIVE_HEADER.len() + ENVELOPE_LIMIT + 1) as u64)
        .read_to_end(&mut request)?;
    let blob = request.strip_prefix(DRIVE_HEADER).ok_or_else(deny)?;
    require(blob.len() <= ENVELOPE_LIMIT && blob != b"none")?;
    let _guard = registry_lock(dir)?;
    require(active(dir, id)?.access.files)?;
    let path = binding_path(dir, id);
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound && blob.is_empty() => {
            return Ok(b"none".to_vec())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let tmp = dir.join(format!(".st-{}.tmp", self::id()?));
            let mut f = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)?;
            let result = (|| {
                f.write_all(blob)?;
                f.sync_all()?;
                fs::hard_link(&tmp, &path)
            })();
            fs::remove_file(tmp)?;
            result?;
            File::open(dir)?.sync_all()?;
            return Ok(blob.to_vec());
        }
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    check_meta(&meta)?;
    require(
        meta.is_file()
            && meta.nlink() == 1
            && meta.mode() & 0o077 == 0
            && (1..=ENVELOPE_LIMIT as u64).contains(&meta.len()),
    )?;
    let mut data = Vec::new();
    (&mut file)
        .take((ENVELOPE_LIMIT + 1) as u64)
        .read_to_end(&mut data)?;
    require(data.len() as u64 == meta.len() && data != b"none")?;
    Ok(data)
}

fn registry_lock(dir: &Path) -> io::Result<File> {
    let parent = dir.symlink_metadata()?;
    check_meta(&parent)?;
    require(parent.is_dir())?;
    let lock = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(".secret-tunnel-key-lock"))?;
    let meta = lock.metadata()?;
    check_meta(&meta)?;
    require(meta.is_file() && meta.nlink() == 1)?;
    lock.lock()?;
    Ok(lock)
}
fn transact(dir: &Path, request: Request, claimant: Option<&str>) -> io::Result<Vec<Device>> {
    transact_as(dir, request, claimant, None)
}
fn transact_as(
    dir: &Path,
    request: Request,
    claimant: Option<&str>,
    who: Option<&str>,
) -> io::Result<Vec<Device>> {
    let _guard = registry_lock(dir)?;
    let mut revoked_activity = None;

    let original = read(dir)?;
    let rows = entries(&original)?;
    let time = now()?;
    let actor = control::actor(&rows, who)?;
    if who.is_some() {
        require(matches!(
            request,
            Request::CheckDelegate
                | Request::DelegateRelay { .. }
                | Request::RemoveRelay { .. }
                | Request::Grant { .. }
                | Request::Limit { .. }
                | Request::Change { .. }
                | Request::Remove { .. }
                | Request::Revoke { .. }
        ))?;
    }
    let request = match request {
        Request::CheckDelegate => {
            delegation::master(actor)?;
            require(rows.len() < LIMIT)?;
            return Ok(vec![]);
        }
        Request::DelegateRelay {
            source,
            proof,
            id,
            name,
            public,
            target,
        } => {
            delegation::master(actor)?;
            delegation::consume(dir, &rows, &source, &proof, &id, &public, &target)?;
            Request::InviteRelay {
                id,
                name,
                public,
                target,
            }
        }
        other => other,
    };
    let mut role = Role::Guest;
    let mut hardware = String::new();
    let request = match request {
        Request::Grant {
            role: r,
            access,
            public,
        } => {
            role = r;
            Request::Invite { access, public }
        }
        Request::ClaimRole {
            id,
            public,
            role: r,
            hardware: info,
        } => {
            require(
                info.len() <= 160
                    && info
                        .chars()
                        .all(|c| c.is_alphanumeric() || " ._()-·/+".contains(c)),
            )?;
            hardware = info;
            role = r;
            Request::Claim { id, public }
        }
        other => other,
    };
    let mut remove = None;
    let mut add = None;
    match (request, claimant) {
        (Request::List, None) => return Ok(rows.into_iter().map(|e| e.device).collect()),
        (Request::Invite { access, public }, None) => {
            require(rows.len() < LIMIT && access.valid())?;
            let device = Device {
                id: id()?,
                policy: Some(control::policy(actor, role, &access, time)?),
                relay: None,
                setup_until: None,
                access,
                expires: Some(time + TTL),
            };
            add = Some((device, public));
        }
        (
            Request::InviteRelay {
                id,
                name,
                public,
                target,
            },
            None,
        ) => {
            require(
                rows.len() < LIMIT
                    && valid_id(&id)
                    && target.valid()
                    && !rows.iter().any(|r| r.device.id == id),
            )?;
            let access = Access {
                name,
                tunnel: true,
                files: false,
            };
            add = Some((
                Device {
                    id,
                    policy: Some(control::policy(actor, Role::Guest, &access, time)?),
                    access,
                    expires: Some(time + TTL),
                    relay: Some(target),
                    setup_until: None,
                },
                public,
            ));
        }
        (Request::RemoveRelay { id, target }, None) => {
            let Some(row) = rows.iter().find(|r| r.device.id == id) else {
                return Ok(Vec::new());
            };
            require(row.device.relay.as_ref() == Some(&target))?;
            if let Some(a) = actor {
                delegation::master(actor)?;
                require(
                    row.device
                        .policy
                        .as_ref()
                        .is_some_and(|p| !p.detached && p.issuer == a.id),
                )?;
            }
            revoked_activity = Some(activity_path(dir, &row.device.id));
            remove = Some(row.raw);
        }
        (
            op @ (Request::Revoke { .. }
            | Request::Limit { .. }
            | Request::Change { .. }
            | Request::Remove { .. }),
            None,
        ) => {
            return control::change(dir, &original, &rows, actor, op);
        }
        (Request::ConfirmRelay, Some(id)) => {
            let row = rows.iter().find(|r| r.device.id == id).ok_or_else(deny)?;
            require(
                row.device.relay.is_some()
                    && row.device.expires.is_none()
                    && row.device.setup_until.is_some_and(|t| t > time),
            )?;
            let mut device = row.device.clone();
            device.setup_until = None;
            let public = row
                .raw
                .split_once(RELAY_MARK)
                .and_then(|(head, _)| head.rsplit_once("\" "))
                .ok_or_else(deny)?
                .1;
            let updated = original.replacen(row.raw, &line(&device, public)?, 1);
            entries(&updated)?;
            replace(dir, &original, &updated)?;
            return Ok(vec![device]);
        }
        (Request::Claim { id, public }, Some(expected)) if id == expected => {
            let row = rows.iter().find(|r| r.device.id == id).ok_or_else(deny)?;
            require(
                row.device.expires.is_some_and(|until| time < until)
                    && control::role(&row.device) == role,
            )?;
            let mut policy = row.device.policy.clone().unwrap_or_default();
            policy.claimed = Some(time);
            policy.hardware = hardware;
            remove = Some(row.raw);
            add = Some((
                Device {
                    id,
                    policy: Some(policy),
                    setup_until: row.device.relay.as_ref().and(row.device.expires),
                    access: row.device.access.clone(),
                    relay: row.device.relay.clone(),
                    expires: None,
                },
                public,
            ));
        }
        _ => return Err(deny()),
    }
    let mut next: String = original
        .split_inclusive('\n')
        .filter(|s| Some(s.trim_end_matches('\n')) != remove)
        .collect();
    let mut reply = Vec::new();
    if let Some((device, public)) = add {
        require(!original.contains(blob(&public)?))?;
        if !next.is_empty() && !next.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(&line(&device, &public)?);
        next.push('\n');
        reply.push(device);
    }
    entries(&next)?;
    replace(dir, &original, &next)?;
    if let Some(path) = revoked_activity {
        let _ = fs::remove_file(path);
    }
    if let Some(d) = reply.first() {
        let (by, action) = if d.expires.is_some() {
            (who.unwrap_or("owner"), "invite")
        } else {
            (d.id.as_str(), "activate")
        };
        control::record(dir, by, action, d);
    }
    Ok(reply)
}

fn activity_path(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join(format!(".secret-tunnel-start-{id}"))
}

// Only the timestamp of the most recent service launch is kept. Never
// recreate a revoked marker from a session racing with removal.
#[cfg(test)]
fn record_start(dir: &Path, id: &str) -> io::Result<()> {
    require(valid_id(id))?;
    let _guard = registry_lock(dir)?;
    active(dir, id)?;
    marker(dir, id)?.set_modified(SystemTime::now())
}
fn marker(dir: &Path, id: &str) -> io::Result<File> {
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(activity_path(dir, id))?;
    let meta = file.metadata()?;
    check_meta(&meta)?;
    require(meta.is_file() && meta.nlink() == 1 && meta.len() == 0)?;
    Ok(file)
}

fn last_start(dir: &Path, d: &Device) -> Option<(String, u64)> {
    if d.expires.is_some() || !valid_id(&d.id) {
        return None;
    }
    let meta = activity_path(dir, &d.id).symlink_metadata().ok()?;
    check_meta(&meta).ok()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() != 0 {
        return None;
    }
    Some((
        d.id.clone(),
        meta.modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs(),
    ))
}

fn send(owner: bool, devices: Vec<Device>) -> io::Result<()> {
    send_list(owner, devices, None)
}

fn send_list(owner: bool, mut devices: Vec<Device>, activity: Option<&Path>) -> io::Result<()> {
    for d in &mut devices {
        d.policy = None;
    }
    respond(owner, devices, activity)
}
fn respond(owner: bool, devices: Vec<Device>, activity: Option<&Path>) -> io::Result<()> {
    let last_started = activity
        .into_iter()
        .flat_map(|dir| devices.iter().filter_map(move |d| last_start(dir, d)))
        .collect();
    println!(
        "{}",
        serde_json::to_string(&Reply {
            version: 1,
            owner,
            dashboard: None,
            last_started,
            devices
        })?
    );
    Ok(())
}
fn request() -> io::Result<Request> {
    let mut data = Vec::new();
    io::stdin().take(4097).read_to_end(&mut data)?;
    require(data.len() <= 4096)?;
    serde_json::from_slice(&data).map_err(|_| deny())
}
fn active(dir: &Path, id: &str) -> io::Result<Device> {
    let data = read(dir)?;
    let time = now()?;
    entries(&data)?
        .into_iter()
        .map(|e| e.device)
        .find(|d| {
            d.id == id
                && !control::paused(d)
                && d.expires.is_none()
                && d.setup_until.is_none_or(|t| time < t)
        })
        .ok_or_else(deny)
}
fn allowed(access: &Access, original: &str) -> io::Result<Vec<String>> {
    if access.files && original == r#""$HOME/.local/bin/secret-tunnel-agent" --file-stdio-v1"# {
        return Ok(vec!["--file-stdio-v1".into()]);
    }
    require(access.tunnel)?;
    if original == agent::QUERY_COMMAND {
        return Ok(vec!["--capabilities".into()]);
    }
    for base in [
        agent::START_COMMAND,
        agent::DIAGNOSTICS_COMMAND,
        agent::FLOW_CONTROL_COMMAND,
        agent::UDP_CONFIG_COMMAND,
        agent::QOS_COMMAND,
    ] {
        for elastic in [false, true] {
            let command = agent::command(base, elastic);
            if original == command || original == format!("{command} {}", agent::DNS_CONFIG_FLAG) {
                return Ok(original
                    .split_ascii_whitespace()
                    .skip(2)
                    .map(str::to_owned)
                    .collect());
            }
        }
    }
    Err(deny())
}
pub(crate) fn dispatch(args: &[String]) -> io::Result<Option<Vec<String>>> {
    let dir = std::path::PathBuf::from(std::env::var_os("HOME").ok_or_else(deny)?).join(".ssh");
    if args == ["--devices-v1"] {
        let request = request()?;
        if matches!(request, Request::Registry) {
            println!(
                "{}",
                serde_json::to_string(&control::registry(&dir, None)?)?
            );
        } else if matches!(request, Request::Grant { .. }) {
            respond(true, transact(&dir, request, None)?, None)?;
        } else if matches!(request, Request::CheckRelay) {
            // Capability check before any invitations are issued.
            require(transact(&dir, Request::List, None)?.len() < LIMIT)?;
            send(true, Vec::new())?;
        } else if matches!(request, Request::List) {
            // Legacy clients cannot represent a fixed relay grant.
            let mut rows = transact(&dir, Request::List, None)?;
            rows.retain(|d| d.relay.is_none());
            send(true, rows)?;
        } else if matches!(request, Request::ListWithActivity) {
            send_list(true, transact(&dir, Request::List, None)?, Some(&dir))?;
        } else {
            send(true, transact(&dir, request, None)?)?;
        }
        return Ok(None);
    }
    let [_, kind, id] = args else {
        return Err(deny());
    };
    require(valid_id(id))?;
    let original = std::env::var("SSH_ORIGINAL_COMMAND").map_err(|_| deny())?;
    if kind == "invite" && original == CLAIM {
        let op = request()?;
        let extended = matches!(op, Request::ClaimRole { .. });
        require(matches!(
            op,
            Request::ClaimRole { .. } | Request::Claim { .. }
        ))?;
        let rows = transact(&dir, op, Some(id))?;
        if extended {
            respond(false, rows, None)?
        } else {
            send(false, rows)?
        }
        return Ok(None);
    }
    require(kind == "active")?;
    let device = active(&dir, id)?;
    if original == WHO || original == MANAGE {
        match (original.as_str(), request()?) {
            (
                WHO,
                Request::RelayProof {
                    target,
                    id: child,
                    public,
                },
            ) => {
                let proof = delegation::issue(&dir, id, &child, &public, &target)?;
                println!("{}", serde_json::json!({"source": id, "proof": proof}));
                return Ok(None);
            }
            (WHO | MANAGE, Request::LinkInstallation { key, signature }) => {
                installation::link(&dir, id, &key, &signature)?;
                return respond(false, vec![device], None).map(|_| None);
            }
            (WHO, Request::Inspect) => return respond(false, vec![device], None).map(|_| None),
            (MANAGE, Request::Registry) => {
                println!(
                    "{}",
                    serde_json::to_string(&control::registry(&dir, Some(id))?)?
                );
                return Ok(None);
            }
            (
                MANAGE,
                op @ (Request::CheckDelegate
                | Request::DelegateRelay { .. }
                | Request::RemoveRelay { .. }
                | Request::Grant { .. }
                | Request::Limit { .. }
                | Request::Change { .. }
                | Request::Remove { .. }
                | Request::Revoke { .. }),
            ) => {
                respond(true, transact_as(&dir, op, None, Some(id))?, None)?;
                return Ok(None);
            }
            (WHO, Request::ConfirmRelay) if device.relay.is_some() => {
                send(false, transact(&dir, Request::ConfirmRelay, Some(id))?)?;
                return Ok(None);
            }
            (MANAGE, Request::ListWithActivity) => {
                send_list(false, vec![device], Some(&dir))?;
                return Ok(None);
            }
            (WHO, Request::Who) | (MANAGE, Request::List) => {}
            _ => return Err(deny()),
        }
        send(false, vec![device])?;
        return Ok(None);
    }
    if let Some(target) = device.relay.clone() {
        require(original == RELAY)?;
        watch(dir.clone(), device)?;
        forward(target)?;
        return Ok(None);
    }
    if device.access.files && original == drive_command() {
        let data = drive_binding(&dir, id, io::stdin().lock())?;
        io::stdout().write_all(&data)?;
        return Ok(None);
    }
    let flags = allowed(&device.access, &original)?;
    // Capability checks and listing devices are not service launches.
    if original != agent::QUERY_COMMAND {
        watch(dir, device)?;
    }
    Ok(Some(flags))
}

// The peer never supplies a destination. Delegation preserves the exact destination approved by the owner.
fn forward(target: Target) -> io::Result<()> {
    use std::net::{Shutdown, TcpStream, ToSocketAddrs};
    let socket = (target.host.as_str(), target.port)
        .to_socket_addrs()?
        .take(4)
        .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(5)).ok())
        .ok_or_else(deny)?;
    socket.set_nodelay(true)?;
    let mut write = socket.try_clone()?;
    std::thread::Builder::new()
        .name("relay-upload".into())
        .spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut write);
            let _ = write.shutdown(Shutdown::Write);
        })?;
    // stdout is line buffered. Flush binary SSH frames immediately.
    relay_download(socket, io::stdout().lock())
}

fn relay_download(mut socket: std::net::TcpStream, mut output: impl Write) -> io::Result<()> {
    let mut buffer = [0; 32768];
    loop {
        let n = socket.read(&mut buffer)?;
        if n == 0 {
            return Ok(());
        }
        // The next sshd can hold a short reply behind an unacknowledged
        // segment. Linux resets QUICKACK, so renew it after data arrives,
        // before stdout can block. An unsupported hint must not drop data.
        #[cfg(target_os = "linux")]
        {
            use std::os::linux::net::TcpStreamExt;
            let _ = socket.set_quickack(true);
        }
        output.write_all(&buffer[..n])?;
        output.flush()?;
    }
}
fn watch(dir: std::path::PathBuf, device: Device) -> io::Result<()> {
    let lease = control::serving(&dir, &device)?;
    // A long-lived STMUX or Drive channel must also lose access after revocation.
    std::thread::Builder::new()
        .name("device-access".into())
        .spawn(move || loop {
            let _keep_alive = &lease;
            std::thread::sleep(Duration::from_secs(2));
            // Transferring custody must not interrupt an unrelated service.
            if !active(&dir, &device.id).is_ok_and(|current| {
                current.access == device.access
                    && current.relay == device.relay
                    && current.policy.as_ref().map_or(0, |p| p.session)
                        == device.policy.as_ref().map_or(0, |p| p.session)
            }) {
                std::process::exit(77);
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn relay_flushes_each_reply_and_preserves_the_upload_half() {
        use std::net::{Shutdown, TcpListener, TcpStream};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (socket, _) = listener.accept().unwrap();
        let timeout = Some(Duration::from_secs(5));
        peer.set_read_timeout(timeout).unwrap();
        socket.set_read_timeout(timeout).unwrap();
        let mut upload = socket.try_clone().unwrap();
        let worker = std::thread::spawn(move || {
            let mut sink = io::BufWriter::new(socket.try_clone().unwrap());
            relay_download(socket, &mut sink).unwrap();
        });
        for data in [&[0, 255, 1], b"abc"] {
            peer.write_all(data).unwrap();
            let mut reply = [0; 3];
            peer.read_exact(&mut reply).unwrap();
            assert_eq!(&reply, data);
        }
        peer.shutdown(Shutdown::Write).unwrap();
        worker.join().unwrap();
        upload.write_all(b"x").unwrap();
        let mut last = [0];
        peer.read_exact(&mut last).unwrap();
        assert_eq!(&last, b"x");
    }

    fn key(value: u8) -> String {
        let mut b = b"\0\0\0\x0bssh-ed25519\0\0\0\x20".to_vec();
        b.extend([value; 32]);
        format!("ssh-ed25519 {}", STANDARD.encode(b))
    }
    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(
            dir.path().join("authorized_keys"),
            format!("# owner\n{} existing\n", key(1)),
        )
        .unwrap();
        dir
    }
    fn invite(dir: &Path, n: u8) -> Device {
        transact(
            dir,
            Request::Invite {
                access: Access {
                    name: format!("Телефон {n}"),
                    tunnel: true,
                    files: false,
                },
                public: key(n),
            },
            None,
        )
        .unwrap()
        .remove(0)
    }
    fn claim(dir: &Path, d: &Device, n: u8) -> io::Result<Vec<Device>> {
        transact(
            dir,
            Request::Claim {
                id: d.id.clone(),
                public: key(n),
            },
            Some(&d.id),
        )
    }
    #[test]
    fn delegated_relay_needs_both_credentials_and_preserves_target() {
        let home = fixture();
        let dir = home.path();
        let master = transact(
            dir,
            Request::Grant {
                access: Access {
                    name: "Master".into(),
                    tunnel: true,
                    files: false,
                },
                public: key(41),
                role: Role::Master,
            },
            None,
        )
        .unwrap()
        .remove(0);
        transact(
            dir,
            Request::ClaimRole {
                id: master.id.clone(),
                public: key(42),
                role: Role::Master,
                hardware: String::new(),
            },
            Some(&master.id),
        )
        .unwrap();
        let guest = invite(dir, 43);
        claim(dir, &guest, 44).unwrap();
        let source = id().unwrap();
        let target = Target {
            host: "example.org".into(),
            port: 22,
        };
        let relay = transact(
            dir,
            Request::InviteRelay {
                id: source.clone(),
                name: "relay".into(),
                public: key(45),
                target: target.clone(),
            },
            None,
        )
        .unwrap()
        .remove(0);
        claim(dir, &relay, 46).unwrap();
        let child = id().unwrap();
        let proof = || delegation::issue(dir, &source, &child, &key(47), &target);
        assert!(proof().is_err());
        transact(dir, Request::ConfirmRelay, Some(&source)).unwrap();
        let token = proof().unwrap();
        let grant = |port, public| Request::DelegateRelay {
            source: source.clone(),
            proof: token.clone(),
            id: child.clone(),
            public,
            name: "TV".into(),
            target: Target {
                port,
                ..target.clone()
            },
        };
        let act = |who: &str, op| transact_as(dir, op, None, Some(who));
        for who in [&source, &guest.id] {
            assert!(act(who, grant(22, key(47))).is_err());
        }
        assert!(act(&master.id, grant(23, key(47))).is_err());
        assert!(act(&master.id, grant(22, key(48))).is_err());
        let remove = |id: &str| Request::RemoveRelay {
            id: id.into(),
            target: target.clone(),
        };
        assert!(act(&master.id, remove(&source)).is_err());
        let issued = act(&master.id, grant(22, key(47))).unwrap().remove(0);
        assert_eq!(issued.policy.unwrap().issuer, master.id);
        act(&master.id, remove(&child)).unwrap();
        assert!(act(&master.id, grant(22, key(47))).is_err());
        let _ = proof().unwrap();
        transact(
            dir,
            Request::Change {
                id: master.id.clone(),
                paused: true,
                revision: 0,
                affected: 0,
            },
            None,
        )
        .unwrap();
        assert!(act(&master.id, Request::CheckDelegate).is_err());
    }
    #[test]
    fn restrict_both_permissions_but_never_restore_by_editing() {
        let home = fixture();
        let dir = home.path();
        for (index, tunnel) in [true, false].into_iter().enumerate() {
            let n = (index * 2 + 10) as u8;
            let issued = transact(
                dir,
                Request::Grant {
                    access: Access {
                        name: "Family".into(),
                        tunnel: true,
                        files: true,
                    },
                    public: key(n),
                    role: Role::Guest,
                },
                None,
            )
            .unwrap()
            .remove(0);
            let d = claim(dir, &issued, n + 1).unwrap().remove(0);
            let grant = |keep, revision| Request::Limit {
                id: d.id.clone(),
                tunnel: keep,
                revision,
            };
            assert!(transact_as(dir, grant(tunnel, 0), None, Some(&d.id)).is_err());
            transact(dir, grant(tunnel, 0), None).unwrap();
            let rights = active(dir, &d.id).unwrap().access;
            assert_eq!((rights.tunnel, rights.files), (tunnel, !tunnel));
            assert!(transact(dir, grant(!tunnel, 1), None).is_err());
            assert!(transact(dir, grant(tunnel, 0), None).is_err());
        }
    }

    #[test]
    fn leases_track_parallel_channels_and_survive_single_disconnect() {
        let home = fixture();
        let dir = home.path();
        let pending = invite(dir, 2);
        let d = claim(dir, &pending, 3).unwrap().remove(0);
        let online = || {
            control::registry(dir, None)
                .unwrap()
                .dashboard
                .unwrap()
                .states[&d.id]
                .online
        };
        assert_eq!(online(), Some(false));
        let a = control::serving(dir, &d).unwrap();
        let b = control::serving(dir, &d).unwrap();
        assert_eq!(online(), Some(true));
        drop(a);
        assert_eq!(online(), Some(true));
        drop(b);
        assert_eq!(online(), Some(false));
    }

    #[test]
    fn activity_belongs_to_one_grant_and_expires_on_revoke() {
        let home = fixture();
        let dir = home.path();
        let a = invite(dir, 2);
        let b = invite(dir, 3);
        assert!(record_start(dir, &a.id).is_err());
        let d = claim(dir, &a, 4).unwrap().remove(0);
        let other = claim(dir, &b, 5).unwrap().remove(0);
        record_start(dir, &a.id).unwrap();
        assert!(last_start(dir, &d).is_some());
        assert!(last_start(dir, &other).is_none());
        let marker = activity_path(dir, &other.id);
        std::os::unix::fs::symlink(dir.join("authorized_keys"), marker).unwrap();
        assert!(record_start(dir, &other.id).is_err());
        assert!(last_start(dir, &other).is_none());
        transact(
            dir,
            Request::Revoke {
                id: a.id.clone(),
                pending: false,
            },
            None,
        )
        .unwrap();
        assert!(record_start(dir, &a.id).is_err());
        assert!(last_start(dir, &d).is_none());
    }
    #[test]
    fn incomplete_relay_expires_and_cannot_be_promoted() {
        let home = fixture();
        let dir = home.path();
        let id = id().unwrap();
        let target = Target {
            host: "127.0.0.1".into(),
            port: 2222,
        };
        let pending = transact(
            dir,
            Request::InviteRelay {
                id: id.clone(),
                name: "TV".into(),
                public: key(2),
                target: target.clone(),
            },
            None,
        )
        .unwrap()
        .remove(0);
        let mut d = claim(dir, &pending, 3).unwrap().remove(0);
        assert_eq!(d.setup_until, pending.expires);
        assert!(transact(
            dir,
            Request::RemoveRelay {
                id: id.clone(),
                target: Target {
                    port: 22,
                    ..target.clone()
                }
            },
            None
        )
        .is_err());
        let original = read(dir).unwrap();
        let current = line(&d, &key(3)).unwrap();
        d.setup_until = Some(now().unwrap() - 1);
        replace(
            dir,
            &original,
            &original.replace(&current, &line(&d, &key(3)).unwrap()),
        )
        .unwrap();
        assert!(active(dir, &id).is_err());
        assert!(transact(dir, Request::ConfirmRelay, Some(&id)).is_err());
        transact(dir, Request::RemoveRelay { id, target }, None).unwrap();
    }
    #[test]
    fn installation_requires_its_own_signature_for_each_active_grant() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let folder = fixture();
        let dir = folder.path();
        let a = invite(dir, 2);
        let b = invite(dir, 3);
        let sign = |seed, id: &str, ssh| {
            let pair = Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap();
            let message = installation_message(id, blob(&key(ssh)).unwrap());
            (
                STANDARD.encode(pair.public_key()),
                STANDARD.encode(pair.sign(message.as_bytes())),
            )
        };
        let (card, sig) = sign(1, &a.id, 4);
        assert!(installation::link(dir, &a.id, &card, &sig).is_err());
        claim(dir, &a, 4).unwrap();
        claim(dir, &b, 5).unwrap();
        let before = read(dir).unwrap();
        let (other, other_sig) = sign(2, &a.id, 4);
        assert!(installation::link(dir, &a.id, &card, &other_sig).is_err());
        assert!(installation::link(dir, &a.id, &card, &sign(1, &a.id, 5).1).is_err());
        installation::link(dir, &a.id, &card, &sig).unwrap();
        installation::link(dir, &a.id, &card, &sig).unwrap();
        assert!(installation::link(dir, &a.id, &other, &other_sig).is_err());
        assert!(installation::link(dir, &b.id, &card, &sig).is_err());
        assert_eq!(read(dir).unwrap(), before);
        let state = control::registry(dir, None)
            .unwrap()
            .dashboard
            .unwrap()
            .states;
        assert_eq!(state[&a.id].installation.as_ref(), Some(&card));
        assert!(state[&b.id].installation.is_none());
    }

    #[test]
    fn one_use_and_independent_revocation() {
        let folder = fixture();
        let dir = folder.path();
        let initial = read(dir).unwrap();
        let a = invite(dir, 2);
        let b = invite(dir, 3);
        let pending = read(dir).unwrap();
        assert!(pending.contains("expiry-time="));
        assert!(active(dir, &a.id).is_err());
        assert!(claim(dir, &a, 1).is_err());
        assert!(claim(dir, &a, 2).is_err());
        assert_eq!(read(dir).unwrap(), pending);
        claim(dir, &b, 4).unwrap();
        let winners = std::thread::scope(|s| {
            let workers: Vec<_> = (5..13)
                .map(|n| {
                    s.spawn({
                        let a = &a;
                        move || claim(dir, a, n).is_ok()
                    })
                })
                .collect();
            workers
                .into_iter()
                .filter_map(|w| w.join().ok())
                .filter(|v| *v)
                .count()
        });
        assert_eq!(winners, 1);
        assert!(claim(dir, &a, 13).is_err());
        assert!(active(dir, &a.id).is_ok());
        assert!(transact(
            dir,
            Request::Revoke {
                id: a.id.clone(),
                pending: true
            },
            None
        )
        .is_err());
        transact(
            dir,
            Request::Revoke {
                id: a.id.clone(),
                pending: false,
            },
            None,
        )
        .unwrap();
        assert!(active(dir, &a.id).is_err());
        assert_eq!(active(dir, &b.id).unwrap().access, b.access);
        transact(
            dir,
            Request::Revoke {
                id: b.id,
                pending: false,
            },
            None,
        )
        .unwrap();
        assert_eq!(read(dir).unwrap(), initial);
    }
    #[test]
    fn expiry_cancel_and_untrusted_inputs_fail_closed() {
        let folder = fixture();
        let dir = folder.path();
        let d = invite(dir, 2);
        let mut expired = d.clone();
        expired.expires = Some(now().unwrap() - 1);
        let data = read(dir).unwrap().replace(
            &line(&d, &key(2)).unwrap(),
            &line(&expired, &key(2)).unwrap(),
        );
        fs::write(dir.join("authorized_keys"), &data).unwrap();
        assert!(claim(dir, &d, 3).is_err());
        assert!(transact(dir, Request::List, Some(&d.id)).is_err());
        assert!(transact(
            dir,
            Request::Invite {
                access: d.access.clone(),
                public: format!("{}\n{}", key(4), key(5))
            },
            None
        )
        .is_err());
        assert_eq!(read(dir).unwrap(), data);
        transact(
            dir,
            Request::Revoke {
                id: d.id.clone(),
                pending: true,
            },
            None,
        )
        .unwrap();
        assert!(claim(dir, &d, 4).is_err());
        let keys = dir.join("authorized_keys");
        fs::rename(&keys, dir.join("owner")).unwrap();
        std::os::unix::fs::symlink("owner", keys).unwrap();
        assert!(read(dir).is_err());
    }
    #[test]
    fn drive_binding_is_private_immutable_and_requires_a_current_file_grant() {
        let home = fixture();
        let dir = home.path();
        let owner = dir.join("drive-key-v1.json");
        fs::write(&owner, b"owner binding").unwrap();
        let first = invite(dir, 2);
        claim(dir, &first, 3).unwrap();
        assert!(drive_binding(dir, &first.id, DRIVE_HEADER).is_err());
        let grant = |n| {
            let d = transact(
                dir,
                Request::Invite {
                    access: Access {
                        name: format!("Drive {n}"),
                        tunnel: false,
                        files: true,
                    },
                    public: key(n),
                },
                None,
            )
            .unwrap()
            .remove(0);
            claim(dir, &d, n + 1).unwrap();
            d.id
        };
        let a = grant(4);
        let b = grant(6);
        for id in [&a, &b] {
            assert_eq!(drive_binding(dir, id, DRIVE_HEADER).unwrap(), b"none");
            let mut changed = DRIVE_HEADER.to_vec();
            changed[0] ^= 1;
            assert!(drive_binding(dir, id, &changed[..]).is_err());
            let large = [DRIVE_HEADER, &[1; ENVELOPE_LIMIT + 1]].concat();
            assert!(drive_binding(dir, id, &large[..]).is_err());
            let write = [DRIVE_HEADER, id.as_bytes()].concat();
            assert_eq!(drive_binding(dir, id, &write[..]).unwrap(), id.as_bytes());
            let replace = [DRIVE_HEADER, b"replacement"].concat();
            assert_eq!(drive_binding(dir, id, &replace[..]).unwrap(), id.as_bytes());
        }
        transact(
            dir,
            Request::Revoke {
                id: a.clone(),
                pending: false,
            },
            None,
        )
        .unwrap();
        assert!(!binding_path(dir, &a).exists());
        assert!(drive_binding(dir, &a, DRIVE_HEADER).is_err());
        assert_eq!(drive_binding(dir, &b, DRIVE_HEADER).unwrap(), b.as_bytes());
        fs::remove_file(binding_path(dir, &b)).unwrap();
        std::os::unix::fs::symlink(&owner, binding_path(dir, &b)).unwrap();
        assert!(drive_binding(dir, &b, DRIVE_HEADER).is_err());
        assert_eq!(fs::read(owner).unwrap(), b"owner binding");
    }

    #[test]
    fn only_exact_granted_services_are_allowed() {
        let mut a = Access {
            name: "TV".into(),
            tunnel: true,
            files: false,
        };
        let files = r#""$HOME/.local/bin/secret-tunnel-agent" --file-stdio-v1"#;
        for (tunnel, drive) in [(true, false), (false, true), (true, true)] {
            a.tunnel = tunnel;
            a.files = drive;
            assert_eq!(allowed(&a, files).is_ok(), drive);
            assert_eq!(allowed(&a, agent::QUERY_COMMAND).is_ok(), tunnel);
            let current = format!(
                "{} {}",
                agent::command(agent::QOS_COMMAND, true),
                agent::DNS_CONFIG_FLAG
            );
            assert_eq!(allowed(&a, &current).is_ok(), tunnel);
            if tunnel {
                assert_eq!(
                    allowed(&a, &current).unwrap(),
                    ["--stdio-v3-qos", "--elastic-tcp", "--dns-config"]
                );
            }
            for invalid in [
                "",
                "sh",
                "sftp",
                MANAGE,
                CLAIM,
                &format!("{current} --other"),
            ] {
                assert!(allowed(&a, invalid).is_err());
            }
        }
    }
}
