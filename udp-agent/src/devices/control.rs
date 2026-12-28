//! All authority comes from the forced SSH command. Never trust an actor,
//! parent or role supplied by the UI. Recheck under the registry write lock.
use super::*;

pub(super) fn role(d: &Device) -> Role {
    d.policy.as_ref().map(|p| p.role).unwrap_or_default()
}
pub(super) fn paused(d: &Device) -> bool {
    d.policy.as_ref().is_some_and(|p| p.paused)
}
fn child(d: &Device, parent: &str) -> bool {
    d.policy
        .as_ref()
        .is_some_and(|p| !p.detached && p.issuer == parent)
}
fn manages(actor: Option<&Device>, d: &Device) -> bool {
    match actor {
        None => true,
        Some(a)
            if a.id == d.id
                || a.relay.is_some()
                || d.relay.is_some()
                || role(d) == Role::Master =>
        {
            false
        }
        Some(a) => match role(a) {
            Role::Master => true,
            Role::Manager => role(d) == Role::Guest && child(d, &a.id),
            Role::Guest => false,
        },
    }
}
fn count(rows: &[Entry], id: &str) -> usize {
    rows.iter().filter(|r| child(&r.device, id)).count()
}
pub(super) fn actor<'a>(rows: &'a [Entry], who: Option<&str>) -> io::Result<Option<&'a Device>> {
    who.map(|id| {
        rows.iter()
            .map(|r| &r.device)
            .find(|d| d.id == id && d.expires.is_none() && d.setup_until.is_none() && !paused(d))
            .ok_or_else(deny)
    })
    .transpose()
}
pub(super) fn policy(
    actor: Option<&Device>,
    role_requested: Role,
    access: &Access,
    time: u64,
) -> io::Result<Policy> {
    if let Some(a) = actor {
        require(
            a.relay.is_none()
                && role_requested != Role::Master
                && (role(a) == Role::Master
                    || (role(a) == Role::Manager
                        && role_requested == Role::Guest
                        && (!access.files || a.access.files)
                        && (!access.tunnel || a.access.tunnel))),
        )?;
    }
    Ok(Policy {
        role: role_requested,
        issuer: actor.map_or("owner", |a| &a.id).into(),
        issuer_name: actor.map(|a| a.access.name.clone()).unwrap_or_default(),
        created: time,
        ..Policy::default()
    })
}

fn rewrite(row: &Entry, mut edit: impl FnMut(&mut Policy)) -> io::Result<String> {
    let mut d = row.device.clone();
    let p = d.policy.get_or_insert_with(Default::default);
    p.revision = p.revision.checked_add(1).ok_or_else(deny)?;
    edit(p);
    let public = row
        .raw
        .split_once(MARK)
        .or_else(|| row.raw.split_once(RELAY_MARK))
        .and_then(|(head, _)| head.rsplit_once("\" "))
        .ok_or_else(deny)?
        .1;
    line(&d, public)
}

pub(super) fn change(
    dir: &Path,
    original: &str,
    rows: &[Entry],
    actor: Option<&Device>,
    request: Request,
) -> io::Result<Vec<Device>> {
    if let Request::Limit {
        id,
        tunnel,
        revision,
    } = request
    {
        let row = rows.iter().find(|r| r.device.id == id).ok_or_else(deny)?;
        let d = &row.device;
        require(
            manages(actor, d)
                && role(d) == Role::Guest
                && d.expires.is_none()
                && d.access.tunnel
                && d.access.files
                && d.policy.as_ref().map_or(0, |p| p.revision) == revision,
        )?;
        let mut device = d.clone();
        device.access.tunnel = tunnel;
        device.access.files = !tunnel;
        let revised = Entry {
            raw: row.raw,
            device,
        };
        let line = rewrite(&revised, |p| p.session = p.revision)?;
        let next = original.replacen(row.raw, &line, 1);
        entries(&next)?;
        replace(dir, original, &next)?;
        record(
            dir,
            actor.map_or("owner", |a| &a.id),
            if tunnel { "tunnel" } else { "files" },
            d,
        );
        return Ok(vec![]);
    }
    let (id, paused_to, pending, expected) = match request {
        Request::Change {
            id,
            paused,
            revision,
            affected,
        } => (id, Some(paused), false, Some((revision, affected))),
        Request::Remove {
            id,
            revision,
            affected,
        } => (id, None, false, Some((revision, affected))),
        Request::Revoke { id, pending } => (id, None, pending, None),
        _ => return Err(deny()),
    };
    let target = &rows
        .iter()
        .find(|r| r.device.id == id)
        .ok_or_else(deny)?
        .device;
    require(
        manages(actor, target)
            && pending == target.expires.is_some()
            && target.setup_until.is_none_or(|_| paused_to.is_none()),
    )?;
    let affected = count(rows, &id);
    if let Some((revision, total)) = expected {
        require(target.policy.as_ref().map_or(0, |p| p.revision) == revision && total == affected)?;
    } else {
        // A legacy client cannot show the effects of revoking a delegated role.
        require(pending || (role(target) == Role::Guest && affected == 0))?;
    }
    if let Some(value) = paused_to {
        require(value != paused(target))?;
    }
    let mut next = String::new();
    for raw in original.split_inclusive('\n') {
        let Some(row) = rows.iter().find(|r| r.raw == raw.trim_end_matches('\n')) else {
            next.push_str(raw);
            continue;
        };
        if row.device.id == id {
            if let Some(value) = paused_to {
                next.push_str(&rewrite(row, |p| {
                    p.paused = value;
                    p.session = p.revision
                })?);
                next.push('\n');
            }
        } else if child(&row.device, &id) {
            // Preserve the original issuer for display, permanently surrender custody.
            next.push_str(&rewrite(row, |p| p.detached = true)?);
            next.push('\n');
        } else {
            next.push_str(raw);
        }
    }
    entries(&next)?;
    replace(dir, original, &next)?;
    if paused_to.is_none() {
        let _ = fs::remove_file(activity_path(dir, &id));
        let _ = fs::remove_file(binding_path(dir, &id));
        let _ = fs::remove_file(installation::path(dir, &id));
    }
    let action = match paused_to {
        Some(true) => "pause",
        Some(false) => "resume",
        None if pending => "cancel",
        None => "revoke",
    };
    record(dir, actor.map_or("owner", |a| &a.id), action, target);
    Ok(vec![])
}

