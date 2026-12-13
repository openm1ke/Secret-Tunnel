//! Public reader. No Drive path, SSH key, write endpoint or owner socket API.
mod certificate;
#[cfg(test)]
mod tests;

use http_body_util::{BodyExt, Full, StreamBody};
use hyper::{
    body::{Bytes, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
    Method, Request, Response, StatusCode,
};
use hyper_util::rt::TokioIo;
use secret_tunnel_files::bandwidth::RateClock;
use secret_tunnel_files::share_control::{ENVELOPE_ALLOWANCE, MAX_FILE};
use serde::Deserialize;
use std::{convert::Infallible, fs, io, net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UnixStream},
    sync::Semaphore,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

const IDENTITY: &str = "/var/lib/st-share-cert/live/identity.pem";
const READER: &str = "/run/st-share/read.sock";
const PUBLIC: &str = "/opt/secret-tunnel-share/current/dist";
const PROBE: &str = "/.well-known/secret-tunnel-share";
type Body = http_body_util::combinators::UnsyncBoxBody<Bytes, Infallible>;
type Budget = Arc<tokio::sync::Mutex<RateClock>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    ip: Ipv4Addr,
    worker_uid: u32,
    instance: String,
    webroot: bool,
}

pub(super) fn run(issue: bool) -> io::Result<()> {
    let own = unsafe { libc::geteuid() };
    let config: Config = serde_json::from_slice(&fs::read("/etc/st-share/https.json")?)?;
    if own == 0
        || own == config.worker_uid
        || config.worker_uid == 0
        || !crate::policy::public_address(config.ip.into())
        || config.instance.len() != 32
        || !config.instance.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    unsafe {
        libc::umask(0o077);
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            if issue {
                timeout(Duration::from_secs(150), certificate::renew(&config)).await?
            } else {
                serve(config).await
            }
        })
}

struct Site {
    config: Config,
    files: Vec<(&'static str, &'static str, Bytes)>,
    objects: Arc<Semaphore>,
    budget: Budget,
}

// Keep the budget charged until hyper has released the last slice. A permit
// dropped after reading the Unix socket would not bound slow HTTPS downloads.
struct Transfer {
    body: Vec<u8>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl AsRef<[u8]> for Transfer {
    fn as_ref(&self) -> &[u8] {
        &self.body
    }
}

fn reply(code: StatusCode, mime: &str, body: Bytes) -> Response<Body> {
    Response::builder().status(code)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL,"no-store")
        .header(header::CONTENT_LENGTH,body.len())
        .header("X-Content-Type-Options","nosniff")
        .header("Referrer-Policy","no-referrer")
        .header("Cross-Origin-Resource-Policy","same-origin")
        .header("Content-Security-Policy","default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
        .body(Full::new(body).boxed_unsync()).unwrap()
}

// All readers share one ceiling. Slices retain the original semaphore
// permit, including when a slow client stalls or disconnects mid-frame.
fn paced_object(data: Bytes, budget: Budget) -> Body {
    let frames = futures_util::stream::unfold((data, budget), |(mut data, budget)| async move {
        if data.is_empty() {
            return None;
        }
        let part = data.split_to(data.len().min(32 * 1024));
        // One cancellable wait per reader, served in FIFO order. Only
        // commit a reservation if hyper actually receives the frame.
        let mut clock = budget.lock().await;
        let mut scheduled = clock.clone();
        let delay = scheduled.reserve(
            std::time::Instant::now(),
            part.len(),
            crate::BACKGROUND_KIB_S,
        );
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        *clock = scheduled;
        drop(clock);
        Some((
            Ok::<_, Infallible>(hyper::body::Frame::data(part)),
            (data, budget),
        ))
    });
    StreamBody::new(frames).boxed_unsync()
}

fn reject(status: StatusCode) -> Response<Body> {
    reply(status, "text/plain", Bytes::new())
}

impl Site {
    fn load(config: Config) -> io::Result<Self> {
        let mut files = Vec::new();
        for (path, name, mime) in [
            ("/", "index.html", "text/html; charset=utf-8"),
            ("/logo.svg", "logo.svg", "image/svg+xml"),
            ("/viewer.js", "viewer.js", "text/javascript; charset=utf-8"),
            (
                "/receive.js",
                "receive.js",
                "text/javascript; charset=utf-8",
            ),
            ("/styles.css", "styles.css", "text/css; charset=utf-8"),
        ] {
            let bytes = fs::read(format!("{PUBLIC}/{name}"))?;
            if bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            files.push((path, mime, Bytes::from(bytes)));
        }
        Ok(Self {
            config,
            files,
            objects: Arc::new(Semaphore::new(4)),
            budget: Budget::default(),
        })
    }

