//! Explicit local SSH fixture: one encrypted Drive, direct and via another account.
use secret_tunnel_core::drive;
use serde_json::{json, Value};
#[test]
#[ignore = "requires ST_DRIVE_RELAY_FIXTURE with disposable loopback accounts"]
fn direct_and_relay_use_the_final_key_and_wrong_authorized_key_cannot_open_drive() {
    let path = std::env::var("ST_DRIVE_RELAY_FIXTURE").expect("fixture");
    let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let direct = fixture["final"].clone();
    assert_eq!(direct["host"], "127.0.0.1");
    assert!(direct["user"].as_str().unwrap().starts_with("stdriveqa"));
    let mut relay = direct.clone();
    relay["ssh_jumps"] = json!([fixture["relay"]]);
    let root = tempfile::tempdir().unwrap();
    let call = |config: &Value, request: Value| -> Value {
        serde_json::from_str(&drive::execute(
            &config.to_string(),
            &request.to_string(),
            root.path().to_str().unwrap(),
        ))
        .unwrap()
    };
    let ok = |v: Value| {
        assert!(v.get("error").is_none(), "{v}");
        v
    };
    if ok(call(&direct, json!({"op":"page"})))["needs_key"] == true {
        ok(call(&direct, json!({"op":"bind"})));
    }
    let name = format!(
        "chain-{}.bin",
        root.path().file_name().unwrap().to_str().unwrap()
    );
    let source = root.path().join(&name);
    let data: Vec<_> = (0..1_048_579).map(|i| (i % 251) as u8).collect();
    std::fs::write(&source, &data).unwrap();
    ok(call(
        &direct,
        json!({"op":"enqueue","sources":[source],"folder":null}),
    ));
    ok(call(&direct, json!({"op":"run_queue"})));
    let a = ok(call(&direct, json!({"op":"page"})));
    let b = ok(call(&relay, json!({"op":"page"})));
    assert_eq!(a["files"], b["files"]);
    let file = b["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap();
    let output = root.path().join("received.bin");
    ok(call(
        &relay,
        json!({"op":"save","id":file["id"],"expected":file["expected"],"destination":output}),
    ));
    assert_eq!(std::fs::read(output).unwrap(), data);
    let mut wrong = relay;
    wrong["key_path"] = fixture["relay"]["key_path"].clone();
    let denied = call(&wrong, json!({"op":"page"}));
    assert!(
        denied["error"]
            .as_str()
            .unwrap()
            .starts_with("Ключ SSH не открывает этот Drive"),
        "{denied}"
    );
    assert_eq!(ok(call(&direct, json!({"op":"page"})))["files"], a["files"]);
    println!("PASS direct and chained Drive share catalog and exact bytes; wrong authorized key denied; original catalog intact");
}
