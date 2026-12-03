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
}
fn event(message: &str) -> Option<Event> {
    let payload = message.strip_prefix(PREFIX)?;
    if payload.len() > 256 {
        return None;
    }
    serde_json::from_str(payload).ok()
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
