#![cfg(feature = "crypto")]

use secret_tunnel_files::{crypto, inspect};
use std::fs::{self, File};
use tempfile::tempdir;

#[test]
fn legacy_names_without_format_size_and_folder_still_open() {
    use secret_tunnel_files::{crypto::DriveMetadata, FileEntry, ObjectId};
    let owner = crypto::pq::Identity::generate();
    let id = ObjectId::new_v4();
    let spec = inspect(b"old object".as_slice()).unwrap();
    let bytes = serde_json::to_vec(&serde_json::json!({
        "version":1, "id":id, "name":"legacy.zip", "spec":spec
    }))
    .unwrap();
    let sealed = age::encrypt(&owner.to_public(), &bytes).unwrap();
    let opened = DriveMetadata::open(id, &sealed, &owner).unwrap();
    assert_eq!(opened.name, "legacy.zip");
    assert_eq!(opened.spec, spec);
    assert_eq!(
        (opened.signature, opened.original_bytes, opened.folder),
        (None, None, None)
    );
    let entry: FileEntry = serde_json::from_value(serde_json::json!({
        "id":id, "bytes":spec.bytes
    }))
    .unwrap();
    assert!(entry.uploaded_at.is_none());
}

#[test]
fn format_uses_bytes_and_handles_short_or_ambiguous_headers() {
    use secret_tunnel_files::{crypto::DriveMetadata, ObjectId};
    let dir = tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    for (bytes, format) in [
        (b"".as_slice(), None),
        (b"RIFF", None),
        (b"RIFF\0\0\0\0WEBP", Some("webp")),
        (b"RIFF\0\0\0\0WAVE", Some("wav")),
        (b"RIFF\0\0\0\0AVI ", Some("avi")),
        (b"\x89PNG\r\n\x1a\n", Some("png")),
        (b"\0\0\0\x18ftypheic", Some("heic")),
        (b"\0\0\0\x18ftypmp42", Some("mp4")),
        (b"PK\x03\x04", Some("zip")),
        (b"%PDF-1.6", Some("pdf")),
        (b"ordinary text", None),
    ] {
        fs::write(&path, bytes).unwrap();
        let metadata = DriveMetadata::from_file(
            ObjectId::new_v4(),
            inspect(bytes).unwrap(),
            "photo.jpg".into(),
            &mut File::open(&path).unwrap(),
            None,
        )
        .unwrap();
        assert_eq!(metadata.signature.as_deref(), format);
    }
}

#[test]
fn drive_metadata_is_encrypted_and_bound_to_the_uploaded_object() {
    use secret_tunnel_files::{crypto::DriveMetadata, ObjectId};
    let owner = crypto::pq::Identity::generate();
    let id = ObjectId::new_v4();
    let spec = inspect(b"ciphertext".as_slice()).unwrap();
    let name = "Письмо с подписью.pdf";
    let dir = tempdir().unwrap();
    let input = dir.path().join("input");
    fs::write(&input, b"%PDF-1.6").unwrap();
    let folder = ObjectId::new_v4();
    let sealed = DriveMetadata::from_file(
        id,
        spec,
        name.into(),
        &mut File::open(input).unwrap(),
        Some(folder),
    )
    .unwrap()
    .seal(&owner.to_public())
    .unwrap();
    assert!(!sealed
        .windows(name.len())
        .any(|block| block == name.as_bytes()));
    let opened = DriveMetadata::open(id, &sealed, &owner).unwrap();
    assert_eq!(opened.name, name);
    assert_eq!(opened.spec, spec);
    assert_eq!(opened.folder, Some(folder));
    assert_eq!(opened.signature.as_deref(), Some("pdf"));
    assert_eq!(opened.original_bytes, Some(8));
    assert!(DriveMetadata::open(ObjectId::new_v4(), &sealed, &owner).is_err());
    assert!(DriveMetadata::open(id, &sealed, &crypto::pq::Identity::generate()).is_err());
    assert!(DriveMetadata::open(id, &sealed[1..], &owner).is_err());
}

#[test]
fn encrypt_and_decrypt_an_empty_and_a_multichunk_file() {
    for data in [vec![], vec![0x42; 4 * 64 * 1024 + 19]] {
        let dir = tempdir().unwrap();
        let identity = crypto::pq::Identity::generate();
        let encrypted = dir.path().join("encrypted.age");
        let received = dir.path().join("received");
        let spec = crypto::encrypt(data.as_slice(), &identity.to_public(), &encrypted).unwrap();
        assert_eq!(spec, inspect(File::open(&encrypted).unwrap()).unwrap());
        assert_ne!(fs::read(&encrypted).unwrap(), data);
        crypto::decrypt(File::open(&encrypted).unwrap(), &identity, &received).unwrap();
        assert_eq!(fs::read(received).unwrap(), data);
    }
}

