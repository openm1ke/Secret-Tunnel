use super::{Fault, Resume};
use reqwest::blocking::{Client, Response};
use reqwest::dns::{Name, Resolve, Resolving};
use reqwest::header::{
    ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_RANGE, ETAG, IF_RANGE, RANGE, TRANSFER_ENCODING,
};
use reqwest::{redirect, StatusCode, Url};
use std::error::Error;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::Duration;

struct PublicDns;

#[derive(Debug)]
struct AddressPolicy;

impl fmt::Display for AddressPolicy {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("The source has no permitted public address")
    }
}

impl Error for AddressPolicy {}

fn fetch_error(error: reqwest::Error) -> Fault {
    if error.is_redirect() {
        return Fault::Source;
    }
    let mut cause = error.source();
    while let Some(error) = cause {
        if error.is::<AddressPolicy>() {
            return Fault::AddressPolicy;
        }
        cause = error.source();
    }
    Fault::Network
}

impl Resolve for PublicDns {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let addresses: Vec<_> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|address| crate::policy::public_address(address.ip()))
                .collect();
            if addresses.is_empty() {
                return Err(AddressPolicy.into());
            }
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

pub(super) fn url(input: &str) -> Result<Url, Fault> {
    if input.len() > 2048 {
        return Err(Fault::Invalid);
    }
    let url = Url::parse(input).map_err(|_| Fault::Invalid)?;
    check_url(&url).then_some(url).ok_or(Fault::Invalid)
}

fn check_url(url: &Url) -> bool {
    url.as_str().len() <= 2048
        && url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.domain().is_some_and(|host| {
            let host = host.trim_end_matches('.');
            host.contains('.') && !host.ends_with(".localhost") && !host.ends_with(".local")
        })
}

pub(super) fn client() -> io::Result<Client> {
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    builder(roots)?.build().map_err(io::Error::other)
}

pub(super) fn builder(
    roots: rustls::RootCertStore,
) -> io::Result<reqwest::blocking::ClientBuilder> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(io::Error::other)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .no_proxy()
        .referer(false)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .dns_resolver(Arc::new(PublicDns))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !check_url(attempt.url()) {
                attempt.error("Download redirect rejected")
            } else {
                attempt.follow()
            }
        })))
}

pub(super) struct Body {
    pub(super) response: Response,
    pub(super) offset: u64,
    pub(super) length: Option<u64>,
    pub(super) resume: Option<Resume>,
}

pub(super) fn get(
    client: &Client,
    source: &str,
    saved: Option<&Resume>,
    offset: u64,
    cap: u64,
) -> Result<Body, Fault> {
    let request = || client.get(source).header(ACCEPT_ENCODING, "identity");
    if let Some(saved) = saved.filter(|saved| offset > 0 && offset < saved.total) {
        // Resume at the exact previously validated final URL. Never combine
        // ranges that came from two different representations.
        let mut range = client.get(&saved.url).header(ACCEPT_ENCODING, "identity");
        range = range
            .header(RANGE, format!("bytes={offset}-"))
            .header(IF_RANGE, &saved.etag);
        let response = range.send().map_err(fetch_error)?;
        if let Some(body) = resumed(response, saved, offset, cap)? {
            return Ok(body);
        }
    }
    let response = request().send().map_err(fetch_error)?;
    fresh(response, cap)
}

fn resumed(
    response: Response,
    saved: &Resume,
    offset: u64,
    cap: u64,
) -> Result<Option<Body>, Fault> {
    if response.status() == StatusCode::OK && response.url().as_str() == saved.url {
        return fresh(response, cap).map(Some);
    }
    if response.status() == StatusCode::OK || response.status() == StatusCode::RANGE_NOT_SATISFIABLE
    {
        return Ok(None);
    }
    if response.status() != StatusCode::PARTIAL_CONTENT {
        return Err(Fault::Source);
    }
    let expected = format!("bytes {offset}-{}/{}", saved.total - 1, saved.total);
    if response.url().as_str() != saved.url
        || response.content_length() != Some(saved.total - offset)
        || response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            != Some(&expected)
        || strong_etag(&response).as_deref() != Some(saved.etag.as_str())
    {
        return Ok(None);
    }
    check_encoding(&response)?;
    if saved.total > cap {
        return Err(Fault::Limit);
    }
    Ok(Some(Body {
        response,
        offset,
        length: Some(saved.total),
        resume: Some(saved.clone()),
    }))
}

fn fresh(response: Response, cap: u64) -> Result<Body, Fault> {
    if response.status() != StatusCode::OK {
        return Err(Fault::Source);
    }
    check_encoding(&response)?;
    let length = response.content_length();
    let chunked = response
        .headers()
        .get(TRANSFER_ENCODING)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"chunked"));
    // A close-delimited response cannot distinguish a complete file from
    // an interrupted connection. Hyper validates explicit chunk framing.
    if length.is_none() && !chunked {
        return Err(Fault::Source);
    }
    if length.is_some_and(|bytes| bytes > cap) {
        return Err(Fault::Limit);
    }
    let resume = length
        .zip(strong_etag(&response))
        .map(|(total, etag)| Resume {
            total,
            etag,
            url: response.url().as_str().to_owned(),
        });
    Ok(Body {
        response,
        offset: 0,
        length,
        resume,
    })
}

fn check_encoding(response: &Response) -> Result<(), Fault> {
    if response
        .headers()
        .get_all(CONTENT_ENCODING)
        .iter()
        .any(|v| v.as_bytes() != b"identity")
    {
        return Err(Fault::Source);
    }
    Ok(())
}

fn strong_etag(response: &Response) -> Option<String> {
    let tag = response.headers().get(ETAG)?.to_str().ok()?;
    let value = tag.strip_prefix('"')?.strip_suffix('"')?;
    (tag.len() <= 512
        && value
            .bytes()
            .all(|c| c == 0x21 || (0x23..=0x7e).contains(&c)))
    .then(|| tag.to_owned())
}
