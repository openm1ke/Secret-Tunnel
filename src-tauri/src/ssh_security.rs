//! Observed handshake metadata only. Never retain KEX secrets or credentials.
use russh::Names;
use serde::Serialize;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Serialize)]
pub struct Algorithms {
    kex: String,
    cipher: String,
    host_key: String,
    strict_kex: bool,
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    Pinned,
    KnownHosts,
    AcceptedNew,
    #[default]
    Unverified,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Hop {
    pub name: String,
    pub trust: Trust,
    pub algorithms: Option<Algorithms>,
}

#[derive(Debug)]
pub struct HopObserver(Mutex<Hop>);
impl HopObserver {
    pub fn new(name: &str) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Hop {
            name: name.into(),
            ..Default::default()
        })))
    }
    pub fn trust(&self, trust: Trust) {
        if let Ok(mut hop) = self.0.lock() {
            hop.trust = trust;
        }
    }
    pub fn negotiated(&self, names: &Names) {
        if let Ok(mut hop) = self.0.lock() {
            // Replace on rekey: a preference is never presented as a negotiated cipher.
            hop.algorithms = Some(Algorithms {
                kex: names.kex.as_ref().into(),
                cipher: names.cipher.as_ref().into(),
                host_key: names.key.to_string(),
                strict_kex: names.strict_kex(),
            });
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Session {
    pub hops: Vec<Arc<HopObserver>>,
    pub bootstrap_dns: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub hops: Vec<Hop>,
    pub bootstrap_dns: bool,
}
impl Session {
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            hops: self
                .hops
                .iter()
                .map(|hop| hop.0.lock().map(|v| v.clone()).unwrap_or_default())
                .collect(),
            bootstrap_dns: self.bootstrap_dns,
        }
    }
}
