#![cfg(unix)]

use secret_tunnel_files::{inspect, Client, Error, Failure, ObjectId};
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::process::{Child, Command, Stdio};

fn start(home: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_secret-tunnel-agent"))
        .arg("--file-stdio-v1")
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn file_mode_requires_an_explicit_policy() {
    let home = tempfile::tempdir().unwrap();
    let output = start(home.path()).wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(!home.path().join(".local/share/secret-tunnel").exists());
}

#[test]
fn separate_agent_processes_resume_and_verify_a_transfer() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".config/secret-tunnel");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("file-store.json"),
        br#"{"bytes":4194304,"objects":2}"#,
    )
    .unwrap();

    let data = vec![79; 2_500_000];
    let spec = inspect(data.as_slice()).unwrap();
    let id = ObjectId::new_v4();
    let mut early = start(home.path());
    {
        let mut client = Client::new(early.stdout.take().unwrap(), early.stdin.take().unwrap());
        assert_eq!(client.info().unwrap().usage.objects, 0);
        client.begin(id, spec).unwrap();
        client.append(id, 0, &data[..45_123]).unwrap();
        assert!(matches!(
            client.read(id, 0, &mut [0; 32]),
            Err(Error::Rejected(Failure::Incomplete))
        ));
        early.kill().unwrap();
    }
    assert!(!early.wait().unwrap().success());

    let mut resumed = start(home.path());
    {
        let mut client = Client::new(
            resumed.stdout.take().unwrap(),
            resumed.stdin.take().unwrap(),
        );
        assert_eq!(client.status(id).unwrap().offset, 45_123);
        assert_eq!(client.info().unwrap().usage.reserved_bytes, spec.bytes);
        client.upload(id, spec, Cursor::new(&data)).unwrap();
        let output = home.path().join("received");
        client.download(id, spec, &output).unwrap();
        assert_eq!(fs::read(output).unwrap(), data);
        client.remove(id).unwrap();
        assert_eq!(client.info().unwrap().usage.reserved_bytes, 0);
    }
    let output = resumed.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
