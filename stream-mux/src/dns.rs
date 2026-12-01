//! DNS policy is negotiated once per authenticated SSH data session.
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DomainDns {
    #[default]
    System,
    Selected,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DnsPolicy {
    #[serde(default = "default_resolver")]
    pub resolver: Ipv4Addr,
    #[serde(default)]
    pub domains: DomainDns,
}

pub fn default_resolver() -> Ipv4Addr {
    Ipv4Addr::new(1, 1, 1, 1)
}
impl Default for DnsPolicy {
    fn default() -> Self {
        Self {
            resolver: default_resolver(),
            domains: DomainDns::System,
        }
    }
}
impl DnsPolicy {
    pub fn validate(&self) -> Result<(), String> {
        if self.resolver.octets()[0] == 0
            || self.resolver.octets()[0] >= 224
            || self.resolver.is_broadcast()
        {
            return Err("Укажите IPv4-адрес DNS-сервера, доступного с выхода SSH".into());
        }
        Ok(())
    }
    pub fn endpoint(self) -> SocketAddr {
        SocketAddr::new(IpAddr::V4(self.resolver), 53)
    }
}
