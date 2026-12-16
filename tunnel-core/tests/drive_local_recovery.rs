use secret_tunnel_core::drive;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
#[test]
fn checkpoint_presence_is_available_without_ssh_or_identity() {
    let root = tempfile::tempdir().unwrap();
    let config = json!({"host":"127.0.0.1","port":1,"user":"qa","key_path":"/no-such-key","host_key_sha256":"SHA256:unreachable"});
    let call = || -> Value {
        serde_json::from_str(&drive::execute(
            &config.to_string(),
            r#"{"op":"local_queue"}"#,
            root.path().to_str().unwrap(),
        ))
        .unwrap()
    };
    assert_eq!(call(), json!({"queued":false,"pending":false}));
    let scope = Sha256::digest(serde_json::to_vec(&("qa", "127.0.0.1", 1u16)).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let dir = root.path().join(scope);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("batch.age"), "encrypted checkpoint").unwrap();
    std::fs::write(dir.join("pending.json"), "pending transfer").unwrap();
    assert_eq!(call(), json!({"queued":true,"pending":true}));
}
