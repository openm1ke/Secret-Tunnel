use super::*;
use http_body_util::BodyExt;

fn site() -> Site {
    Site {
        config: Config {
            ip: "192.0.2.1".parse().unwrap(),
            worker_uid: 123,
            instance: "a".repeat(32),
            webroot: false,
        },
        files: vec![("/", "text/html", Bytes::from_static(b"viewer"))],
        objects: Arc::new(Semaphore::new(0)),
        budget: Budget::default(),
    }
}

#[tokio::test]
async fn cancelled_reader_releases_capacity_and_pending_timer() {
    let budget = Budget::default();
    let slots = Arc::new(Semaphore::new(1));
    let data = Bytes::from_owner(Transfer {
        body: vec![0; 65536],
        _permit: slots.clone().try_acquire_owned().unwrap(),
    });
    let mut body = paced_object(data, budget.clone());
    assert!(futures_util::poll!(body.frame()).is_pending());
    assert_eq!(slots.available_permits(), 0);
    drop(body);
    assert_eq!(slots.available_permits(), 1);
    assert!(budget.try_lock().is_ok());
}

#[tokio::test]
async fn simultaneous_readers_share_the_limit_and_keep_their_own_contents() {
    let site = site();
    let a = Bytes::from(vec![1; 192 * 1024]);
    let b = Bytes::from(vec![2; 192 * 1024 + 17]);
    let first = paced_object(a.clone(), site.budget.clone());
    let second = paced_object(b.clone(), site.budget.clone());
    let start = std::time::Instant::now();
    let (one, two) = tokio::join!(first.collect(), second.collect());
    assert!(start.elapsed() >= Duration::from_millis(170));
    assert_eq!(one.unwrap().to_bytes(), a);
    assert_eq!(two.unwrap().to_bytes(), b);
}

fn request(path: &str) -> Request<()> {
    Request::get(path)
        .header(header::HOST, "192.0.2.1:8443")
        .body(())
        .unwrap()
}

#[tokio::test]
async fn health_check_matches_instance_and_rejects_misrouted_requests() {
    let site = site();
    let result = site.handle(request(PROBE)).await;
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(result.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        result.into_body().collect().await.unwrap().to_bytes(),
        format!(
            "STSHARE1 {} {}",
            env!("CARGO_PKG_VERSION"),
            site.config.instance
        )
    );
    let mut duplicates = request("/");
    duplicates.headers_mut().append(
        header::HOST,
        header::HeaderValue::from_static("other.invalid"),
    );
    assert_eq!(
        site.handle(duplicates).await.status(),
        StatusCode::BAD_REQUEST
    );
    for path in [
        "/?token=x",
        "/files",
        "/v1/object",
        "/share.json",
        "/v1/object?token=x",
        "/.env",
    ] {
        assert!(!site.handle(request(path)).await.status().is_success());
    }
    let mut head = request("/");
    *head.method_mut() = Method::HEAD;
    assert_eq!(
        site.handle(head).await.status(),
        StatusCode::METHOD_NOT_ALLOWED
    );
}

#[tokio::test]
async fn object_authentication_is_strict_before_any_socket_access() {
    let site = site();
    let mut auth = request("/v1/object");
    let value = header::HeaderValue::from_str(&format!("Bearer {}", "a".repeat(64))).unwrap();
    auth.headers_mut()
        .insert(header::AUTHORIZATION, value.clone());
    // Valid shape, no capacity to read. Every other case must stop before that point.
    assert_eq!(
        site.handle(auth.clone()).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    for name in [
        header::REFERER,
        header::COOKIE,
        header::RANGE,
        header::AUTHORIZATION,
        header::HeaderName::from_static("sec-purpose"),
    ] {
        let mut bad = auth.clone();
        bad.headers_mut().append(name, value.clone());
        assert!(site.handle(bad).await.status().is_client_error());
    }
    for raw in ["Bearer broken", "bearer x", "Basic hidden"] {
        let mut bad = request("/v1/object");
        bad.headers_mut()
            .insert(header::AUTHORIZATION, raw.parse().unwrap());
        assert!(site.handle(bad).await.status().is_client_error());
    }
}

#[test]
fn memory_stays_charged_until_the_client_finishes() {
    let slots = Arc::new(Semaphore::new(1));
    let body = Bytes::from_owner(Transfer {
        body: vec![1; 16],
        _permit: slots.clone().try_acquire_owned().unwrap(),
    });
    let second = body.slice(8..);
    drop(body);
    assert_eq!(slots.available_permits(), 0);
    drop(second);
    assert_eq!(slots.available_permits(), 1);
}
