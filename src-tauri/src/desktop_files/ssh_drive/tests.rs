use super::*;


#[test]
fn pin_does_not_allow_downgrade_or_replacement() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("pin");
    pin_file(&path, None).unwrap();
    pin_file(&path, Some(b"original")).unwrap();
    pin_file(&path, Some(b"original")).unwrap();
    assert_eq!(pin_file(&path, None), Err(CHANGED.into()));
    assert_eq!(pin_file(&path, Some(b"replacement")), Err(CHANGED.into()));
    pin_file(&path, Some(b"original")).unwrap();
}

// Each phase runs in a separate process with its own QA keychain namespace.
// Both private SSH keys can log in, but only the original can read the Drive.
#[tokio::test]
#[ignore = "disposable loopback Ubuntu account with two authorized SSH keys"]
async fn two_computers() -> Result<(), String> {
    let (dir, server) = crate::desktop_files::tests::configure_fixture();
    let target = credentials(&server)?;
    assert_eq!(target.0.host, "127.0.0.1");
    assert!(target.0.user.starts_with("stdriveqa"));
    let data: Vec<u8> = (0..1_048_579).map(|i| (i % 251) as u8).collect();
    let phase = std::env::var("ST_DRIVE_PHASE").unwrap();
    if phase == "wrong" {
        assert!(remote(&target, &[]).await?.is_some());
        assert!(matches!(drive_page(server).await,Err(e) if e==BAD));
        println!("Drive independent SSH login accepted, decryption refused");
        return Ok(());
    }
    if phase == "legacy" || phase == "new" {
        let local = if phase == "legacy" {
            let created = files_key(server.clone(), true).await?.unwrap();
            let account = entry("device")?;
            let owner = load_key(&account)?.unwrap();
            let id = ObjectId::new_v4();
            let output = dir.join("object.age");
            let spec = crypto::encrypt(data.as_slice(), &owner.to_public(), &output)
                .map_err(transfer_error)?;
            let mut plain = tempfile::tempfile().unwrap();
            plain.write_all(&data).unwrap();
            let meta =
                crypto::DriveMetadata::from_file(id, spec, "Пример.bin".into(), &mut plain, None)
                    .unwrap()
                    .seal(&owner.to_public())
                    .unwrap();
            file_command_on(target.clone(), move |client| {
                client
                    .upload_with_progress(id, spec, File::open(output).unwrap(), &meta, |_| Ok(()))
                    .map_err(transfer_error)
            })
            .await?;
            let page = drive_page(server.clone()).await?;
            drive_edit(
                server.clone(),
                Edit {
                    revision: page.revision.unwrap(),
                    change: layout::Change::Create {
                        parent: None,
                        name: "Документы".into(),
                    },
                },
            )
            .await?;
            // A clean QA installation cannot see 0.3.52's device credential.
            let backup = dir.join("legacy.age");
            let phrase = || SecretString::from("disposable-qa-passphrase".to_string());
            crypto::backup_identity(&owner, phrase(), &backup).map_err(transfer_error)?;
            account.delete_credential().unwrap();
            let locked = drive_page(server.clone()).await?;
            assert!(locked.folder_error.is_some() && locked.files.is_empty());
            assert!(drive_bind_ssh(server.clone(), None).await.is_err());
            assert!(remote(&target, &[]).await?.is_none());
            let restored = crypto::restore_identity(File::open(backup).unwrap(), phrase())
                .map_err(transfer_error)?;
            let scope = key_scope(&target.0);
            file_command_on(target.clone(), move |client| {
                assert_eq!(
                    verify_restore(client, &pq::Identity::generate()),
                    Err(OTHER_KEY.into())
                );
                let verified = verify_restore(client, &restored)?;
                assert!(verified);
                store_restored(&entry("device")?, &entry(&scope)?, &restored, verified)
            })
            .await?;
            let recovered = drive_page(server.clone()).await?;
            assert!(recovered.folder_error.is_none() && recovered.files.len() == 1);
            println!("Drive backup verified, unrelated identity and blind binding rejected");
            Some(created.fingerprint)
        } else {
            None
        };
        let info = drive_bind_ssh(server.clone(), local.clone()).await?;
        if let Some(expected) = local {
            entry(&key_scope(&target.0))?.delete_credential().unwrap();
            assert_eq!(info.fingerprint, expected);
        }
        assert!(info.ssh);
        assert!(matches!(drive_bind_ssh(server,None).await, Err(e) if e==CONFLICT));
        println!("Drive SSH wrapping and no overwrite passed");
        return Ok(());
    }
    assert!(load_key(&entry("device")?)?.is_none());
    let info = files_key(server.clone(), false).await?.unwrap();
    assert!(info.ssh);
    let mut page = drive_page(server.clone()).await?;
    assert_eq!(
        page.key_info.as_ref().unwrap().fingerprint,
        info.fingerprint
    );
    assert!(page.key_info.as_ref().unwrap().ssh);
    if phase == "empty" {
        assert!(page.files.is_empty() && page.folder_error.is_none());
        let created = drive_edit(
            server.clone(),
            Edit {
                revision: page.revision.unwrap(),
                change: layout::Change::Create {
                    parent: None,
                    name: "Новая папка".into(),
                },
            },
        )
        .await?;
        assert_eq!(created.folders.len(), 1);
        assert_eq!(drive_page(server).await?.folders.len(), 1);
        return Ok(());
    }
    assert_eq!(page.folders.len(), 1);
    let file = page.files.pop().unwrap();
    assert_eq!(file.name.as_deref(), Some("Пример.bin"));
    let path = dir.join("received");
    receive_file(
        &server,
        file.id,
        file.expected,
        access(&target).await?.key()?,
        path.clone(),
    )
    .await?;
    assert!(std::fs::read(path).unwrap() == data);
    assert!(load_key(&entry("device")?)?.is_none());
    println!("Drive clean second computer read existing folder and 1048579 bytes, all matched");
    Ok(())
}
