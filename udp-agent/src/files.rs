use secret_tunnel_files::{Limits, Store};
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub(crate) fn home() -> io::Result<PathBuf> {
    crate::policy::AgentPolicy::load()?.restrict_process()?;
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("HOME is unset"))
}

pub(crate) fn open_store(home: &Path) -> io::Result<Store> {
    let (limits, owner) = policy_with_owner::<Limits>(home, "file-store.json")?;
    // Keep the original cap usable by older binaries. Replacing the policy,
    // especially with one owned by an administrator, invalidates the opt-in.
    let adaptive = owner == unsafe { libc::geteuid() }
        && !home
            .join(".config/secret-tunnel/files.disabled")
            .try_exists()
            .unwrap_or(true)
        && policy_with_owner::<Limits>(home, "file-store-auto.json")
            .is_ok_and(|pair| pair == (limits, owner));
    Store::open(home.join(".local/share/secret-tunnel/files-v1"), limits)
        .map(|store| store.with_host_reserve(adaptive))
        .map_err(io::Error::other)
}

pub(crate) fn serve() -> io::Result<()> {
    open_store(&home()?)?.serve(io::stdin().lock(), io::stdout().lock())
}

pub(crate) fn read_policy<T: serde::de::DeserializeOwned>(
    home: &Path,
    config: &str,
) -> io::Result<T> {
    policy_with_owner(home, config).map(|(value, _)| value)
}

fn policy_with_owner<T: serde::de::DeserializeOwned>(
    home: &Path,
    config: &str,
) -> io::Result<(T, u32)> {
    let config = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(home.join(".config/secret-tunnel").join(config))
        .map_err(|error| io::Error::new(error.kind(), "Storage policy is unavailable"))?;
    let metadata = config.metadata()?;
    if !metadata.is_file()
        || metadata.mode() & 0o022 != 0
        || (metadata.uid() != 0 && metadata.uid() != unsafe { libc::geteuid() })
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Unsafe storage policy",
        ));
    }
    let mut policy = Vec::new();
    config.take(4097).read_to_end(&mut policy)?;
    if policy.len() > 4096 {
        return Err(io::Error::other("Storage policy exceeds 4 KiB"));
    }
    Ok((
        serde_json::from_slice(&policy).map_err(io::Error::other)?,
        metadata.uid(),
    ))
}
