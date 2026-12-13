use secret_tunnel_core::drive;
use serde_json::{json, Value};
use std::path::Path;
fn call(config: &str, root: &Path, request: Value) -> Value {
    serde_json::from_str(&drive::execute(
        config,
        &request.to_string(),
        root.to_str().unwrap(),
    ))
    .unwrap()
}
fn success(value: Value) -> Value {
    assert!(value.get("error").is_none(), "{}", value);
    value
}
#[test]
#[ignore = "uses only a disposable local SSH account created by the mobile Drive QA harness"]
fn desktop_drive_opens_and_mobile_operations_preserve_bytes() {
    let dir = std::env::var("ST_MOBILE_DRIVE_QA").expect("fixture");
    let dir = Path::new(&dir);
    let config = std::fs::read_to_string(dir.join("server.json")).unwrap();
    let endpoint: Value = serde_json::from_str(&config).unwrap();
    assert_eq!(endpoint["host"], "127.0.0.1");
    assert!(endpoint["user"].as_str().unwrap().starts_with("stdriveqa"));
    let root = dir.join("mobile");
    let page = success(call(&config, &root, json!({"op":"page"})));
    assert_eq!(page["needs_key"], false);
    assert_eq!(page["folders"].as_object().unwrap().len(), 1);
    let file = &page["files"][0];
    assert_eq!(file["name"], "Пример.bin");
    let output = dir.join("original.bin");
    success(call(
        &config,
        &root,
        json!({"op":"save","id":file["id"],"expected":file["expected"],"destination":output}),
    ));
    let data: Vec<u8> = (0..1_048_579).map(|i| (i % 251) as u8).collect();
    assert!(std::fs::read(&output).unwrap() == data);
    let revision = page["revision"].clone();
    assert!(call(&config, &root, json!({"op":"bind"}))
        .get("error")
        .is_some());
    let edited = success(call(
        &config,
        &root,
        json!({"op":"edit","edit":{"revision":revision,"change":{"op":"create","name":"С телефона","parent":null}}}),
    ));
    assert_eq!(edited["folders"].as_object().unwrap().len(), 2);
    assert!(call(&config,&root,json!({"op":"edit","edit":{"revision":revision,"change":{"op":"create","name":"Устаревшее","parent":null}}})).get("error").is_some());
    let folder = edited["folders"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, v)| v["name"] == "С телефона")
        .unwrap()
        .0
        .to_owned();
    success(call(
        &config,
        &root,
        json!({"op":"upload","source":output,"name":"Фото.bin","folder":folder,"revision":edited["revision"]}),
    ));
    let page = success(call(&config, &root, json!({"op":"page"})));
    let upload = page["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "Фото.bin")
        .unwrap()
        .clone();
    assert_eq!(upload["folder"], folder);
    let copied = dir.join("roundtrip.bin");
    success(call(
        &config,
        &root,
        json!({"op":"save","id":upload["id"],"expected":upload["expected"],"destination":copied}),
    ));
    assert!(std::fs::read(copied).unwrap() == data);
    success(call(
        &config,
        &root,
        json!({"op":"upload","source":output,"name":"Новая версия.bin","folder":folder,"version":upload["id"],"revision":page["revision"]}),
    ));
    let page = success(call(&config, &root, json!({"op":"page"})));

    let head = page["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| page["versions"].get(f["id"].as_str().unwrap()).is_some())
        .unwrap();
    let id = head["id"].clone();
    assert_eq!(
        page["versions"][id.as_str().unwrap()]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let deleted = success(call(
        &config,
        &root,
        json!({"op":"edit","edit":{"revision":page["revision"],"change":{"op":"trash","ids":[id]}}}),
    ));
    assert!(deleted["trash"].get(id.as_str().unwrap()).is_some());
    let restored = success(call(
        &config,
        &root,
        json!({"op":"edit","edit":{"revision":deleted["revision"],"change":{"op":"restore","ids":[id]}}}),
    ));
    assert!(restored["trash"].as_object().unwrap().is_empty());
    let deleted = success(call(
        &config,
        &root,
        json!({"op":"edit","edit":{"revision":restored["revision"],"change":{"op":"trash","ids":[id]}}}),
    ));
    success(call(
        &config,
        &root,
        json!({"op":"purge","id":id,"revision":deleted["revision"]}),
    ));
    let page = success(call(&config, &root, json!({"op":"page"})));
    assert_eq!(page["files"].as_array().unwrap().len(), 1);
    let wrong = std::fs::read_to_string(dir.join("wrong.json")).unwrap();
    assert!(call(&wrong, &dir.join("wrong"), json!({"op":"page"}))
        .get("error")
        .is_some());
    assert_eq!(drive::progress(), r#"{"busy":false}"#);
    println!("Desktop compatibility, exact file bytes, folders, stale revision, upload, version, trash, restore, purge and wrong SSH key passed");
}

#[test]
#[ignore = "uses the same disposable local SSH account after the desktop compatibility check"]
fn folder_batch_pauses_and_resumes_without_duplicate_objects() {
    let dir = std::env::var("ST_MOBILE_DRIVE_QA").expect("fixture");
    let dir = Path::new(&dir);
    let config = std::fs::read_to_string(dir.join("server.json")).unwrap();
    let endpoint: Value = serde_json::from_str(&config).unwrap();
    assert_eq!(endpoint["host"], "127.0.0.1");
    assert!(endpoint["user"].as_str().unwrap().starts_with("stdriveqa"));
    let root = dir.join("batch-client");
    let before = success(call(&config, &root, json!({"op":"page"})));
    let input = dir.join("Camera");
    std::fs::create_dir_all(input.join("Empty")).unwrap();
    std::fs::write(input.join("first.txt"), b"first").unwrap();
    let data: Vec<u8> = (0..8_388_611).map(|i| (i % 251) as u8).collect();
    std::fs::write(input.join("video.bin"), &data).unwrap();
    let plan = success(call(
        &config,
        &root,
        json!({"op":"enqueue","sources":[input],"folder":null}),
    ));
    assert_eq!(plan["count"], 4);
    let config2 = config.clone();
    let root2 = root.to_owned();
    let worker = std::thread::spawn(move || call(&config2, &root2, json!({"op":"run_queue"})));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let progress: Value = serde_json::from_str(&drive::progress()).unwrap();
        if progress["done"].as_u64().unwrap_or(0) > 0 {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "No upload progress");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    drive::cancel();
    let interrupted = worker.join().unwrap();
    assert!(interrupted.get("error").is_some());
    let saved = success(call(&config, &root, json!({"op":"page"})));
    assert_eq!(saved["queue"]["count"], 4);
    let finished = success(call(&config, &root, json!({"op":"run_queue"})));
    assert_eq!(finished["completed"], 4);
    let after = success(call(&config, &root, json!({"op":"page"})));
    assert!(after["queue"].is_null());
    assert_eq!(
        after["files"].as_array().unwrap().len(),
        before["files"].as_array().unwrap().len() + 2
    );
    let file = after["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "video.bin")
        .unwrap();
    let copied = dir.join("resumed-video.bin");
    success(call(
        &config,
        &root,
        json!({"op":"save","id":file["id"],"expected":file["expected"],"destination":copied}),
    ));
    assert!(std::fs::read(copied).unwrap() == data);
    assert!(after["folders"]
        .as_object()
        .unwrap()
        .values()
        .any(|f| f["name"] == "Empty"));
    println!("Directory structure, empty folder, batch checkpoint, pause/resume, exact 8,388,611 bytes and no duplicate objects passed");
}
