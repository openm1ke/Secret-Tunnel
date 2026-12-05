//! Bounded, address-free startup evidence for the isolated Windows QA build.
use serde::{Deserialize, Serialize};
#[cfg(windows)]
use std::sync::{mpsc, OnceLock};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const PREFIX: &str = "SSH startup ";
const MAX_BYTES: usize = 64 * 1024;
const MAX_FILES: usize = 8;
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    Main,
    Priority,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Starting,
    BindStart,
    Bound,
    Listening,
    Accepted,
    GreetingSent,
    SocketReleased,
    Reserved,
    RouteConnect,
    RouteKeyLoad,
    RouteEntry,
    RouteDirectTcpip,
    RouteHandshake,
    RouteAuthentication,
    AgentPreflight,
    Ipv6Probe,
    SocksReady,
    Aborted,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Event {
    attempt: u64,
    role: Role,
    stage: Stage,
    elapsed_ms: u64,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    peer_port: Option<u16>,
    #[serde(default)]
    connection: Option<u64>,
    #[serde(default)]
    emitted_at_ms: Option<u64>,
    #[serde(default)]
    hop: Option<u16>,
    #[serde(default)]
    hops: Option<u16>,
}
fn event(message: &str) -> Option<Event> {
    let payload = message.strip_prefix(PREFIX)?;
    // Include the complete numeric schema even for the largest u64 counters.
    if payload.len() > 512 {
        return None;
    }
    let parsed: Event = serde_json::from_str(payload).ok()?;
    let per_hop = matches!(parsed.stage, Stage::RouteKeyLoad | Stage::RouteEntry |
        Stage::RouteDirectTcpip | Stage::RouteHandshake | Stage::RouteAuthentication);
    match (parsed.hop, parsed.hops) {
        (None, None) if !per_hop => Some(parsed),
        (Some(hop), Some(hops)) if per_hop && hop > 0 && hop <= hops => Some(parsed),
        _ => None,
    }
}
fn millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
struct Writer {
    file: File,
    bytes: usize,
}
impl Writer {
    fn new(directory: &Path) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let mut files = fs::read_dir(directory)?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let fields = name
                    .strip_prefix("startup-trace-")?
                    .strip_suffix(".jsonl")?
                    .split('-')
                    .collect::<Vec<_>>();
                (fields.len() == 3
                    && fields
                        .iter()
                        .all(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit())))
                .then_some((name, entry.path()))
            })
            .collect::<Vec<_>>();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        while files.len() >= MAX_FILES {
            let (_, path) = files.remove(0);
            fs::remove_file(path)?;
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let name = format!(
            "startup-trace-{}-{}-{}.jsonl",
            millis(),
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        // Never append to an existing user-controlled file or hard link.
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join(name))?;
        Ok(Self { file, bytes: 0 })
    }
    fn append(&mut self, event: Event) -> io::Result<()> {
        let line = format!(
            "{}\n",
            serde_json::json!({"at_ms":event.emitted_at_ms.map(u128::from).unwrap_or_else(millis),"written_at_ms":millis(),"pid":std::process::id(),"event":event})
        );
        if self.bytes + line.len() > MAX_BYTES {
            return Ok(());
        }
        self.file.write_all(line.as_bytes())?;
        self.bytes += line.len();
        Ok(())
    }
}

