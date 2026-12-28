//! Two independent credentials. A fixed relay authorizes one new public key
//! for its own destination. Only an active master can commit that proposal.
use super::*;

pub(super) fn master(actor: Option<&Device>) -> io::Result<()> {
    require(actor.is_some_and(|a| a.relay.is_none() && control::role(a) == Role::Master))
}

fn source_session(rows: &[Entry], source: &str, target: &Target) -> io::Result<u64> {
    require(valid_id(source) && target.valid())?;
    let a = control::actor(rows, Some(source))?.ok_or_else(deny)?;
    require(a.relay.as_ref() == Some(target))?;
    Ok(a.policy.as_ref().ok_or_else(deny)?.session)
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Proposal {
    proof: String,
    child: String,
    public: String,
    session: u64,
    until: u64,
}

pub(super) fn issue(
    dir: &Path,
    source: &str,
    child: &str,
    public: &str,
    target: &Target,
) -> io::Result<String> {
    let _guard = registry_lock(dir)?;
    let raw = read(dir)?;
    let session = source_session(&entries(&raw)?, source, target)?;
    require(valid_id(child))?;
    blob(public)?;
    let proposal = Proposal {
        proof: id()?,
        child: child.into(),
        public: public.into(),
        session,
        until: now()? + 60,
    };
    // At most one outstanding proposal per relay. Never follow or truncate a link.
    let path = dir.join(format!(".st-proposal-{source}"));
    match fs::remove_file(&path) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    serde_json::to_writer(file, &proposal)?;
    Ok(proposal.proof)
}

// The caller holds the registry lock across consumption and authorized_keys replacement.
pub(super) fn consume(
    dir: &Path,
    rows: &[Entry],
    source: &str,
    proof: &str,
    child: &str,
    public: &str,
    target: &Target,
) -> io::Result<()> {
    let session = source_session(rows, source, target)?;
    let path = dir.join(format!(".st-proposal-{source}"));
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)?;
    let meta = file.metadata()?;
    check_meta(&meta)?;
    require(meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o077 == 0 && meta.len() <= 1024)?;
    let p: Proposal = serde_json::from_reader(file.take(1024))?;
    require(
        p.until > now()?
            && p.session == session
            && p.proof == proof
            && p.child == child
            && p.public == public,
    )?;
    fs::remove_file(path)
}
