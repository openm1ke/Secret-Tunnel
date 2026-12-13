//! The SSH file routes are separate from STMUX. Regulate file payloads
//! here so they never have to queue behind a bulk file in the same socket.
use crate::embedded_ssh;
use secret_tunnel_files::bandwidth::{Direction, RateClock};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const ACTIVE_KIB_S: u32 = 512;
const DELAYED_KIB_S: u32 = 128;
const HOLD: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Deserialize, Serialize, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Policy {
    pub(super) limit_kib_s: u32,
    pub(super) prioritize_tunnel: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            limit_kib_s: 0,
            prioritize_tunnel: true,
        }
    }
}

impl Policy {
    fn validate(self) -> Result<Self, String> {
        if matches!(
            self.limit_kib_s,
            0 | 256 | 512 | 1024 | 2048 | 4096 | 8192 | 16384
        ) {
            Ok(self)
        } else {
            Err("Выберите скорость передачи файлов из списка.".into())
        }
    }

    fn rate(self, active: bool, delayed: bool) -> u32 {
        if active && self.prioritize_tunnel {
            let cap = if delayed { DELAYED_KIB_S } else { ACTIVE_KIB_S };
            if self.limit_kib_s == 0 {
                cap
            } else {
                cap.min(self.limit_kib_s)
            }
        } else {
            self.limit_kib_s
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Status {
    policy: Policy,
    priority_kib_s: u32,
    delayed_kib_s: u32,
    effective_kib_s: u32,
    tunnel_active: bool,
}

struct Traffic {
    policy: Policy,
    budget: RateClock,
}

fn path() -> Result<std::path::PathBuf, String> {
    Ok(crate::app_config_dir("secret-tunnel")?.join("file-traffic.json"))
}

fn read() -> Result<Policy, String> {
    let bad = "Не удалось прочитать настройки скорости файлов.";
    match std::fs::read(path()?) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Policy::default()),
        Err(_) => Err(bad.into()),
        Ok(bytes) => serde_json::from_slice::<Policy>(&bytes)
            .map_err(|_| bad)?
            .validate(),
    }
}

static TRAFFIC: OnceLock<Mutex<Traffic>> = OnceLock::new();

pub(super) fn init() -> Result<(), String> {
    if TRAFFIC.get().is_none() {
        let _ = TRAFFIC.set(Mutex::new(Traffic {
            policy: read()?,
            budget: RateClock::default(),
        }));
    }
    Ok(())
}

pub(super) fn configure(policy: Policy) -> Result<(), String> {
    let policy = policy.validate()?;
    // Never hold the scheduling lock over disk writes or SSH operations.
    let bytes = serde_json::to_vec(&policy).map_err(|e| e.to_string())?;
    secret_tunnel_session_control::storage::replace(&path()?, &bytes)
        .map_err(|_| "Не удалось сохранить скорость передачи файлов.".to_string())?;
    let state = TRAFFIC.get_or_init(|| {
        Mutex::new(Traffic {
            policy,
            budget: RateClock::default(),
        })
    });
    state.lock().unwrap_or_else(|e| e.into_inner()).policy = policy;
    Ok(())
}

fn status() -> Status {
    let state = TRAFFIC.get().expect("traffic settings initialized");
    let policy = state.lock().unwrap_or_else(|e| e.into_inner()).policy;
    let tunnel_active = embedded_ssh::recent_payload(HOLD);
    Status {
        policy,
        priority_kib_s: ACTIVE_KIB_S,
        delayed_kib_s: DELAYED_KIB_S,
        effective_kib_s: policy.rate(tunnel_active, embedded_ssh::tunnel_delayed()),
        tunnel_active,
    }
}

#[cfg(test)]
pub(super) fn current_limit() -> u32 {
    status().effective_kib_s
}

#[tauri::command(async)]
pub(crate) fn files_traffic(policy: Option<Policy>) -> Result<Status, String> {
    static SAVE: Mutex<()> = Mutex::new(());
    if let Some(policy) = policy {
        let _writer = SAVE.lock().unwrap_or_else(|e| e.into_inner());
        configure(policy)?;
    } else {
        init()?;
    }
    Ok(status())
}

fn quantum(rate: u32, direction: Direction, size: usize) -> usize {
    if rate == 0 {
        return size;
    }
    // A read costs a full RTT. Pace requests rather than draining an
    // already buffered 1 MiB reply. Writes can be split inside one ACK.
    let block = match direction {
        Direction::Upload => (rate as usize * 16).clamp(4096, 65536),
        Direction::Download => (rate as usize * 128).min(1024 * 1024),
    };
    size.min(block)
}

pub(crate) fn pace(direction: Direction, size: usize) -> usize {
    let (len, delay) = {
        let mut state = TRAFFIC
            .get()
            .expect("traffic settings initialized")
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let rate = state.policy.rate(
            embedded_ssh::recent_payload(HOLD),
            embedded_ssh::tunnel_delayed(),
        );
        let len = quantum(rate, direction, size);
        (len, state.budget.reserve(Instant::now(), len, rate))
    };
    if !delay.is_zero() {
        std::thread::sleep(delay);
    }
    len
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority_only_reduces_the_ceiling() {
        let mut p: Policy = serde_json::from_str("{}").unwrap();
        assert_eq!(p.rate(false, true), 0);
        assert_eq!(p.rate(true, false), ACTIVE_KIB_S);
        assert_eq!(p.rate(true, true), DELAYED_KIB_S);
        p.limit_kib_s = 256;
        assert_eq!(p.rate(true, false), 256);
        p.limit_kib_s = 8192;
        assert_eq!(p.rate(true, false), ACTIVE_KIB_S);
        p.prioritize_tunnel = false;
        assert_eq!(p.rate(true, true), 8192);
        p.limit_kib_s = u32::MAX;
        assert!(p.validate().is_err());
    }
    #[test]
    fn bounded_bursts_leave_unlimited_mode_unchanged() {
        assert_eq!(quantum(0, Direction::Download, 1048576), 1048576);
        assert_eq!(quantum(1024, Direction::Upload, 1048576), 16384);
        assert_eq!(quantum(1024, Direction::Download, 1048576), 131072);
        assert_eq!(quantum(256, Direction::Download, 123), 123);
    }
}
