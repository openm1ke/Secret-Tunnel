//! Opt-in smoke tests for a configured SSH profile. Use disposable keys and
//! object IDs only. Never edit the user's encrypted layout or system keyring.
use super::*;
use std::fs;

async fn remove(server: &str, id: ObjectId) -> Result<(), String> {
    file_command(server, move |client| {
        client.remove(id).map_err(transfer_error)
    })
    .await
}

async fn verify(
    server: &str,
    id: ObjectId,
    identity: pq::Identity,
    name: &str,
    data: &[u8],
) -> Result<(), String> {
    let reader = identity
        .to_string()
        .expose_secret()
        .parse()
        .map_err(|_| "identity")?;
    let page = read_catalog(server, None, move || Ok(Some(reader))).await?;
    let entry = page
        .files
        .iter()
        .find(|f| f.id == id)
        .ok_or("object not listed")?;
    if entry.name.as_deref() != Some(name) || entry.original_bytes != Some(data.len() as u64) {
        return Err("encrypted metadata mismatch".into());
    }
    let dir = tempfile::tempdir().map_err(|_| "local temp directory")?;
    let saved = dir.path().join("received");
    receive_file(server, id, entry.expected, identity, saved.clone()).await?;
    if fs::read(saved).map_err(|_| "read back")? != data {
        return Err("plaintext mismatch".into());
    }
    Ok(())
}

#[tokio::test]
#[ignore = "uploads and removes a single encrypted fixture on an explicitly selected SSH target"]
async fn live_drive_roundtrip() {
    let (fixture, server) = tests::configure_fixture();
    let dir = tempfile::tempdir_in(fixture).unwrap();
    let source = dir.path().join("input");
    let sealed = dir.path().join("sealed");
    let id = ObjectId::new_v4();
    let data: Vec<u8> = (0..1_048_579).map(|i| (i % 251) as u8).collect();
    fs::write(&source, &data).unwrap();
    let identity = pq::Identity::generate();
    let recipient = identity.to_public();
    let spec = crypto::encrypt(data.as_slice(), &recipient, &sealed).unwrap();
    let name = "Проверка-Drive.bin";
    let metadata = crypto::DriveMetadata::from_file(
        id,
        spec,
        name.into(),
        &mut File::open(source).unwrap(),
        None,
    )
    .unwrap()
    .seal(&recipient)
    .unwrap();
    let upload = file_command(&server, move |client| {
        let file = File::open(sealed).map_err(|_| "sealed input")?;
        client
            .upload_with_progress(id, spec, file, &metadata, |_| Ok(()))
            .map_err(transfer_error)
    })
    .await;
    if let Err(error) = upload {
        let _ = file_command(&server, move |client| {
            client.abort(id, spec).map_err(transfer_error)
        })
        .await;
        panic!("upload: {error}");
    }
    let result = verify(&server, id, identity, name, &data).await;
    remove(&server, id).await.unwrap();
    result.unwrap();
}

