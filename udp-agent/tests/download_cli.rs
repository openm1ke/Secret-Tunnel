#![cfg(all(unix, feature = "download"))]

use secret_tunnel_files::{crypto, Client, ObjectId};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn agent(home: &Path) -> Command {
    let mut child = Command::new(env!("CARGO_BIN_EXE_secret-tunnel-agent"));
    child.env("HOME", home);
    child
}

fn control(home: &Path, request: Value) -> Value {
    let mut child = agent(home)
        .arg("--download-stdio-v1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(child.stdin.as_mut().unwrap(), &request).unwrap();
    child.stdin.take().unwrap().flush().unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(reply.get("ok").is_some(), "{reply}");
    reply["ok"].clone()
}

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn prepare(home: &Path) {
    let config = home.join(".config/secret-tunnel");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("file-store.json"),
        br#"{"bytes":8388608,"objects":4}"#,
    )
    .unwrap();
    fs::write(
        config.join("download.json"),
        br#"{"staging_bytes":8388608,"jobs":4}"#,
    )
    .unwrap();
}

fn enqueue(home: &Path, url: &str, identity: &crypto::pq::Identity) -> ObjectId {
    let id = ObjectId::new_v4();
    let request = json!({
        "op": "enqueue",
        "id": id,
        "download": {
            "url": url,
            "max_bytes": 1_048_576,
            "recipient": identity.to_public().to_string(),
        }
    });
    assert_eq!(control(home, request.clone())["state"], "queued");
    assert_eq!(control(home, request)["state"], "queued");
    assert_eq!(control(home, json!({"op":"info"}))["jobs"], 1);
    id
}

fn publish(home: &Path, id: ObjectId) -> ObjectId {
    let worker = Worker(agent(home).arg("--download-worker-v1").spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        let status = control(home, json!({"op":"status", "id":id}));
        if status["state"] == "ready" {
            break status;
        }
        assert_ne!(status["state"], "failed", "{status}");
        assert!(Instant::now() < deadline, "{status}");
        std::thread::sleep(Duration::from_millis(100));
    };
    drop(worker);

    let restarted = Worker(agent(home).arg("--download-worker-v1").spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while control(home, json!({"op":"info"}))["staging_reserved_bytes"] != 0 {
        assert!(
            Instant::now() < deadline,
            "Staging was not cleaned after restart"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(restarted);
    assert_eq!(control(home, json!({"op":"status", "id":id})), status);
    serde_json::from_value(status["object_id"].clone()).unwrap()
}

fn receive(home: &Path, object: ObjectId, identity: &crypto::pq::Identity) -> Vec<u8> {
    let mut files = agent(home)
        .arg("--file-stdio-v1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut client = Client::new(files.stdout.take().unwrap(), files.stdin.take().unwrap());
    let sealed = home.join("received.age");
    let spec = client.status(object).unwrap().spec;
    client.download(object, spec, &sealed).unwrap();
    let plain = home.join("received");
    crypto::decrypt(File::open(sealed).unwrap(), identity, &plain).unwrap();
    client.remove(object).unwrap();
    drop(client);
    assert!(files.wait().unwrap().success());
    fs::read(plain).unwrap()
}

#[test]
fn separate_worker_recovers_a_persisted_publish_and_clears_its_staging() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    prepare(home);
    let identity = crypto::pq::Identity::generate();
    let id = enqueue(
        home,
        "https://download.example/path/%D0%A2%D0%B5%D1%81%D1%82.txt?token=private",
        &identity,
    );

    // Checkpoint left by a worker that stopped after finishing the HTTPS body.
    // The production worker must consume it without needing the original server.
    let job = home
        .join(".local/share/secret-tunnel/downloads-v1")
        .join(id.to_string());
    let input = b"durable TLS response fixture";
    fs::write(job.join("input.part"), input).unwrap();
    let path = job.join("job.json");
    let mut state: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    state["state"] = json!("publishing");
    state["received"] = json!(input.len());
    fs::write(path, serde_json::to_vec(&state).unwrap()).unwrap();

    let object = publish(home, id);
    assert!(!job.join("input.part").exists());
    assert!(!job.join("sealed").exists());
    let metadata = fs::read(
        home.join(".local/share/secret-tunnel/files-v1")
            .join(object.to_string())
            .join("metadata.age"),
    )
    .unwrap();
    let decoded = crypto::DriveMetadata::open(object, &metadata, &identity).unwrap();
    assert_eq!(decoded.name, "Тест.txt");
    assert_eq!(receive(home, object, &identity), input);
}

#[test]
#[ignore = "requires an explicit public HTTPS test fixture and its SHA-256"]
fn cli_queues_https_in_background_and_serves_an_encrypted_result() {
    let url = std::env::var("ST_DOWNLOAD_QA_URL").unwrap();
    let expected_hash = std::env::var("ST_DOWNLOAD_QA_SHA256").unwrap();
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    prepare(home);
    let identity = crypto::pq::Identity::generate();
    let id = enqueue(home, &url, &identity);
    let object = publish(home, id);
    let received = receive(home, object, &identity);
    let result = secret_tunnel_files::inspect(received.as_slice()).unwrap();
    let hash: String = result
        .sha256
        .into_iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(hash, expected_hash);
    println!(
        "HTTPS to encrypted store via worker; {} bytes, SHA-256 matched",
        result.bytes
    );
}
