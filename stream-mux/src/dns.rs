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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DnsPolicy {
    #[serde(default = "default_resolver")]
    pub resolver: Ipv4Addr,
    #[serde(default)]
    pub domains: DomainDns,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<DnsTls>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DnsTls {
    pub server_name: String,
    #[serde(default = "default_tls_port")]
    pub port: u16,
}
fn default_tls_port() -> u16 {
    853
}

pub fn default_resolver() -> Ipv4Addr {
    Ipv4Addr::new(1, 1, 1, 1)
}
impl Default for DnsPolicy {
    fn default() -> Self {
        Self {
            resolver: default_resolver(),
            domains: DomainDns::System,
            tls: None,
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
        if let Some(tls) = &self.tls {
            let name = &tls.server_name;
            let valid = !name.is_empty()
                && name.len() <= 253
                && name.split('.').all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                });
            if !valid || tls.port == 0 {
                return Err("Укажите TLS-имя DNS-сервера и порт DoT".into());
            }
            if self.domains != DomainDns::Selected {
                return Err("Для DoT включите выбранный DNS для доменных адресов SOCKS".into());
            }
        }
        Ok(())
    }
    pub fn endpoint(&self) -> SocketAddr {
        SocketAddr::new(IpAddr::V4(self.resolver), 53)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_policy_defaults_to_plain_dns_and_tls_requires_selected() {
        let plain: DnsPolicy = serde_json::from_str(r#"{"resolver":"9.9.9.9"}"#).unwrap();
        assert_eq!(plain.domains, DomainDns::System);
        assert!(plain.tls.is_none());
        let mut policy:DnsPolicy=serde_json::from_str(r#"{"resolver":"1.1.1.1","domains":"selected","tls":{"server_name":"one.one.one.one"}}"#).unwrap();
        assert_eq!(policy.tls.as_ref().unwrap().port, 853);
        assert!(policy.validate().is_ok());
        policy.domains = DomainDns::System;
        assert!(policy.validate().is_err());
    }
    #[test]
    fn tls_names_reject_urls_addresses_controls_and_empty_labels() {
        for name in [
            "",
            "https://dns.test",
            "dns..test",
            "-dns.test",
            "dns-.test",
            "dns.test\n",
            "dñs.test",
            "dns.test:853",
        ] {
            let policy = DnsPolicy {
                domains: DomainDns::Selected,
                tls: Some(DnsTls {
                    server_name: name.into(),
                    port: 853,
                }),
                ..Default::default()
            };
            assert!(policy.validate().is_err(), "{name:?}");
        }
    }
}
