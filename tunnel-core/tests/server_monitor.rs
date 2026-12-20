use secret_tunnel_core::{drive::Endpoint, monitor};
use serde_json::Value;
#[test]
#[ignore = "Requires a disposable pinned loopback SSH account"]
fn monitor_reads_direct_and_jump_routes_without_an_installed_agent() {
    let path = std::env::var("ST_MONITOR_QA").expect("fixture");
    let raw = std::fs::read_to_string(path).unwrap();
    let value: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["host"], "127.0.0.1");
    assert!(value["user"].as_str().unwrap().starts_with("stmonitorqa"));
    // Validate the same endpoint shape used by native clients.
    let _: Endpoint = serde_json::from_str(&raw).unwrap();
    for config in [value.clone(), {
        let mut chain = value.clone();
        chain["port"] = 22.into();
        chain["ssh_jumps"] = serde_json::json!([value]);
        chain
    }] {
        println!(
            "Monitor route with {} intermediate hops",
            config["ssh_jumps"].as_array().map_or(0, Vec::len)
        );
        let raw = secret_tunnel_core::server_api::dispatch(
            &config.to_string(),
            r#"{"version":1,"action":{"op":"inspect","id":"dddddddddddddddddddddddddddddddd","include_updates":false}}"#,
            "",
        );
        let reply: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(reply["status"], "ok", "{reply}");
        let v = &reply["value"];
        assert!(v.get("error").is_none(), "{}", v);
        assert_eq!(v["schema"], 1);
        assert!(v["memory_total"].as_u64().unwrap() > 0);
        assert!(v["memory_available"].as_u64().unwrap() <= v["memory_total"].as_u64().unwrap());
        assert!(v["cpu_percent"].as_f64().unwrap() <= 100.0);
        assert_eq!(v["ssh"], "active");
        assert!(v["agent_version"].is_null());
        assert!(v["request_ms"].as_u64().unwrap() > v["collection_ms"].as_u64().unwrap());
        assert_eq!(v["updates"]["status"], "not_requested");
        println!(
            "SSH snapshot request {} ms; collector {} ms",
            v["request_ms"], v["collection_ms"]
        );
    }
    let update: Value =
        serde_json::from_str(&monitor::inspect_json(&value.to_string(), true)).unwrap();
    assert!(update.get("error").is_none(), "{}", update);
    assert!(update["updates"]["checked_at"].as_u64().unwrap() > 0);
    println!(
        "Explicit APT probe: {}, request {} ms",
        update["updates"]["status"], update["request_ms"]
    );
    let mut unpinned = value.clone();
    unpinned["host_key_sha256"] = "".into();
    let v: Value =
        serde_json::from_str(&monitor::inspect_json(&unpinned.to_string(), false)).unwrap();
    assert!(v["error"].as_str().unwrap().contains("ключ"));
    assert!(v.get("schema").is_none());
    let mut wrong_pin = value;
    wrong_pin["host_key_sha256"] = format!("SHA256:{}", "A".repeat(43)).into();
    let v: Value =
        serde_json::from_str(&monitor::inspect_json(&wrong_pin.to_string(), false)).unwrap();
    assert!(v.get("error").is_some());
    assert!(v.get("schema").is_none());
}

#[test]
#[ignore = "Installs a signed agent only in a dedicated local VM account"]
fn signed_agent_install_and_readback() {
    use secret_tunnel_core::server_api::dispatch;
    let config = std::fs::read_to_string(std::env::var("ST_MONITOR_QA").unwrap()).unwrap();
    let v: Value = serde_json::from_str(&config).unwrap();
    assert_eq!(v["host"], "127.0.0.1");
    assert_eq!(v["user"], "stmonitorqa_core");
    assert!(v.get("ssh_jumps").is_none());
    let archive = std::env::var("ST_QA_INSTALL_AGENT").unwrap();
    let version = std::env::var("ST_QA_AGENT_VERSION").unwrap();
    let install = serde_json::json!({"version":1,"action":{"op":"install","version":version}});
    let reply: Value =
        serde_json::from_str(&dispatch(&config, &install.to_string(), &archive)).unwrap();
    assert_eq!(reply["status"], "ok", "{reply}");
    assert_eq!(reply["value"]["installed"], version);
    let status: Value = serde_json::from_str(&dispatch(
        &config,
        r#"{"version":1,"action":{"op":"check"}}"#,
        "",
    ))
    .unwrap();
    assert_eq!(status["value"]["installed"], version);
}
