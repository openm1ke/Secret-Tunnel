use ipnet::IpNet;
use serde::Deserialize;
use std::{
    io::{self, Read},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
};

const MAX_FILE_BYTES: u64 = 8192;
const MAX_FLOWS: usize = 2048;
const MAX_OUTBOUND_MIB: usize = 8;

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AgentPolicy {
    max_flows: usize,
    outbound_mib: usize,
    require_unprivileged: bool,
    egress: EgressPolicy,
}

impl Default for AgentPolicy {
    fn default() -> Self {
        Self {
            max_flows: MAX_FLOWS,
            outbound_mib: MAX_OUTBOUND_MIB,
            require_unprivileged: false,
            egress: EgressPolicy::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct EgressPolicy {
    public_only: bool,
    allow_cidrs: Vec<String>,
    #[serde(skip)]
    allowed: Vec<IpNet>,
}

impl AgentPolicy {
    pub(crate) fn load() -> io::Result<Self> {
        let Some(home) = std::env::var_os("HOME") else {
            return Ok(Self::default());
        };
        Self::read(&PathBuf::from(home).join(".config/secret-tunnel/agent-policy.json"))
    }

    fn read(path: &Path) -> io::Result<Self> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
        }
        let file = match options.open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => {
                return Err(io::Error::other(format!(
                    "Cannot open agent policy: {error}"
                )))
            }
        };
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
            return Err(io::Error::other(
                "Agent policy must be a regular file of at most 8 KiB",
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.mode() & 0o022 != 0
                || metadata.uid() != 0 && metadata.uid() != unsafe { libc::geteuid() }
            {
                return Err(io::Error::other("Agent policy must belong to the SSH user or root and must not be writable by others"));
            }
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(io::Error::other("Agent policy exceeds 8 KiB"));
        }
        let mut policy: Self = serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::other(format!("Invalid agent policy: {error}")))?;
        policy.validate()?;
        Ok(policy)
    }

    fn validate(&mut self) -> io::Result<()> {
        if !(32..=MAX_FLOWS).contains(&self.max_flows)
            || !(1..=MAX_OUTBOUND_MIB).contains(&self.outbound_mib)
            || self.egress.allow_cidrs.len() > 32
            || (!self.egress.public_only && !self.egress.allow_cidrs.is_empty())
        {
            return Err(io::Error::other(
                "Invalid agent flow limit, queue budget or egress allowlist",
            ));
        }
        self.egress.allowed = self
            .egress
            .allow_cidrs
            .iter()
            .map(|value| {
                let range = value.parse::<IpNet>().map_err(io::Error::other)?;
                if range.prefix_len() == 0 {
                    return Err(io::Error::other(
                        "An agent egress exception must be more specific than /0",
                    ));
                }
                Ok(range)
            })
            .collect::<io::Result<_>>()?;
        Ok(())
    }

    pub(crate) fn flow_limit(&self) -> usize {
        secret_tunnel_mux::socket_capacity(self.max_flows)
    }

    pub(crate) fn outbound_bytes(&self) -> usize {
        self.outbound_mib * 1024 * 1024
    }

    pub(crate) fn egress(&self) -> &EgressPolicy {
        &self.egress
    }

    pub(crate) fn restrict_process(&self) -> io::Result<()> {
        #[cfg(unix)]
        if self.require_unprivileged && unsafe { libc::geteuid() == 0 || libc::getuid() == 0 } {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "The agent policy requires a non-root SSH account",
            ));
        }
        #[cfg(target_os = "linux")]
        if unsafe {
            libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl EgressPolicy {
    pub(crate) fn allows(&self, address: IpAddr) -> bool {
        if !self.public_only {
            return true;
        }
        let address = canonical_address(address);
        self.allowed.iter().any(|range| range.contains(&address)) || public_address(address)
    }
}

fn canonical_address(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(address),
        _ => address,
    }
}

pub(crate) fn public_address(address: IpAddr) -> bool {
    match canonical_address(address) {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a != 0
        && a < 224
        && !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !(a == 100 && (64..=127).contains(&b))
        && !(a == 198 && (18..=19).contains(&b))
        && !(a == 192 && b == 0 && c == 0)
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let [first, second, ..] = ip.segments();
    // Exclude local, transition, special-purpose and documentation prefixes.
    first & 0xe000 == 0x2000
        && first != 0x2002
        && first != 0x3fff
        && !(first == 0x2001 && (second < 0x0200 || second == 0x0db8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_policy_checks_effective_addresses_and_explicit_exceptions() {
        let mut policy: AgentPolicy = serde_json::from_str(
            r#"{
            "max_flows":64, "outbound_mib":2,
            "egress":{"public_only":true,"allow_cidrs":["10.20.30.0/24","fd12:3456::/64"]}
        }"#,
        )
        .unwrap();
        policy.validate().unwrap();
        for allowed in [
            "1.1.1.1",
            "2606:4700::1111",
            "10.20.30.2",
            "::ffff:10.20.30.2",
            "fd12:3456::1",
        ] {
            assert!(
                policy.egress().allows(allowed.parse().unwrap()),
                "{allowed}"
            );
        }
        for blocked in [
            "127.0.0.1",
            "10.20.31.2",
            "169.254.169.254",
            "100.100.100.200",
            "::1",
            "::ffff:127.0.0.1",
            "fe80::2",
            "ff02::1",
            "64:ff9b::a14:1f02",
            "2002:7f00:1::1",
        ] {
            assert!(
                !policy.egress().allows(blocked.parse().unwrap()),
                "{blocked}"
            );
        }
        assert_eq!(policy.outbound_bytes(), 2 * 1024 * 1024);
        assert!(AgentPolicy::default()
            .egress()
            .allows(Ipv4Addr::LOCALHOST.into()));
    }

    #[test]
    fn invalid_budgets_and_exceptions_fail_before_session_start() {
        for invalid in [
            r#"{"max_flows":31}"#,
            r#"{"max_flows":2049}"#,
            r#"{"outbound_mib":0}"#,
            r#"{"egress":{"allow_cidrs":["10.0.0.0/8"]}}"#,
            r#"{"egress":{"public_only":true,"allow_cidrs":["0.0.0.0/0"]}}"#,
            r#"{"egress":{"public_only":true,"allow_cidrs":["localhost"]}}"#,
        ] {
            let mut policy: AgentPolicy = serde_json::from_str(invalid).unwrap();
            assert!(policy.validate().is_err(), "{invalid}");
        }
        assert!(serde_json::from_str::<AgentPolicy>(r#"{"max_flow":64}"#).is_err());
    }
}