#[tokio::test]
#[ignore = "requests the repository license over public HTTPS on the SSH test target"]
async fn live_worker_roundtrip() {
    let (_, server) = tests::configure_fixture();
    let identity = pq::Identity::generate();
    let id = ObjectId::new_v4();
    let job = json!({
        "op": "enqueue", "id": id, "download": {
            "url": "https://raw.githubusercontent.com/openm1ke/Secret-Tunnel/73ffab33242b93611066168404877a71071e0197/LICENSE",
            "max_bytes": 1_048_576, "recipient": identity.to_public().to_string(),
        }
    });
    let target = credentials(&server).unwrap();
    let (exit, out, _) = embedded_ssh::run_on_server(
        target.0,
        target.1,
        JOB_COMMAND,
        serde_json::to_vec(&job).unwrap(),
        Duration::from_secs(12),
    )
    .await
    .unwrap();
    assert_eq!(exit, 0);
    assert!(serde_json::from_str::<Value>(&out)
        .unwrap()
        .get("ok")
        .is_some());
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let result = loop {
        let snapshot = download_jobs(server.clone(), DownloadCommand::Snapshot)
            .await
            .unwrap();
        let own = snapshot["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"] == json!(id))
            .unwrap();
        if own["state"] == "ready" {
            let object = serde_json::from_value(own["object_id"].clone()).unwrap();
            let check = verify(
                &server,
                object,
                identity,
                "LICENSE",
                include_bytes!("../../../LICENSE"),
            )
            .await;
            remove(&server, object).await.unwrap();
            break check;
        }
        if own["state"] == "failed" || std::time::Instant::now() >= deadline {
            let _ = download_jobs(server.clone(), DownloadCommand::Cancel { id }).await;
            break Err(format!("worker failure: {}", own["fault"]));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    download_jobs(server, DownloadCommand::Forget { id })
        .await
        .unwrap();
    result.unwrap();
}

// Same installed binary and policy, a fresh HOME for this single command.
pub(super) const ISOLATED: &str = r#"set -eu
umask 077
agent="$HOME/.local/bin/secret-tunnel-agent"
conf="$HOME/.config/secret-tunnel"
dir=$(mktemp -d "$HOME/.local/share/secret-tunnel/qa-layout.XXXXXXXX")
trap 'rm -rf -- "$dir"' EXIT
trap 'exit 130' HUP TERM INT
mkdir -p "$dir/.config/secret-tunnel"
for file in file-store.json agent-policy.json; do
  if [ -f "$conf/$file" ]; then cp "$conf/$file" "$dir/.config/secret-tunnel/"; fi
done
HOME="$dir" "$agent" --file-stdio-v1"#;

#[tokio::test]
#[ignore = "isolated temporary storage with a real installed agent, never the owner's layout"]
async fn live_isolated_drive_folders() {
    use layout::Change;
    let (_, server) = tests::configure_fixture();
    let target = credentials(&server).unwrap();
    file_protocol_on(target, ISOLATED, move |client| {
        let owner = pq::Identity::generate();
        let recipient = owner.to_public();
        let id = ObjectId::new_v4();
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("input");
        let sealed = temp.path().join("sealed");
        let content = b"Secret Tunnel folder test";
        assert!(!verify_restore(client, &owner)?);
        fs::write(&original, content).unwrap();
        let spec = crypto::encrypt(content.as_slice(), &recipient, &sealed).unwrap();
        let metadata = crypto::DriveMetadata::from_file(
            id,
            spec,
            "file.txt".into(),
            &mut File::open(&original).unwrap(),
            None,
        )
        .unwrap()
        .seal(&recipient)
        .unwrap();
        client
            .upload_with_progress(id, spec, File::open(sealed).unwrap(), &metadata, |_| Ok(()))
            .map_err(transfer_error)?;
        let read = || Ok(Some(owner.to_string().expose_secret().parse().unwrap()));
        let mut page = catalog_on(client, None, read)?;
        assert_eq!(page.files.len(), 1);
        // With no folders the only proof is the encrypted file metadata.
        let other_pc = pq::Identity::generate();
        assert!(verify_restore(client, &owner)?);
        assert_eq!(verify_restore(client, &other_pc), Err(OTHER_KEY.into()));
        let change = |client: &mut FileClient, page: &DriveCatalog, change| {
            catalog_on(
                client,
                Some(Edit {
                    revision: page.revision.unwrap(),
                    change,
                }),
                read,
            )
        };
        page = change(
            client,
            &page,
            Change::Create {
                parent: None,
                name: "Проверка".into(),
            },
        )?;
        let folder = *page.folders.keys().next().unwrap();
        page = change(
            client,
            &page,
            Change::MoveFiles {
                ids: vec![id],
                parent: Some(folder),
            },
        )?;
        page = change(
            client,
            &page,
            Change::RenameFile {
                id,
                name: "Пример.txt".into(),
            },
        )?;
        let locked = catalog_on(client, None, || Ok(Some(other_pc)))?;
        assert!(
            locked.folder_error.is_some() && locked.files.is_empty() && locked.revision.is_none()
        );
        assert_eq!(
            verify_restore(client, &pq::Identity::generate()),
            Err(OTHER_KEY.into())
        );
        let backup = temp.path().join("backup.age");
        let password = || SecretString::from("fixture-only-recovery".to_string());
        crypto::backup_identity(&owner, password(), &backup).map_err(transfer_error)?;
        let restored = crypto::restore_identity(File::open(backup).unwrap(), password())
            .map_err(transfer_error)?;
        assert!(verify_restore(client, &restored)?);
        let restored_reader = restored.to_string().expose_secret().parse().unwrap();
        let reopened = catalog_on(client, None, || Ok(Some(restored_reader)))?;
        assert_eq!(reopened.revision, page.revision);
        assert_eq!(reopened.files[0].name.as_deref(), Some("Пример.txt"));
        assert_eq!(reopened.files[0].folder, Some(folder));
        println!("Drive verified flat metadata, wrong key rejection and folder recovery");
        page = change(client, &page, Change::Trash { ids: vec![id] })?;
        assert!(page.trash.contains_key(&id));
        change(client, &page, Change::Restore { ids: vec![id] })?;
        page = catalog_on(client, None, read)?;
        assert!(page.trash.is_empty());
        assert_eq!(page.files[0].folder, Some(folder));
        assert_eq!(page.files[0].name.as_deref(), Some("Пример.txt"));
        let target = temp.path().join("copy.age");
        client.download(id, spec, &target).map_err(transfer_error)?;
        let saved = temp.path().join("output");
        crypto::decrypt(File::open(target).unwrap(), &restored, &saved).map_err(transfer_error)?;
        assert_eq!(fs::read(saved).unwrap(), content);
        Ok(())
    })
    .await
    .unwrap();
}
