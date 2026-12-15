//! Explicitly isolated developer build; never a production automation endpoint.
use std::path::{Path, PathBuf};

const MARKER: &str = "secret-tunnel-desktop-qa-v1\n";

fn validate_root(path: &Path, temp: &Path) -> Result<PathBuf, String> {
    let root = path.canonicalize().map_err(|e| format!("QA directory: {e}"))?;
    let temp = temp.canonicalize().map_err(|e| e.to_string())?;
    if !root.starts_with(&temp)
        || !root.file_name().and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("secret-tunnel-desktop-qa-"))
    {
        return Err("QA requires a dedicated directory inside the OS temporary directory".into());
    }
    let marker = root.join(".qa-owned");
    if marker.is_symlink() || std::fs::read_to_string(marker).map_err(|e| e.to_string())? != MARKER {
        return Err("Missing QA ownership marker".into());
    }
    Ok(root)
}

#[cfg(feature = "qa-webdriver")]
pub fn config_root() -> Result<PathBuf, String> {
    let path = std::env::var_os("SECRET_TUNNEL_QA_ROOT")
        .ok_or("QA build requires SECRET_TUNNEL_QA_ROOT; use the desktop QA runner")?;
    validate_root(Path::new(&path), &std::env::temp_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_an_owned_temporary_directory() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("secret-tunnel-desktop-qa-fixture");
        std::fs::create_dir(&root).unwrap();
        assert!(validate_root(&root, parent.path()).is_err());
        std::fs::write(root.join(".qa-owned"), MARKER).unwrap();
        assert_eq!(validate_root(&root, parent.path()).unwrap(), root.canonicalize().unwrap());
        std::fs::write(root.join(".qa-owned"), "wrong").unwrap();
        assert!(validate_root(&root, parent.path()).is_err());
    }

    #[test]
    fn rejects_production_like_name_and_directory_outside_temp() {
        let parent = tempfile::tempdir().unwrap();
        let production = parent.path().join("secret-tunnel");
        std::fs::create_dir(&production).unwrap();
        std::fs::write(production.join(".qa-owned"), MARKER).unwrap();
        assert!(validate_root(&production, parent.path()).is_err());
        let outside = tempfile::Builder::new().prefix("secret-tunnel-desktop-qa-").tempdir().unwrap();
        std::fs::write(outside.path().join(".qa-owned"), MARKER).unwrap();
        assert!(validate_root(outside.path(), parent.path()).is_err());
    }
}
