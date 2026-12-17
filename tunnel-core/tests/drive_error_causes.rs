//! Opt-in local fixture only. Exercises the first SSH operation, before file streams.
use secret_tunnel_core::drive::api;
use serde_json::{json, Value};
use std::{fs, path::Path};

#[test]
#[ignore = "requires ST_TYPED_DRIVE_FIXTURE with disposable loopback SSH account"]
fn real_route_errors_keep_codes_before_any_file_channel() {
    let fixture = std::env::var("ST_TYPED_DRIVE_FIXTURE").expect("explicit fixture required");
    let config: Value = serde_json::from_slice(&fs::read(fixture).unwrap()).unwrap();
    assert_eq!(config["host"], "127.0.0.1");
    assert!(config["user"].as_str().unwrap().starts_with("stdriveqa"));
    let root = tempfile::tempdir().unwrap();
    let request =
        json!({"version":1,"action":{"op":"execute","command":{"op":"page"}}}).to_string();
    let call = |value: &Value| -> Value {
        serde_json::from_str(&api::dispatch(
            &value.to_string(),
            root.path().to_str().unwrap(),
            &request,
        ))
        .unwrap()
    };
    let mut bad = config.clone();
    bad["host_key_sha256"] = json!("SHA256:incorrect-test-pin");
    assert_eq!(call(&bad)["value"]["code"], "host_key_rejected");
    let mut bad = config.clone();
    bad["user"] = json!("stdriveqa-nonexistent-account");
    assert_eq!(call(&bad)["value"]["code"], "ssh_authentication");
    let mut bad = config.clone();
    bad["key_path"] = json!(root.path().join("missing-key"));
    assert_eq!(call(&bad)["value"]["code"], "key_unavailable");
    assert!(Path::new(config["key_path"].as_str().unwrap()).is_file());
}
