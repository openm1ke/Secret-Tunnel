use super::*;
use crate::desktop_files::tests::configure_fixture;

#[test]
fn accepts_only_restricted_deployment_metadata() {
    let output = r#"{"phase":"active","webroot":true,"admin":false,"instance":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","version":"0.3.51"}"#;
    assert!(parse(output).is_ok());
    for bad in ["", "invalid", "0.3.51; whoami"] {
        assert!(parse(&output.replace("0.3.51", bad)).is_err());
    }
    assert!(parse(&output.replace("aa", "bb'")).is_err());
    assert!(parse(&output.replace("active", "available")).is_err());
    let error = parse(r#"{"error":"untrusted content"}"#).err().unwrap();
    assert_eq!(error, INVALID);
}

#[tokio::test]
#[ignore = "read-only check of the selected SSH endpoint and optional module"]
async fn live_share_preflight() {
    let (_, server) = configure_fixture();
    let view = deploy(credentials(&server).unwrap(), Action::Inspect, None)
        .await
        .unwrap();
    assert_eq!(view.phase, Phase::Available);
    assert!(!view.ready);
    assert!(view.webroot);
}

fn local_probe(root: &std::path::Path, marker: &str) -> bool {
    let mut client = crate::background_command("curl");
    client.arg("-q").arg("--cacert").arg(root);
    check_response(client, Ipv4Addr::LOCALHOST, marker)
}

#[tokio::test]
#[ignore = "installs and removes the loopback-only test build on a disposable Ubuntu VM with Pebble"]
async fn lab_share_installer() {
    let (dir, server) = configure_fixture();
    let target = credentials(&server).unwrap();
    assert_eq!(target.0.host, "127.0.0.1");
    let ip = Ipv4Addr::LOCALHOST;
    let script = std::fs::read(dir.join("setup-share.py")).unwrap();
    let package = std::fs::read(dir.join("test.tar.gz")).unwrap();
    let before = remote(&target, ip, Operation::Inspect, &script, vec![], None)
        .await
        .unwrap();
    assert!(matches!(before.phase, Phase::Available | Phase::Removed));
    assert!(before.admin);
    let installed = remote(
        &target,
        ip,
        Operation::Install,
        &script,
        package,
        Some(&before),
    )
    .await
    .unwrap();
    assert_eq!(installed.phase, Phase::Active);
    let status = status_on(target.clone()).await;
    let marker = format!("STSHARE1 {} {}", installed.version, installed.instance);
    let trusted = local_probe(&dir.join("issuer.pem"), &marker);
    let removed = remote(
        &target,
        ip,
        Operation::Remove,
        &script,
        vec![],
        Some(&installed),
    )
    .await
    .unwrap();
    assert_eq!(removed.phase, Phase::Removed);
    assert!(matches!(
        status.unwrap(),
        Status::Online {
            lab_links: true,
            upload: Some(_),
            ..
        }
    ));
    assert!(trusted);
    assert!(!local_probe(&dir.join("issuer.pem"), &marker));
}

#[tokio::test]
#[ignore = "isolated, loopback-only Ubuntu systemd and Pebble fixture"]
async fn lab_share_health() {
    let (dir, server) = configure_fixture();
    let target = credentials(&server).unwrap();
    assert_eq!(target.0.host, "127.0.0.1");
    assert!(endpoint(&target).is_err());
    let script = std::fs::read(dir.join("setup-share.py")).unwrap();
    let report = remote(
        &target,
        Ipv4Addr::LOCALHOST,
        Operation::Inspect,
        &script,
        vec![],
        None,
    )
    .await
    .unwrap();
    assert_eq!(report.phase, Phase::Active);
    let status = status_on(target.clone()).await.unwrap();
    assert!(matches!(
        status,
        Status::Online {
            lab_links: true,
            upload: Some(_),
            public_https: false,
            ..
        }
    ));
    let marker = format!("STSHARE1 {} {}", report.version, report.instance);
    let root = dir.join("issuer.pem");
    assert!(local_probe(&root, &marker));
    assert!(!local_probe(&root, "wrong instance"));
    assert!(!verify_endpoint(Ipv4Addr::LOCALHOST, &marker));
}

use super::journal::Journal;
use crate::desktop_files::{
    catalog_on,
    crypto::{self, pq},
    file_command_on, transfer_error,
};
use secret_tunnel_files::{share_control::LinkState, ObjectId};
use std::fs::File;
use std::io::Write;

fn browser(url: &str, ca: &std::path::Path, digest: &str, name: &str, revoked: bool) -> bool {
    let mut node = std::process::Command::new("node");
    let mut child = node
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../share-viewer/tests/installed.mjs"
        ))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    serde_json::to_writer(
        &mut input,
        &serde_json::json!({
            "url":url,"ca":ca,"digest":digest,"name":name,"revoked":revoked
        }),
    )
    .unwrap();
    input.flush().unwrap();
    drop(input);
    child.wait().unwrap().success()
}