#[test]
fn wrong_identity_and_damaged_ciphertext_never_publish_plaintext() {
    let dir = tempdir().unwrap();
    let identity = crypto::pq::Identity::generate();
    let encrypted = dir.path().join("encrypted.age");
    let destination = dir.path().join("destination");
    let data = vec![33; 128 * 1024 + 1];
    crypto::encrypt(data.as_slice(), &identity.to_public(), &encrypted).unwrap();

    let wrong = crypto::pq::Identity::generate();
    assert!(crypto::decrypt(File::open(&encrypted).unwrap(), &wrong, &destination).is_err());
    assert!(!destination.exists());

    let mut damaged = fs::read(encrypted).unwrap();
    damaged.pop();
    assert!(crypto::decrypt(damaged.as_slice(), &identity, &destination).is_err());
    assert!(!destination.exists());
    assert!(crypto::decrypt(vec![b'x'; 65_536].as_slice(), &identity, &destination).is_err());
    assert!(!destination.exists());
}

#[test]
#[ignore = "requires an isolated SSH file-agent fixture"]
fn encrypted_roundtrip_over_ssh() {
    use secret_tunnel_files::{Client, ObjectId, MAX_CHUNK};
    use std::io::{self, Read};
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let config = std::env::var("ST_FILE_QA_SSH_CONFIG").unwrap();
    let host = std::env::var("ST_FILE_QA_SSH_HOST").unwrap();
    let command = std::env::var("ST_FILE_QA_REMOTE_COMMAND").unwrap();
    let connect = || {
        Command::new("ssh")
            .args([
                "-F",
                &config,
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "ControlPath=none",
                "--",
                &host,
                &command,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    };

    let dir = tempdir().unwrap();
    let identity = crypto::pq::Identity::generate();
    let encrypted = dir.path().join("input.age");
    let received = dir.path().join("received.age");
    let plaintext = dir.path().join("plain");
    let size = 64 * 1024 * 1024;
    let input = || io::repeat(0x31).take(size);
    let seal_start = Instant::now();
    let spec = crypto::encrypt(input(), &identity.to_public(), &encrypted).unwrap();
    let seal_elapsed = seal_start.elapsed();

    let id = ObjectId::new_v4();
    let mut first = connect();
    let mut client = Client::new(first.stdout.take().unwrap(), first.stdin.take().unwrap());
    assert_eq!(client.info().unwrap().usage.objects, 0);
    client.begin(id, spec).unwrap();
    let mut prefix = vec![0; MAX_CHUNK as usize];
    File::open(&encrypted)
        .unwrap()
        .read_exact(&mut prefix)
        .unwrap();
    assert_eq!(
        client.append(id, 0, &prefix).unwrap().offset,
        u64::from(MAX_CHUNK)
    );
    first.kill().unwrap();
    drop(client);
    assert!(!first.wait().unwrap().success());

    let mut second = connect();
    let mut client = Client::new(second.stdout.take().unwrap(), second.stdin.take().unwrap());
    assert_eq!(client.status(id).unwrap().offset, u64::from(MAX_CHUNK));
    let upload_start = Instant::now();
    client
        .upload(id, spec, File::open(&encrypted).unwrap())
        .unwrap();
    let upload_elapsed = upload_start.elapsed();
    let download_start = Instant::now();
    client.download(id, spec, &received).unwrap();
    let download_elapsed = download_start.elapsed();
    crypto::decrypt(File::open(received).unwrap(), &identity, &plaintext).unwrap();
    assert_eq!(
        inspect(input()).unwrap(),
        inspect(File::open(plaintext).unwrap()).unwrap()
    );
    client.remove(id).unwrap();
    assert_eq!(client.info().unwrap().usage.reserved_bytes, 0);
    drop(client);
    assert!(second.wait().unwrap().success());
    println!(
        "SSH: {size} plaintext bytes, {} ciphertext bytes, encrypt {:.2}s, resumed upload {:.2}s, download {:.2}s",
        spec.bytes, seal_elapsed.as_secs_f64(), upload_elapsed.as_secs_f64(),
        download_elapsed.as_secs_f64(),
    );
}

#[test]
fn encrypted_identity_backup_restores_the_same_public_key() {
    use crypto::secrecy::SecretString;
    let dir = tempdir().unwrap();
    let identity = crypto::pq::Identity::generate();
    let backup = dir.path().join("backup.age");
    let password = || SecretString::from("a fixture passphrase for files".to_string());
    crypto::backup_identity(&identity, password(), &backup).unwrap();
    assert!(crypto::backup_identity(&identity, password(), &backup).is_err());
    let restored = crypto::restore_identity(File::open(&backup).unwrap(), password()).unwrap();
    assert_eq!(
        restored.to_public().to_string(),
        identity.to_public().to_string()
    );
    assert!(crypto::restore_identity(
        File::open(backup).unwrap(),
        SecretString::from("a wrong backup passphrase".to_string()),
    )
    .is_err());
}