    async fn handle<B>(&self, req: Request<B>) -> Response<Body> {
        let headers = req.headers();
        if req.method() != Method::GET {
            return reject(StatusCode::METHOD_NOT_ALLOWED);
        }
        if req.uri().query().is_some()
            || req.uri().authority().is_some()
            || headers.get(header::HOST).and_then(|v| v.to_str().ok())
                != Some(&format!("{}:8443", self.config.ip))
            || headers.get_all(header::HOST).iter().count() != 1
            || [header::COOKIE, header::TRANSFER_ENCODING, header::RANGE]
                .iter()
                .any(|k| headers.contains_key(k))
            || headers
                .get(header::CONTENT_LENGTH)
                .is_some_and(|v| v != "0")
        {
            return reject(StatusCode::BAD_REQUEST);
        }
        let path = req.uri().path();
        if !headers.contains_key(header::AUTHORIZATION) {
            if path == PROBE {
                let body = format!(
                    "STSHARE1 {} {}",
                    env!("CARGO_PKG_VERSION"),
                    self.config.instance
                );
                return reply(StatusCode::OK, "text/plain", body.into());
            }
            if let Some((_, mime, bytes)) = self.files.iter().find(|f| f.0 == path) {
                return reply(StatusCode::OK, mime, bytes.clone());
            }
        }
        if path != "/v1/object"
            || headers.contains_key(header::REFERER)
            || headers.contains_key("purpose")
            || headers.contains_key("sec-purpose")
            || headers.get_all(header::AUTHORIZATION).iter().count() != 1
        {
            return reject(StatusCode::NOT_FOUND);
        }
        let Some(token) = headers[header::AUTHORIZATION]
            .to_str()
            .ok()
            .and_then(|s| s.strip_prefix("Bearer "))
        else {
            return reject(StatusCode::NOT_FOUND);
        };
        if token.len() != 64
            || !token
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return reject(StatusCode::NOT_FOUND);
        }
        match timeout(Duration::from_secs(12), self.object(token)).await {
            Ok(Ok(data)) => {
                let mut result = reply(StatusCode::OK, "application/octet-stream", data.clone());
                *result.body_mut() = paced_object(data, self.budget.clone());
                result.headers_mut().insert(
                    header::CONTENT_DISPOSITION,
                    header::HeaderValue::from_static("attachment; filename=\"snapshot.age\""),
                );
                result
            }
            Ok(Err(e)) if e.kind() == io::ErrorKind::UnexpectedEof => reject(StatusCode::NOT_FOUND),
            _ => reject(StatusCode::SERVICE_UNAVAILABLE),
        }
    }

    async fn object(&self, token: &str) -> io::Result<Bytes> {
        let permit = self
            .objects
            .clone()
            .try_acquire_owned()
            .map_err(|_| io::ErrorKind::WouldBlock)?;
        let mut socket = UnixStream::connect(READER).await?;
        if socket.peer_cred()?.uid() != self.config.worker_uid {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        socket.write_all(token.as_bytes()).await?;
        socket.shutdown().await?;
        let size = socket.read_u64().await?;
        if !(1..=MAX_FILE + ENVELOPE_ALLOWANCE).contains(&size) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut buf = vec![0; size as usize];
        socket.read_exact(&mut buf).await?;
        Ok(Bytes::from_owner(Transfer {
            body: buf,
            _permit: permit,
        }))
    }
}

async fn serve(config: Config) -> io::Result<()> {
    let site = Arc::new(Site::load(config)?);
    let mut tls = TlsAcceptor::from(Arc::new(certificate::load()?));
    let listener = TcpListener::bind((site.config.ip, 8443)).await?;
    // A browser may open several connections while loading the page and worker.
    let permits = Arc::new(Semaphore::new(32));
    let mut reload = tokio::time::interval(Duration::from_secs(60));
    loop {
        tokio::select! {
            _=reload.tick()=>{
                if let Ok(next)=certificate::load(){tls=TlsAcceptor::from(Arc::new(next));}
            }
            incoming=listener.accept()=>{
                let (tcp,_)=incoming?;
                let Ok(permit)=permits.clone().try_acquire_owned() else {continue};
                let acceptor=tls.clone();
                let site=site.clone();
                tokio::spawn(async move {
                    let _slot=permit;
                    let Ok(Ok(stream))=timeout(Duration::from_secs(5),acceptor.accept(tcp)).await else{return};
                    let service=service_fn(move |request: Request<Incoming>| {
                        let site=site.clone();
                        async move {Ok::<_,Infallible>(site.handle(request).await)}
                    });
                    let mut http=http1::Builder::new();
                    http.keep_alive(false).max_buf_size(16384);
                    http.timer(hyper_util::rt::TokioTimer::new()).header_read_timeout(Duration::from_secs(5));
                    let _=timeout(Duration::from_secs(120),http.serve_connection(TokioIo::new(stream), service)).await;
                });
            }
        }
    }
}