#[cfg(windows)]
pub(super) fn enqueue(message: &str, directory: fn() -> Result<std::path::PathBuf, String>) {
    let Some(event) = event(message) else {
        return;
    };
    static QUEUE: OnceLock<mpsc::SyncSender<Event>> = OnceLock::new();
    let sender = QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel(128);
        let _ = std::thread::Builder::new()
            .name("startup-trace".into())
            .spawn(move || {
                let Ok(path) = directory() else {
                    return;
                };
                let Ok(mut writer) = Writer::new(&path) else {
                    return;
                };
                while let Ok(event) = receiver.recv() {
                    let _ = writer.append(event);
                }
            });
        sender
    });
    // Neither a slow disk nor a full log queue may delay SOCKS readiness.
    let _ = sender.try_send(event);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn producer_socket_events_with_null_hops_are_persistable() {
        // Every current socket event carries these fields, even outside a hop.
        assert!(event(r#"SSH startup {"attempt":1,"role":"main","stage":"socks_ready","elapsed_ms":10,"emitted_at_ms":1234,"port":1080,"peer_port":null,"connection":null,"hop":null,"hops":null}"#).is_some());
    }
    #[test]
    fn route_events_keep_hop_and_timestamp_without_accepting_arbitrary_data() {
        for stage in ["route_key_load","route_entry","route_direct_tcpip","route_handshake","route_authentication"] {
            let value = serde_json::json!({"attempt":u64::MAX,"role":"priority","stage":stage,
                "elapsed_ms":u64::MAX,"emitted_at_ms":u64::MAX,"port":65535,"peer_port":65535,
                "connection":u64::MAX,"hop":2,"hops":2});
            let encoded = format!("SSH startup {value}");
            let parsed = event(&encoded).expect("route evidence rejected");
            let stored = serde_json::to_value(parsed).unwrap();
            assert_eq!(stored["stage"],stage);
            assert_eq!(stored["hop"],2);
            assert_eq!(stored["hops"],2);
            assert_eq!(stored["emitted_at_ms"],u64::MAX);
            for invalid in [serde_json::json!({"hop":0}),serde_json::json!({"hop":3}),
                serde_json::json!({"hops":null}),serde_json::json!({"host":"203.0.113.1"})] {
                let mut bad = value.clone();
                for (key,value) in invalid.as_object().unwrap() { bad[key] = value.clone(); }
                assert!(event(&format!("SSH startup {bad}")).is_none());
            }
        }
    }

    fn sample() -> Event {
        event(r#"SSH startup {"attempt":1,"role":"main","stage":"socks_ready","elapsed_ms":10}"#)
            .unwrap()
    }
    #[test]
    fn arbitrary_log_text_and_unknown_fields_are_not_persistable() {
        assert!(event("a raw SSH error with user/server data").is_none());
        assert!(event(r#"SSH startup {"attempt":1,"role":"main","stage":"socks_ready","elapsed_ms":1,"host":"203.0.113.1"}"#).is_none());
        assert!(event(
            r#"SSH startup {"attempt":1,"role":"main","stage":"arbitrary message","elapsed_ms":1}"#
        )
        .is_none());
    }
    #[test]
    fn startup_evidence_is_bounded_and_preserves_unrelated_files() {
        let root =
            std::env::temp_dir().join(format!("st-trace-{}-{}", std::process::id(), millis()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("config.json"), b"fixture config").unwrap();
        for i in 0..MAX_FILES {
            fs::write(root.join(format!("startup-trace-1-1-{i}.jsonl")), b"old").unwrap();
        }
        let mut writer = Writer::new(&root).unwrap();
        let mut timed = sample();
        timed.emitted_at_ms = Some(1234);
        writer.append(timed).unwrap();
        for _ in 0..1000 {
            writer.append(sample()).unwrap();
        }
        assert!(writer.file.metadata().unwrap().len() <= MAX_BYTES as u64);
        drop(writer);
        let first = fs::read_to_string(
            fs::read_dir(&root)
                .unwrap()
                .filter_map(Result::ok)
                .find(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("startup-trace-")
                        && entry.metadata().unwrap().len() > 3
                })
                .unwrap()
                .path(),
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(first.lines().next().unwrap()).unwrap()["at_ms"],
            1234
        );
        assert!(first.len() <= MAX_BYTES);
        assert_eq!(
            fs::read(root.join("config.json")).unwrap(),
            b"fixture config"
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), MAX_FILES + 1);
        fs::remove_dir_all(root).unwrap();
    }
}
