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
    let limits: Limits = read_policy(home, "file-store.json")?;
    Store::open(home.join(".local/share/secret-tunnel/files-v1"), limits).map_err(io::Error::other)
}

pub(crate) fn serve() -> io::Result<()> {
    open_store(&home()?)?.serve(io::stdin().lock(), io::stdout().lock())
}

pub(crate) fn read_policy<T: serde::de::DeserializeOwned>(
    home: &Path,
    config: &str,
) -> io::Result<T> {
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
    serde_json::from_slice(&policy).map_err(io::Error::other)
}
