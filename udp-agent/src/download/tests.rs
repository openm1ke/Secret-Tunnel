use super::*;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use secret_tunnel_files::Limits;
use std::io::BufRead;
use std::net::TcpListener;
use std::sync::Arc;
use tempfile::tempdir;

fn write_worker_policy(home: &Path, policy: &[u8]) {
    use std::os::unix::fs::OpenOptionsExt;
    let config = home.join(".config/secret-tunnel");
    fs::create_dir_all(&config).unwrap();
    // Match the installer even on Ubuntu accounts with a group-writable umask.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(config.join("download.json"))
        .unwrap()
        .write_all(policy)
        .unwrap();
}

fn serve(
    listener: TcpListener,
    certified: rcgen::CertifiedKey<rcgen::KeyPair>,
    steps: Vec<(bool, Vec<u8>)>,
) -> std::thread::JoinHandle<()> {
    let tls =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certified.cert.der().clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der())
                    .into(),
            )
            .unwrap();
    let tls = Arc::new(tls);
    std::thread::spawn(move || {
        for (expect_range, response) in steps {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let conn = ServerConnection::new(tls.clone()).unwrap();
            let mut socket = StreamOwned::new(conn, socket);
            let mut request = String::new();
            {
                let mut reader = io::BufReader::new(&mut socket);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    request.push_str(&line);
                }
            }
            assert_eq!(
                request.to_ascii_lowercase().contains("range: bytes="),
                expect_range,
                "{request}"
            );
            if expect_range {
                assert!(request.contains("if-range: \"test\""));
            }
            socket.write_all(&response).unwrap();
            socket.conn.send_close_notify();
            socket.flush().unwrap();
        }
    })
}

fn reply(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut response =
        format!("HTTP/1.1 {status}\r\nConnection: close\r\n{headers}\r\n").into_bytes();
    response.extend_from_slice(body);
    response
}

#[test]
fn persisted_https_download_resumes_and_publishes_to_the_file_store() {
    check_download(false);
}

#[test]
fn changed_https_object_restarts_without_joining_versions() {
    check_download(true);
}