#[tokio::test]
#[ignore = "isolated Ubuntu fixture, Pebble ACME and a headless browser"]
async fn lab_share_lifecycle() {
    let (dir, server) = configure_fixture();
    let target = credentials(&server).unwrap();
    assert_eq!(target.0.host, "127.0.0.1");
    let ip = Ipv4Addr::LOCALHOST;
    let script = std::fs::read(dir.join("setup-share.py")).unwrap();
    let d = remote(&target, ip, Operation::Inspect, &script, vec![], None)
        .await
        .unwrap();
    let ca = dir.join("issuer.pem");
    assert!(local_probe(
        &ca,
        &format!("STSHARE1 {} {}", d.version, d.instance)
    ));
    let status = status_on(target.clone()).await.unwrap();
    let temp = tempfile::tempdir_in(&dir).unwrap();
    let journal_path = temp.path().join("journal");
    let journal = Journal::at(journal_path.clone(), pq::Identity::generate()).unwrap();
    let id = ObjectId::new_v4();
    let owner = journal.identity().unwrap();
    let recipient = owner.to_public();
    let input: Vec<u8> = (0..1_104_077).map(|i| (i % 251) as u8).collect();
    let name = "Проверка Share.bin";
    let drive = temp.path().join("test.age");
    let expected = crypto::encrypt(input.as_slice(), &recipient, &drive).unwrap();
    let plain = temp.path().join("plain");
    std::fs::write(&plain, &input).unwrap();
    let metadata = crypto::DriveMetadata::from_file(
        id,
        expected,
        name.to_owned(),
        &mut File::open(plain).unwrap(),
        None,
    )
    .unwrap()
    .seal(&recipient)
    .unwrap();
    let revision = file_command_on(target.clone(), move |client| {
        client
            .upload_with_progress(id, expected, File::open(drive).unwrap(), &metadata, |_| {
                Ok(())
            })
            .map_err(transfer_error)?;
        Ok(catalog_on(client, None, move || Ok(Some(owner)))?
            .revision
            .unwrap())
    })
    .await
    .unwrap();
    let source = links::Source {
        id,
        expected,
        revision,
        ttl: 900,
    };
    let staged = links::create(&target, &journal, source, d.instance).await;
    file_command_on(target.clone(), move |client| {
        client.remove(id).map_err(transfer_error)
    })
    .await
    .unwrap();
    let link_id = staged.unwrap().item.id;
    let identity = journal.identity().unwrap();
    assert!(Journal::at(journal_path.clone(), pq::Identity::generate()).is_err());
    drop(journal);
    let journal = Journal::at(journal_path, identity).unwrap();
    assert!(journal.forget(link_id).is_err());
    let pending = journal.read(link_id).unwrap();
    let lost_ack = journal.read(link_id).unwrap();
    links::publish(&target, &journal, pending, status.clone())
        .await
        .unwrap();
    let first = journal.read(link_id).unwrap();
    assert_eq!(first.item.state, Some(LinkState::Active));
    assert!(!journal.payload(link_id).exists());
    links::publish(&target, &journal, lost_ack, status)
        .await
        .unwrap();
    let mut live = journal.read(link_id).unwrap();
    assert_eq!(live.item.expires, first.item.expires);
    let url = links::url(&live, ip).unwrap();
    let ok = browser(&url, &ca, &sha256(&input), name, false);
    links::refresh(&target, &journal, &mut live, true)
        .await
        .unwrap();
    assert!(links::url(&live, ip).is_err());
    assert_eq!(
        journal.read(link_id).unwrap().item.state,
        Some(LinkState::Revoked)
    );
    let blocked = browser(&url, &ca, &sha256(&input), name, true);
    journal.forget(link_id).unwrap();
    assert!(journal.list().unwrap().0.is_empty());
    assert!(ok && blocked);
}
