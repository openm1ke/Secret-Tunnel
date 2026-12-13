//! The desktop queue keeps known_hosts trust instead of converting None to a JSON null pin.
use secret_tunnel_core::{
    drive,
    embedded_ssh::{EmbeddedOptions, EmbeddedServer},
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
#[test]
#[ignore = "Requires a disposable Ubuntu account and an isolated HOME/known_hosts"]
fn known_hosts_profiles_upload_one_and_multiple_files_after_queue_adapter() {
    let path = std::env::var("ST_DESKTOP_QUEUE_QA").expect("fixture");
    let config: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(config["host"], "127.0.0.1");
    assert!(config["user"].as_str().unwrap().starts_with("stdriveqa"));
    let home = PathBuf::from(config["qa_home"].as_str().unwrap());
    assert_eq!(std::env::home_dir().unwrap(), home);
    assert!(home.join(".ssh/known_hosts").exists());
    let server = EmbeddedServer {
        name: "Queue QA".into(),
        host: "127.0.0.1".into(),
        port: config["port"].as_u64().unwrap() as u16,
        user: config["user"].as_str().unwrap().into(),
        key_path: config["key_path"].as_str().unwrap().into(),
        strict_host_key_checking: "yes".into(),
    };
    let owner = secret_tunnel_files::crypto::pq::Identity::generate();
    let root = home.join("spool");
    fs::create_dir_all(&root).unwrap();
    let call = |request: Value| {
        let v: Value = serde_json::from_str(&drive::execute_on_route(
            (server.clone(), EmbeddedOptions::default()),
            &request.to_string(),
            root.to_str().unwrap(),
            Some(owner.clone()),
        ))
        .unwrap();
        assert!(v.get("error").is_none(), "{v}");
        v
    };
    let old_json = json!({"host":server.host,"port":server.port,"user":server.user,"key_path":server.key_path,"host_key_sha256":null,"ssh_jumps":[]});
    let old: Value = serde_json::from_str(&drive::execute_with_identity(
        &old_json.to_string(),
        r#"{"op":"enqueue","sources":[],"folder":null}"#,
        root.to_str().unwrap(),
        Some(owner.clone()),
    ))
    .unwrap();
    assert!(old.get("error").is_some());
    for count in [1, 2] {
        let mut sources = vec![];
        for n in 0..count {
            let path = home.join(format!("Книга {count}-{n} [2026].pdf"));
            let bytes: Vec<_> = (0..65539 + n * 17).map(|i| (i % 251) as u8).collect();
            fs::write(&path, bytes).unwrap();
            sources.push(path);
        }
        let q = call(json!({"op":"enqueue","sources":sources,"folder":null}));
        assert_eq!(q["count"], count);
        call(json!({"op":"run_queue"}));
        let p = call(json!({"op":"page"}));
        assert!(p["queue"].is_null());
        for source in sources {
            let name = source.file_name().unwrap().to_str().unwrap();
            let entry = p["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["name"] == name)
                .expect("uploaded name");
            let output = home.join(format!(
                "received-{count}-{}",
                entry["id"].as_str().unwrap()
            ));
            call(
                json!({"op":"save","id":entry["id"],"expected":entry["expected"],"destination":output}),
            );
            assert_eq!(fs::read(source).unwrap(), fs::read(output).unwrap());
        }
    }
    let known = home.join(".ssh/known_hosts");
    let original = fs::read(&known).unwrap();
    let wrong = config["wrong_known_hosts"].as_str().unwrap();
    fs::write(&known, wrong).unwrap();
    let failed: Value = serde_json::from_str(&drive::execute_on_route(
        (server, EmbeddedOptions::default()),
        r#"{"op":"page"}"#,
        root.to_str().unwrap(),
        Some(owner),
    ))
    .unwrap();
    fs::write(known, original).unwrap();
    assert!(failed.get("error").is_some(), "changed host key accepted");
    println!("PASS: old null-pin JSON reproduces error; known_hosts route uploads 1 and 2 files, verifies names and exact bytes; changed host key rejected");
}
