//! Utility sessions may reuse desktop known_hosts, but never learn a new key silently.
use super::{ssh_key, EmbeddedOptions, EmbeddedServer};
use russh::keys::known_hosts::known_host_keys_path;
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
pub enum HostTrust {
    Pinned,
    DesktopKnownHosts,
}

fn verify_host(
    server: &mut EmbeddedServer,
    pin: &mut Option<String>,
    policy: HostTrust,
    known_hosts: Option<&Path>,
) -> Result<(), String> {
    let value = pin.as_deref().unwrap_or("");
    if !value.trim().is_empty() {
        if !value
            .parse::<ssh_key::Fingerprint>()
            .is_ok_and(|f| f.algorithm() == ssh_key::HashAlg::Sha256)
        {
            return Err(format!(
                "Проверьте отпечаток ключа SSH-хоста в профиле сервера «{}».",
                server.name
            ));
        }
    } else {
        if !matches!(
            server.strict_host_key_checking.as_str(),
            "yes" | "accept-new"
        ) {
            return Err(format!(
                "Включите проверку ключа SSH-хоста в профиле сервера «{}».",
                server.name
            ));
        }
        if policy == HostTrust::Pinned {
            return Err(format!(
                "Не подтверждён ключ сервера «{}». Откройте «Серверы» и проверьте соединение.",
                server.name
            ));
        }
        let recorded = known_hosts.is_some_and(|path| {
            let Ok(keys) = known_host_keys_path(&server.host, server.port, path) else {
                return false;
            };
            // Exactly the same port-scoping rule as the authenticated SSH handshake.
            if !keys.is_empty() {
                return true;
            }
            server.port != 22
                && known_host_keys_path(&server.host, 22, path).is_ok_and(|keys| !keys.is_empty())
        });
        if !recorded {
            return Err(format!(
                "Не подтверждён ключ сервера «{}». Откройте «Серверы» и проверьте соединение.",
                server.name
            ));
        }
        *pin = None;
    }
    // Even an accept-new profile is read-only here: the actual received key
    // must match its pin or known_hosts during each handshake, including jumps.
    server.strict_host_key_checking = "yes".into();
    Ok(())
}

pub fn verified_route(
    mut server: EmbeddedServer,
    mut options: EmbeddedOptions,
    policy: HostTrust,
) -> Result<(EmbeddedServer, EmbeddedOptions), String> {
    let path = std::env::home_dir().map(|p| p.join(".ssh/known_hosts"));
    for hop in &mut options.jumps {
        verify_host(
            &mut hop.server,
            &mut hop.host_key_sha256,
            policy,
            path.as_deref(),
        )?;
    }
    verify_host(
        &mut server,
        &mut options.host_key_sha256,
        policy,
        path.as_deref(),
    )?;
    let first = options.jumps.first().map_or(&server, |hop| &hop.server);
    if first.host.eq_ignore_ascii_case("localhost")
        || first
            .host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
    {
        options.bind_physical_interface = false;
    }
    Ok((server, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn server() -> EmbeddedServer {
        EmbeddedServer {
            name: "Fixture".into(),
            host: "203.0.113.1".into(),
            port: 2222,
            user: "demo".into(),
            key_path: "fixture".into(),
            strict_host_key_checking: "accept-new".into(),
        }
    }
    #[test]
    fn existing_desktop_records_work_without_a_profile_pin_and_never_enable_tofu() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let key =
            russh::keys::PrivateKey::random(&mut rand::rng(), ssh_key::Algorithm::Ed25519).unwrap();
        let public = key.public_key().to_openssh().unwrap();
        std::fs::write(&path, format!("203.0.113.1 {public}\n")).unwrap();
        for original in [None, Some(String::new())] {
            let mut s = server();
            let mut pin = original;
            verify_host(&mut s, &mut pin, HostTrust::DesktopKnownHosts, Some(&path)).unwrap();
            assert!(pin.is_none());
            assert_eq!(s.strict_host_key_checking, "yes");
        }
        let mut s = server();
        let mut pin = None;
        assert!(verify_host(&mut s, &mut pin, HostTrust::Pinned, Some(&path)).is_err());
        s.host = "198.51.100.1".into();
        assert!(verify_host(&mut s, &mut pin, HostTrust::DesktopKnownHosts, Some(&path)).is_err());
    }
    #[test]
    fn explicit_pins_remain_authoritative_and_unverified_profiles_stay_rejected() {
        let key =
            russh::keys::PrivateKey::random(&mut rand::rng(), ssh_key::Algorithm::Ed25519).unwrap();
        let mut s = server();
        let mut pin = Some(
            key.public_key()
                .fingerprint(ssh_key::HashAlg::Sha256)
                .to_string(),
        );
        verify_host(&mut s, &mut pin, HostTrust::Pinned, None).unwrap();
        assert!(pin.is_some());
        // An explicit pin authenticates the host even if an old profile's
        // known_hosts mode was disabled; utility sessions still force yes.
        s.strict_host_key_checking = "no".into();
        verify_host(&mut s, &mut pin, HostTrust::DesktopKnownHosts, None).unwrap();
        assert_eq!(s.strict_host_key_checking, "yes");
        s.strict_host_key_checking = "no".into();
        let mut no_pin = None;
        assert!(verify_host(&mut s, &mut no_pin, HostTrust::DesktopKnownHosts, None).is_err());
        s.strict_host_key_checking = "yes".into();
        pin = Some("SHA256:invalid".into());
        assert!(verify_host(&mut s, &mut pin, HostTrust::DesktopKnownHosts, None).is_err());
    }
}
