//! Only the renewal unit may write keys or answer the HTTP-01 challenge.
//! Commit key and chain in one rename so readers never observe a mismatched pair.
use super::{reject, reply, Config, IDENTITY};
use hyper::{server::conn::http1, service::service_fn, Method, StatusCode};
use hyper_util::rt::TokioIo;
use instant_acme::{
    Account, AuthorizationStatus, ChallengeType, Identifier, LetsEncrypt, NewAccount, NewOrder,
    OrderStatus, RetryPolicy,
};
use rustls::{
    client::{danger::ServerCertVerifier, WebPkiServerVerifier},
    pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer, ServerName, UnixTime},
    RootCertStore, ServerConfig,
};
use std::{
    convert::Infallible,
    fs,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::Arc,
    time::Duration,
};
use tempfile::NamedTempFile;
use tokio::{net::TcpListener, sync::Semaphore, time::timeout};

const ACCOUNT: &str = "/var/lib/st-share-cert/private/account.json";
const CHALLENGE: &str = "/var/www/html/.well-known/acme-challenge";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(super) fn load() -> io::Result<ServerConfig> {
    let bundle = fs::read(IDENTITY)?;
    parse(&bundle, None).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn parse(bundle: &[u8], check: Option<ServerName<'_>>) -> Result<ServerConfig> {
    let certificates =
        CertificateDer::pem_slice_iter(bundle).collect::<std::result::Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_slice(bundle)?;
    if let Some(name) = check {
        let (leaf, issuers) = certificates.split_first().ok_or("missing certificate")?;
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        WebPkiServerVerifier::builder(Arc::new(roots))
            .build()?
            .verify_server_cert(leaf, issuers, &name, &[], UnixTime::now())?;
    }
    Ok(ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certificates, key)?)
}

fn save(path: &str, bytes: &[u8], mode: u32) -> Result<()> {
    let dir = Path::new(path).parent().unwrap();
    let mut next = NamedTempFile::new_in(dir)?;
    next.write_all(bytes)?;
    next.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    next.as_file().sync_all()?;
    next.persist(path)?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

pub(super) async fn renew(config: &Config) -> io::Result<()> {
    let name = ServerName::IpAddress(config.ip.into());
    if let Ok(meta) = fs::metadata(IDENTITY) {
        if meta
            .modified()?
            .elapsed()
            .is_ok_and(|age| age < Duration::from_secs(48 * 3600))
            && parse(&fs::read(IDENTITY)?, Some(name.clone())).is_ok()
        {
            return Ok(());
        }
    }
    // Never print ACME bodies, key authorization, private keys or credentials.
    let bundle = obtain(config)
        .await
        .map_err(|_| io::Error::other("ACME order failed"))?;
    parse(&bundle, Some(name)).map_err(|_| io::Error::other("Certificate validation failed"))?;
    save(IDENTITY, &bundle, 0o640).map_err(|_| io::Error::other("Cannot save certificate"))
}

async fn obtain(config: &Config) -> Result<Vec<u8>> {
    let builder = Account::builder()?;
    let account = match fs::read(ACCOUNT) {
        Ok(saved) => {
            builder
                .from_credentials(serde_json::from_slice(&saved)?)
                .await?
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let (account, credentials) = builder
                .create(
                    &NewAccount {
                        contact: &[],
                        terms_of_service_agreed: true,
                        only_return_existing: false,
                    },
                    LetsEncrypt::Production.url().to_owned(),
                    None,
                )
                .await?;
            save(ACCOUNT, &serde_json::to_vec(&credentials)?, 0o600)?;
            account
        }
        Err(e) => return Err(e.into()),
    };
    let ids = [Identifier::Ip(config.ip.into())];
    let mut order = account
        .new_order(&NewOrder::new(&ids).profile("shortlived"))
        .await?;
    let mut challenges = Vec::new();
    let mut authorizations = order.authorizations();
    while let Some(auth) = authorizations.next().await {
        let mut auth = auth?;
        match auth.status {
            AuthorizationStatus::Valid => continue,
            AuthorizationStatus::Pending => (),
            _ => return Err("unexpected authorization".into()),
        }
        let mut proof = auth
            .challenge(ChallengeType::Http01)
            .ok_or("HTTP-01 unavailable")?;
        let value = proof.key_authorization();
        challenges.push(challenge(config, &proof.token, value.as_str()).await?);
        proof.set_ready().await?;
    }
    if order.poll_ready(&RetryPolicy::default()).await? != OrderStatus::Ready {
        return Err("authorization failed".into());
    }
    drop(challenges);
    let key = order.finalize().await?;
    let chain = order.poll_certificate(&RetryPolicy::default()).await?;
    Ok(format!("{chain}\n{key}").into_bytes())
}

struct Proof {
    _file: Option<tempfile::TempPath>,
    listener: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for Proof {
    fn drop(&mut self) {
        if let Some(task) = self.listener.take() {
            task.abort();
        }
    }
}

async fn challenge(config: &Config, token: &str, value: &str) -> Result<Proof> {
    if !(16..=256).contains(&token.len())
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("invalid challenge".into());
    }
    if config.webroot {
        let mut tmp = NamedTempFile::new_in(CHALLENGE)?;
        tmp.write_all(value.as_bytes())?;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o644))?;
        let path = Path::new(CHALLENGE).join(token);
        tmp.persist_noclobber(&path)?;
        return Ok(Proof {
            _file: Some(tempfile::TempPath::try_from_path(path)?),
            listener: None,
        });
    }
    let listener = TcpListener::bind((config.ip, 80)).await?;
    let target = format!("/.well-known/acme-challenge/{token}");
    let answer = value.to_owned();
    let task = tokio::spawn(async move {
        let permits = Arc::new(Semaphore::new(16));
        while let Ok((tcp, _)) = listener.accept().await {
            let Ok(slot) = permits.clone().try_acquire_owned() else {
                continue;
            };
            let (path, body) = (target.clone(), answer.clone());
            tokio::spawn(async move {
                let _slot = slot;
                let service = service_fn(move |req| {
                    let result = if req.method() == Method::GET && req.uri() == path.as_str() {
                        reply(StatusCode::OK, "text/plain", body.clone().into())
                    } else {
                        reject(StatusCode::NOT_FOUND)
                    };
                    async move { Ok::<_, Infallible>(result) }
                });
                let mut http = http1::Builder::new();
                http.keep_alive(false).max_buf_size(16384);
                let _ = timeout(
                    Duration::from_secs(5),
                    http.serve_connection(TokioIo::new(tcp), service),
                )
                .await;
            });
        }
    });
    Ok(Proof {
        _file: None,
        listener: Some(task),
    })
}