// A shared lock lives exactly as long as a serving process. Multiple active
// channels can coexist. Marker timestamps alone do not prove presence.
pub(super) fn serving(dir: &Path, d: &Device) -> io::Result<File> {
    let _guard = registry_lock(dir)?;
    require(active(dir, &d.id)? == *d)?;
    let f = marker(dir, &d.id)?;
    f.lock_shared()?;
    f.set_modified(SystemTime::now())?;
    Ok(f)
}
fn online(dir: &Path, d: &Device) -> Option<bool> {
    if d.expires.is_some() {
        return None;
    }
    let f = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(activity_path(dir, &d.id))
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    let m = f.metadata().ok()?;
    check_meta(&m).ok()?;
    if !m.is_file() || m.nlink() != 1 || m.len() != 0 {
        return None;
    }
    match f.try_lock() {
        Ok(()) => Some(false),
        Err(std::fs::TryLockError::WouldBlock) => Some(true),
        Err(_) => None,
    }
}

const HISTORY: &str = ".secret-tunnel-device-history";
fn history(dir: &Path) -> io::Result<Vec<Event>> {
    let f = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(HISTORY))
    {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        v => v?,
    };
    let m = f.metadata()?;
    check_meta(&m)?;
    require(m.is_file() && m.nlink() == 1 && m.len() < 65536)?;
    let v: Vec<Event> = serde_json::from_reader(f.take(65536))?;
    require(v.len() <= 32)?;
    Ok(v)
}
// Audit retention is bounded. An unavailable activity log cannot prevent revocation.
pub(super) fn record(dir: &Path, actor: &str, action: &str, d: &Device) {
    let write = || -> io::Result<()> {
        let mut v = history(dir)?;
        v.insert(
            0,
            Event {
                at: now()?,
                actor: actor.into(),
                action: action.into(),
                name: d.access.name.clone(),
                id: d.id.clone(),
            },
        );
        v.truncate(32);
        let path = dir.join(format!(".st-{}.tmp", id()?));
        let mut f = OpenOptions::new()
            .mode(0o600)
            .write(true)
            .create_new(true)
            .open(&path)?;
        let result = (|| {
            serde_json::to_writer(&mut f, &v)?;
            f.sync_all()?;
            fs::rename(&path, dir.join(HISTORY))
        })();
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result
    };
    if write().is_err() {
        eprintln!("Device history unavailable");
    }
}
pub(super) fn registry(dir: &Path, who: Option<&str>) -> io::Result<Reply> {
    let _guard = registry_lock(dir)?;
    let original = read(dir)?;
    let rows = entries(&original)?;
    let a = actor(&rows, who)?;
    let mut dash = Dashboard {
        me: who.unwrap_or("owner").into(),
        role: match a.map(role) {
            None => "owner",
            Some(Role::Master) => "master",
            Some(Role::Manager) => "manager",
            Some(Role::Guest) => "guest",
        }
        .into(),
        ..Default::default()
    };
    let all = a.is_none_or(|d| role(d) == Role::Master);
    if all {
        dash.events = history(dir).unwrap_or_default();
    }
    let mut devices = vec![];
    for row in &rows {
        let d = &row.device;
        let manageable = manages(a, d);
        if !all && !manageable && who != Some(&d.id) {
            continue;
        }
        let installation = installation::read_key(dir, row);
        let link_challenge = (who == Some(&d.id) && d.relay.is_none() && installation.is_none())
            .then(|| installation::challenge(row)).transpose()?.map(str::to_owned);
        dash.states.insert(
            d.id.clone(),
            State {
                installation: installation.filter(|_| all || who == Some(&d.id)),
                link_challenge,
                online: online(dir, d),
                manageable,
                affected: if manageable { count(&rows, &d.id) } else { 0 },
                ..Default::default()
            },
        );
        let mut visible = d.clone();
        if !all && !manageable {
            if let Some(p) = &mut visible.policy {
                p.issuer.clear();
                p.issuer_name.clear();
            }
        }
        devices.push(visible);
    }
    let last_started = devices.iter().filter_map(|d| last_start(dir, d)).collect();
    Ok(Reply {
        version: 1,
        owner: dash.role != "guest",
        devices,
        last_started,
        dashboard: Some(dash),
    })
}