fn check_download(changed: bool) {
    let temp = tempdir().unwrap();
    let home = temp.path();
    write_worker_policy(home, br#"{"staging_bytes":8388608,"jobs":4}"#);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let certified = rcgen::generate_simple_self_signed(vec!["download.example".into()]).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(certified.cert.der().clone()).unwrap();
    let client = || {
        https::builder(roots.clone())
            .unwrap()
            .resolve("download.example", address)
            .build()
            .unwrap()
    };
    let initial = vec![0x42; CHUNK + 512 * 1024];
    let mut expected = initial.clone();
    if changed {
        expected.fill(0x9b);
    }
    let initial_headers = format!("Content-Length: {}\r\nETag: \"test\"\r\n", initial.len());
    let prefix = reply("200 OK", &initial_headers, &initial[..CHUNK]);
    let steps = if changed {
        let changed_headers = format!("Content-Length: {}\r\nETag: \"new\"\r\n", expected.len());
        vec![
            (false, prefix),
            (true, reply("200 OK", &changed_headers, &expected)),
        ]
    } else {
        let headers = format!(
            "Content-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nETag: \"test\"\r\n",
            expected.len() - CHUNK,
            CHUNK,
            expected.len() - 1,
            expected.len(),
        );
        vec![
            (false, prefix),
            (
                true,
                reply("206 Partial Content", &headers, &expected[CHUNK..]),
            ),
        ]
    };
    let server = serve(listener, certified, steps);

    let identity = crypto::pq::Identity::generate();
    let id = ObjectId::new_v4();
    let object;
    let store = Store::open(
        home.join("store"),
        Limits {
            bytes: 4 * CHUNK as u64,
            objects: 4,
        },
    )
    .unwrap();
    {
        let queue = Queue::for_home(home).unwrap();
        let lease = queue.acquire_worker().unwrap();
        assert!(queue.acquire_worker().is_err());
        let job = queue
            .enqueue(
                id,
                Download {
                    url: format!(
                        "https://download.example:{}/file?opaque=value",
                        address.port()
                    ),
                    max_bytes: (2 * CHUNK) as u64,
                    recipient: identity.to_public().to_string(),
                }
                .validated()
                .unwrap(),
            )
            .unwrap();
        assert!(job.view().get("url").is_none());
        object = job.object;
        let started = Instant::now();
        execute(&queue, &store, &client(), job).unwrap();
        // Even a fast localhost source must not bypass the worker budget.
        assert!(started.elapsed() >= Duration::from_millis(475));
        let interrupted = queue.status(id).unwrap();
        assert_eq!(interrupted.received, CHUNK as u64);
        assert_eq!(interrupted.fault, Some(Fault::Network));
        assert!(matches!(
            store.status(object),
            Err(secret_tunnel_files::Error::Rejected(Failure::NotFound))
        ));
        drop(lease);
    }
    {
        let queue = Queue::for_home(home).unwrap();
        let _lease = queue.acquire_worker().unwrap();
        // Simulate bytes in staging that were never included in the checkpoint.
        OpenOptions::new()
            .append(true)
            .open(queue.dir(id).join("input.part"))
            .unwrap()
            .write_all(b"stale tail")
            .unwrap();
        let job = queue.retry(id).unwrap();
        execute(&queue, &store, &client(), job).unwrap();
        assert!(queue.status(id).unwrap().state == State::Ready);
        assert_eq!(queue.info().unwrap()["staging_reserved_bytes"], 0);
        let encrypted: Vec<_> = (0..store.status(object).unwrap().spec.bytes)
            .step_by(CHUNK)
            .flat_map(|offset| store.read(object, offset, MAX_CHUNK).unwrap())
            .collect();
        let plain = home.join("received");
        crypto::decrypt(encrypted.as_slice(), &identity, &plain).unwrap();
        assert_eq!(fs::read(plain).unwrap(), expected);
        queue.forget(id).unwrap();
        assert!(store.status(object).unwrap().ready);
    }
    server.join().unwrap();
}

#[test]
fn download_input_limit_includes_ciphertext_and_scales_to_large_disks() {
    for room in [0, 100, 16384, 16418, 147504, 1 << 20, 256 << 20, u64::MAX] {
        let input = Download::max_input(room);
        if input > 0 {
            assert!(Download::sealed_size(input).unwrap() <= room - input);
            assert!(Download::sealed_size(input + 1).unwrap() > room - (input + 1));
        }
    }
    assert_eq!(Download::max_input(256 << 20) >> 20, 127);
}

#[test]
fn queued_cancel_releases_staging_reservation_and_never_opens_the_source() {
    let temp = tempdir().unwrap();
    write_worker_policy(temp.path(), br#"{"staging_bytes":1048576,"jobs":2}"#);
    let queue = Queue::for_home(temp.path()).unwrap();
    let store = Store::open(
        temp.path().join("store"),
        Limits {
            bytes: 1048576,
            objects: 2,
        },
    )
    .unwrap();
    let make = || {
        Download {
            url: "https://download.example/small".into(),
            max_bytes: 409_600,
            recipient: crypto::pq::Identity::generate().to_public().to_string(),
        }
        .validated()
        .unwrap()
    };
    let id = ObjectId::new_v4();
    let initial = queue.snapshot().unwrap()["max_input_bytes"]
        .as_u64()
        .unwrap();
    assert_eq!(initial, Download::max_input(1048576));
    queue.enqueue(id, make()).unwrap();
    assert!(
        queue.snapshot().unwrap()["max_input_bytes"]
            .as_u64()
            .unwrap()
            < initial
    );
    assert!(matches!(
        queue.enqueue(ObjectId::new_v4(), make()),
        Err(Fault::Limit)
    ));
    let cancelled = queue.cancel(id).unwrap();
    execute(&queue, &store, &https::client().unwrap(), cancelled).unwrap();
    assert_eq!(queue.info().unwrap()["staging_reserved_bytes"], 0);
    queue.forget(id).unwrap();
    assert_eq!(queue.snapshot().unwrap()["max_input_bytes"], initial);
    queue.enqueue(ObjectId::new_v4(), make()).unwrap();
}

#[test]
fn checks_url_and_egress_boundaries() {
    assert!(https::url("https://example.com/file").is_ok());
    for denied in [
        "http://example.com",
        "https://localhost",
        "https://intranet.local",
        "https://example.com/#fragment",
        "https://user:pass@example.com/",
        "https://127.0.0.1/",
        "https://[::1]/",
    ] {
        assert!(https::url(denied).is_err(), "{denied}");
    }
    for denied in [
        "127.0.0.1",
        "169.254.1.1",
        "100.100.100.100",
        "::ffff:10.1.2.3",
        "fd00::7",
    ] {
        assert!(
            !crate::policy::public_address(denied.parse().unwrap()),
            "{denied}"
        );
    }
}

#[test]
fn accepts_chunked_https_but_rejects_an_ambiguous_eof() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let mut trusted = rustls::RootCertStore::empty();
    let certified = rcgen::generate_simple_self_signed(vec!["download.example".into()]).unwrap();
    trusted.add(certified.cert.der().clone()).unwrap();
    let client = https::builder(trusted)
        .unwrap()
        .resolve("download.example", address)
        .build()
        .unwrap();
    let server = serve(
        listener,
        certified,
        vec![
            (
                false,
                reply(
                    "200 OK",
                    "Transfer-Encoding: chunked\r\n",
                    b"3\r\nabc\r\n0\r\n\r\n",
                ),
            ),
            (false, reply("200 OK", "", b"partial file")),
        ],
    );
    let url = format!("https://download.example:{}/file", address.port());
    let mut output = Vec::new();
    https::get(&client, &url, None, 0, 64)
        .unwrap()
        .response
        .read_to_end(&mut output)
        .unwrap();
    assert_eq!(output, b"abc");
    assert!(matches!(
        https::get(&client, &url, None, 0, 64),
        Err(Fault::Source)
    ));
    server.join().unwrap();
}
