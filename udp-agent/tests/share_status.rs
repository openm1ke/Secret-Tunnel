#![cfg(unix)]

use std::fs;
#[cfg(feature = "share-control")]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn agent(home: &Path, flag: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_secret-tunnel-agent"))
        .arg(flag)
        .env("HOME", home)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn discover(home: &Path) -> serde_json::Value {
    let output = agent(home, "--capabilities");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn discovery_never_needs_a_worker_or_a_policy() {
    let home = tempfile::tempdir().unwrap();
    let caps = discover(home.path());
    assert_eq!(caps["protocols"], serde_json::json!([3]));
    let status = agent(home.path(), "--share-status-v1");
    if cfg!(feature = "share-control") {
        assert_eq!(caps["share_protocol"], 1);
        assert!(status.status.success());
        assert_eq!(status.stdout, br#"{"state":"disabled"}"#);
    } else {
        assert!(caps.get("share_protocol").is_none());
        assert!(!status.status.success());
        assert!(status.stdout.is_empty());
        for flag in ["--share-upload-v1", "--share-link-v1", "--share-worker-v1"] {
            let result = agent(home.path(), flag);
            assert!(!result.status.success());
            assert!(result.stdout.is_empty());
        }
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[cfg(feature = "share-control")]
#[test]
fn link_delivery_requires_a_separate_viewer_and_storage() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/secret-tunnel");
    fs::create_dir_all(&dir).unwrap();
    let owner = if unsafe { libc::geteuid() } == 991 {
        992
    } else {
        991
    };
    for (viewer, storage) in [(0, true), (owner, true), (993, false)] {
        let mut config = serde_json::json!({"socket_dir":home.path(),"owner_uid":owner,
            "max_file_bytes":4096,"max_ttl_seconds":600,"viewer_uid":viewer});
        if storage {
            config["upload"] = serde_json::json!({"bytes":10000,"objects":1});
        }
        fs::write(dir.join("share-worker.json"), config.to_string()).unwrap();
        fs::set_permissions(
            dir.join("share-worker.json"),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let reply = agent(home.path(), "--share-worker-v1");
        assert!(!reply.status.success());
        assert!(!home.path().join("read.sock").exists());
        assert!(!home.path().join("control.sock").exists());
    }
}

#[cfg(feature = "share-control")]
#[test]
fn invalid_policy_does_not_break_tunnel_discovery() {
    let home = tempfile::tempdir().unwrap();
    let before = discover(home.path());
    let dir = home.path().join(".config/secret-tunnel");
    fs::create_dir_all(&dir).unwrap();
    let policy = dir.join("share.json");
    fs::write(&policy, "invalid and private").unwrap();
    fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();
    let status = agent(home.path(), "--share-status-v1");
    assert_eq!(status.stdout, br#"{"state":"invalid_config"}"#);
    assert!(status.stderr.is_empty());
    assert_eq!(before, discover(home.path()));
    fs::set_permissions(&policy, fs::Permissions::from_mode(0o666)).unwrap();
    let status = agent(home.path(), "--share-status-v1");
    assert_eq!(status.stdout, br#"{"state":"access_denied"}"#);
    assert_eq!(before, discover(home.path()));
}

#[cfg(feature = "share-control")]
#[test]
fn worker_refuses_the_ssh_role_and_root() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/secret-tunnel");
    fs::create_dir_all(&dir).unwrap();
    for owner in [unsafe { libc::geteuid() }, 0] {
        let config = serde_json::json!({"socket_dir":home.path(),"owner_uid":owner,
            "max_file_bytes":4096,"max_ttl_seconds":600});
        fs::write(dir.join("share-worker.json"), config.to_string()).unwrap();
        fs::set_permissions(
            dir.join("share-worker.json"),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let reply = agent(home.path(), "--share-worker-v1");
        assert!(!reply.status.success());
        assert!(!home.path().join("control.sock").exists());
    }
}
