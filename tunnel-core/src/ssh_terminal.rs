//! Interactive PTY transport, shared by desktop and mobile. No command/output logging.
use crate::embedded_ssh::{self as ssh, EmbeddedOptions, EmbeddedServer};
use crate::session_api::{ApiError, ErrorCode};
use base64::{engine::general_purpose::STANDARD, Engine};
use russh::{client, Channel, ChannelMsg, Pty};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch, Notify};

const OUTPUT_LIMIT: usize = 64 * 1024;
const FRAME_LIMIT: usize = 16 * 1024;
const INPUT_LIMIT: usize = 16 * 1024;
const MAX_SESSIONS: usize = 4;
const GONE: &str = "Сессия терминала завершена. Подключитесь заново.";
const BUSY: &str = "Очередь ввода заполнена. Дождитесь обработки команды.";
const FAILED: &str = "SSH-терминал отключён. Проверьте сеть и ключи доступа.";
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub cols: u32,
    pub rows: u32,
}
impl Size {
    pub(crate) fn validate(self) -> Result<Self, ApiError> {
        if !(20..=500).contains(&self.cols) || !(5..=200).contains(&self.rows) {
            return Err(ApiError::new(
                ErrorCode::InvalidRequest,
                "Размер терминала вне допустимого диапазона.",
            ));
        }
        Ok(self)
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum TerminalPhase {
    Connecting,
    Ready,
    Closed,
    Failed,
}
type Phase = TerminalPhase;
struct Data {
    phase: Phase,
    output: VecDeque<u8>,
    offset: u64,
    exit_code: Option<u32>,
    reason: Option<String>,
    failure: Option<ErrorCode>,
    last_seen: Instant,
}
struct Session {
    data: Mutex<Data>,
    commands: mpsc::Sender<Command>,
    cancel: watch::Sender<bool>,
    space: Notify,
}
enum Command {
    Input(Vec<u8>),
    Resize(Size),
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub id: String,
    pub phase: TerminalPhase,
    pub data: String,
    pub next: u64,
    pub pending: bool,
    pub exit_code: Option<u32>,
    pub reason: Option<String>,
    #[serde(default)]
    pub failure: Option<ErrorCode>,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Poll { id: String, ack: u64 },
    Status { id: String },
    Input { id: String, data: String },
    Resize { id: String, size: Size },
    Close { id: String },
    Touch { id: String },
}
struct Manager {
    sessions: HashMap<String, Arc<Session>>,
    closed: VecDeque<String>,
}
fn manager() -> &'static Mutex<Manager> {
    static MANAGER: OnceLock<Mutex<Manager>> = OnceLock::new();
    MANAGER.get_or_init(|| {
        Mutex::new(Manager {
            sessions: HashMap::new(),
            closed: VecDeque::new(),
        })
    })
}
fn runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    static RUNTIME: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .thread_name("ssh-terminal")
                .build()
                .map_err(|_| "Не удалось запустить терминал.".into())
        })
        .as_ref()
        .map_err(Clone::clone)
}
pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
fn get(id: &str) -> Result<Arc<Session>, ApiError> {
    manager()
        .lock()
        .map_err(|_| ApiError::new(ErrorCode::Cancelled, GONE))?
        .sessions
        .get(id)
        .cloned()
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, GONE))
}
pub fn start(
    id: String,
    server: EmbeddedServer,
    options: EmbeddedOptions,
    size: Size,
) -> Result<Frame, String> {
    start_typed(id, server, options, size).map_err(|error| error.message)
}
pub fn start_desktop(
    id: String,
    server: EmbeddedServer,
    options: EmbeddedOptions,
    size: Size,
) -> Result<Frame, String> {
    start_desktop_typed(id, server, options, size).map_err(|error| error.message)
}
pub fn start_typed(
    id: String,
    server: EmbeddedServer,
    options: EmbeddedOptions,
    size: Size,
) -> Result<Frame, ApiError> {
    start_with_trust(id, server, options, size, ssh::HostTrust::Pinned)
}
pub fn start_desktop_typed(
    id: String,
    server: EmbeddedServer,
    options: EmbeddedOptions,
    size: Size,
) -> Result<Frame, ApiError> {
    start_with_trust(id, server, options, size, ssh::HostTrust::DesktopKnownHosts)
}
fn start_with_trust(
    id: String,
    server: EmbeddedServer,
    options: EmbeddedOptions,
    size: Size,
    policy: ssh::HostTrust,
) -> Result<Frame, ApiError> {
    if !valid_id(&id) {
        return Err(ApiError::new(
            ErrorCode::InvalidRequest,
            "Некорректный идентификатор терминала.",
        ));
    }
    let size = size.validate()?;
    let (server, options) =
        ssh::verified_route(server, options, policy).map_err(ApiError::endpoint)?;
    let rt = runtime().map_err(|e| ApiError::new(ErrorCode::Internal, e))?;
    static ACTIVE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_SESSIONS);
    let permit = ACTIVE.try_acquire().map_err(|_| {
        ApiError::new(
            ErrorCode::Busy,
            "Закройте другой терминал перед подключением.",
        )
    })?;
    let (commands, rx) = mpsc::channel(32);
    let (cancel, stop) = watch::channel(false);
    let session = Arc::new(Session {
        data: Mutex::new(Data {
            phase: Phase::Connecting,
            output: VecDeque::new(),
            offset: 0,
            exit_code: None,
            reason: None,
            failure: None,
            last_seen: Instant::now(),
        }),
        commands,
        cancel,
        space: Notify::new(),
    });
    {
        let mut m = manager()
            .lock()
            .map_err(|_| ApiError::new(ErrorCode::Cancelled, GONE))?;
        if m.closed.contains(&id) || m.sessions.contains_key(&id) {
            return Err(ApiError::new(ErrorCode::Cancelled, GONE));
        }
        // Ended shells need no live transport slot; a new screen has a new capability ID.
        m.sessions.retain(|_, s| {
            matches!(
                s.data.lock().unwrap_or_else(|e| e.into_inner()).phase,
                Phase::Connecting | Phase::Ready
            )
        });
        if m.sessions.len() >= MAX_SESSIONS {
            return Err(ApiError::new(
                ErrorCode::Busy,
                "Закройте другой терминал перед подключением.",
            ));
        }
        m.sessions.insert(id.clone(), session.clone());
    }
    let worker = session.clone();
    rt.spawn(async move {
        let _permit = permit;
        let io = worker.clone();
        let result = ssh::with_terminal_channel_typed(server, options, stop, move |channel| {
            interact(channel, io, rx, size)
        })
        .await;
        let mut data = worker.data.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(data.phase, Phase::Connecting | Phase::Ready) {
            if *worker.cancel.borrow() {
                data.phase = Phase::Closed;
            } else if result.is_err() {
                data.phase = Phase::Failed;
                let error = result.err().unwrap_or_else(|| FAILED.into());
                data.failure = Some(error.code);
                data.reason = Some(error.message);
            } else {
                data.phase = Phase::Closed;
            }
        }
        worker.cancel.send_replace(true);
    });
    let weak = Arc::downgrade(&session);
    rt.spawn(lease(weak));
    frame(&id, &session, None)
}
async fn lease(weak: Weak<Session>) {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let Some(s) = weak.upgrade() else { return };
        if *s.cancel.borrow() {
            return;
        }
        let mut data = s.data.lock().unwrap_or_else(|e| e.into_inner());
        if data.last_seen.elapsed() > Duration::from_secs(45) {
            data.phase = Phase::Closed;
            data.reason = Some("Терминал закрыт: экран приложения не отвечает.".into());
            data.failure = Some(ErrorCode::Cancelled);
            s.cancel.send_replace(true);
            s.space.notify_waiters();
            return;
        }
    }
}
fn frame(id: &str, session: &Session, ack: Option<u64>) -> Result<Frame, ApiError> {
    let mut d = session
        .data
        .lock()
        .map_err(|_| ApiError::new(ErrorCode::Cancelled, GONE))?;
    d.last_seen = Instant::now();
    if let Some(ack) = ack {
        if ack < d.offset
            || ack
                > d.offset
                    .checked_add(d.output.len() as u64)
                    .ok_or(ErrorCode::Internal)?
        {
            return Err(ApiError::new(
                ErrorCode::Conflict,
                "Нарушена последовательность вывода терминала.",
            ));
        }
        let count = (ack - d.offset) as usize;
        d.output.drain(..count);
        d.offset = ack;
        session.space.notify_one();
    }
    let bytes: Vec<_> = if ack.is_some() {
        d.output.iter().copied().take(FRAME_LIMIT).collect()
    } else {
        vec![]
    };
    Ok(Frame {
        id: id.into(),
        phase: d.phase,
        data: STANDARD.encode(&bytes),
        next: d.offset + bytes.len() as u64,
        pending: d.output.len() > bytes.len(),
        exit_code: d.exit_code,
        reason: d.reason.clone(),
        failure: d.failure,
    })
}
pub fn action(request: Action) -> Result<Frame, String> {
    action_typed(request).map_err(|error| error.message)
}
pub fn action_typed(request: Action) -> Result<Frame, ApiError> {
    if let Action::Close { id } = request {
        close(&id);
        return Ok(Frame {
            id,
            phase: Phase::Closed,
            data: String::new(),
            next: 0,
            pending: false,
            exit_code: None,
            reason: None,
            failure: None,
        });
    }
    let id = match &request {
        Action::Poll { id, .. }
        | Action::Status { id }
        | Action::Input { id, .. }
        | Action::Resize { id, .. }
        | Action::Touch { id } => id,
        Action::Close { .. } => unreachable!(),
    };
    let s = get(id)?;
    match request {
        Action::Poll { ref id, ack } => frame(id, &s, Some(ack)),
        Action::Input { ref id, ref data } => {
            if data.len() > INPUT_LIMIT * 4 / 3 + 8 {
                return Err(ApiError::new(
                    ErrorCode::InvalidRequest,
                    "Слишком большой фрагмент ввода.",
                ));
            }
            let input = STANDARD.decode(data).map_err(|_| {
                ApiError::new(ErrorCode::InvalidRequest, "Некорректный ввод терминала.")
            })?;
            if input.len() > INPUT_LIMIT {
                return Err(ApiError::new(
                    ErrorCode::InvalidRequest,
                    "Слишком большой фрагмент ввода.",
                ));
            }
            if s.data
                .lock()
                .map_err(|_| ApiError::new(ErrorCode::Cancelled, GONE))?
                .phase
                != Phase::Ready
            {
                return Err(ApiError::new(ErrorCode::Cancelled, GONE));
            }
            s.commands
                .try_send(Command::Input(input))
                .map_err(|error| match error {
                    mpsc::error::TrySendError::Full(_) => ApiError::new(ErrorCode::Busy, BUSY),
                    mpsc::error::TrySendError::Closed(_) => {
                        ApiError::new(ErrorCode::Cancelled, GONE)
                    }
                })?;
            frame(id, &s, None)
        }
        Action::Resize { ref id, size } => {
            let size = size.validate()?;
            s.commands
                .try_send(Command::Resize(size))
                .map_err(|error| match error {
                    mpsc::error::TrySendError::Full(_) => ApiError::new(ErrorCode::Busy, BUSY),
                    mpsc::error::TrySendError::Closed(_) => {
                        ApiError::new(ErrorCode::Cancelled, GONE)
                    }
                })?;
            frame(id, &s, None)
        }
        Action::Status { ref id } | Action::Touch { ref id } => frame(id, &s, None),
        Action::Close { .. } => unreachable!(),
    }
}
pub fn close(id: &str) {
    if !valid_id(id) {
        return;
    }
    let mut m = manager().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = m.sessions.remove(id) {
        s.cancel.send_replace(true);
        s.space.notify_waiters();
    }
    if m.closed.len() >= 128 {
        m.closed.pop_front();
    }
    m.closed.push_back(id.into());
}
pub fn close_all() {
    let ids: Vec<_> = manager()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .sessions
        .keys()
        .cloned()
        .collect();
    for id in ids {
        close(&id)
    }
}
async fn output(session: &Session, bytes: &[u8]) -> Result<(), ApiError> {
    let mut position = 0;
    let mut cancel = session.cancel.subscribe();
    while position < bytes.len() {
        let notified = session.space.notified();
        {
            let mut d = session
                .data
                .lock()
                .map_err(|_| ApiError::new(ErrorCode::Cancelled, GONE))?;
            let n = (OUTPUT_LIMIT - d.output.len()).min(bytes.len() - position);
            d.output.extend(&bytes[position..position + n]);
            position += n;
        }
        if position < bytes.len() {
            tokio::select! {biased;_ = cancel.changed()=>return Err(ApiError::new(ErrorCode::Cancelled,GONE)),_=notified=>{}}
        }
    }
    Ok(())
}
async fn reply(channel: &mut Channel<client::Msg>, session: &Session) -> Result<(), ApiError> {
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                output(session, &data).await?
            }
            Some(ChannelMsg::WindowAdjusted { .. }) => {}
            Some(ChannelMsg::Failure) => {
                return Err(ApiError::new(
                    ErrorCode::PermissionDenied,
                    "Сервер отклонил интерактивный терминал.",
                ))
            }
            _ => return Err(ApiError::new(ErrorCode::NetworkUnavailable, FAILED)),
        }
    }
}
async fn interact(
    mut channel: Channel<client::Msg>,
    s: Arc<Session>,
    mut commands: mpsc::Receiver<Command>,
    size: Size,
) -> Result<(), ApiError> {
    tokio::time::timeout(Duration::from_secs(8), async {
        channel
            .request_pty(
                true,
                "xterm-256color",
                size.cols,
                size.rows,
                0,
                0,
                &[
                    (Pty::VINTR, 3),
                    (Pty::VERASE, 127),
                    (Pty::VEOF, 4),
                    (Pty::VSUSP, 26),
                    (Pty::ISIG, 1),
                    (Pty::ICANON, 1),
                    (Pty::ECHO, 1),
                    (Pty::ICRNL, 1),
                    (Pty::OPOST, 1),
                    (Pty::ONLCR, 1),
                    (Pty::IUTF8, 1),
                ],
            )
            .await
            .map_err(|_| ApiError::new(ErrorCode::NetworkUnavailable, FAILED))?;
        reply(&mut channel, &s).await?;
        channel
            .request_shell(true)
            .await
            .map_err(|_| ApiError::new(ErrorCode::NetworkUnavailable, FAILED))?;
        reply(&mut channel, &s).await
    })
    .await
    .map_err(|_| {
        ApiError::new(
            ErrorCode::Timeout,
            "Сервер не подтвердил запуск оболочки вовремя.",
        )
    })??;
    s.data
        .lock()
        .map_err(|_| ApiError::new(ErrorCode::Cancelled, GONE))?
        .phase = Phase::Ready;
    let (mut reader, writer) = channel.split();
    let read = async {
        while let Some(message) = reader.wait().await {
            match message {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                    output(&s, &data).await?
                }
                ChannelMsg::ExitStatus { exit_status } => {
                    s.data
                        .lock()
                        .map_err(|_| ApiError::new(ErrorCode::Cancelled, GONE))?
                        .exit_code = Some(exit_status)
                }
                ChannelMsg::ExitSignal { .. } => {
                    s.data
                        .lock()
                        .map_err(|_| ApiError::new(ErrorCode::Cancelled, GONE))?
                        .reason = Some("Оболочка завершена сигналом.".into())
                }
                ChannelMsg::Close => break,
                _ => {}
            }
        }
        let mut d = s
            .data
            .lock()
            .map_err(|_| ApiError::new(ErrorCode::Cancelled, GONE))?;
        d.phase = if d.exit_code.is_some() || d.reason.is_some() {
            Phase::Closed
        } else {
            Phase::Failed
        };
        if d.phase == Phase::Failed {
            d.reason = Some(FAILED.into());
            d.failure = Some(ErrorCode::NetworkUnavailable);
        }
        Ok::<(), ApiError>(())
    };
    let write = async {
        while let Some(command) = commands.recv().await {
            match command {
                Command::Input(bytes) => writer
                    .data_bytes(bytes)
                    .await
                    .map_err(|_| ApiError::new(ErrorCode::NetworkUnavailable, FAILED))?,
                Command::Resize(size) => writer
                    .window_change(size.cols, size.rows, 0, 0)
                    .await
                    .map_err(|_| ApiError::new(ErrorCode::NetworkUnavailable, FAILED))?,
            }
        }
        Ok::<(), ApiError>(())
    };
    let result = tokio::select! {v=read=>v,v=write=>v};
    let _ = tokio::time::timeout(Duration::from_secs(1), writer.close()).await;
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    fn session() -> Session {
        let (commands, _) = mpsc::channel(2);
        let (cancel, _) = watch::channel(false);
        Session {
            data: Mutex::new(Data {
                phase: Phase::Ready,
                output: VecDeque::from(b"abcdef".to_vec()),
                offset: 0,
                exit_code: None,
                reason: None,
                failure: None,
                last_seen: Instant::now(),
            }),
            commands,
            cancel,
            space: Notify::new(),
        }
    }
    #[test]
    fn unacknowledged_output_is_repeated_and_never_dropped() {
        let s = session();
        let a = frame("fixture", &s, Some(0)).unwrap();
        assert_eq!(STANDARD.decode(&a.data).unwrap(), b"abcdef");
        assert_eq!(frame("fixture", &s, Some(0)).unwrap().next, 6);
        assert!(frame("fixture", &s, Some(7)).is_err());
        assert_eq!(
            frame("fixture", &s, Some(3)).unwrap().data,
            STANDARD.encode(b"def")
        );
        assert!(frame("fixture", &s, Some(0)).is_err());
        assert!(frame("fixture", &s, Some(6)).unwrap().data.is_empty());
    }
    #[test]
    fn invalid_dimensions_and_capabilities_are_rejected() {
        assert!(!valid_id("../configuration"));
        assert!(!valid_id(&"g".repeat(32)));
        assert!(Size { cols: 0, rows: 24 }.validate().is_err());
        assert!(Size {
            cols: 80,
            rows: 10000
        }
        .validate()
        .is_err());
    }
    #[tokio::test]
    async fn output_backpressure_is_bounded_and_cancelable() {
        let session = Arc::new(session());
        let producer = session.clone();
        let task =
            tokio::spawn(async move { output(&producer, &vec![b'x'; OUTPUT_LIMIT * 3]).await });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if session.data.lock().unwrap().output.len() == OUTPUT_LIMIT {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::task::yield_now().await;
        }
        assert!(!task.is_finished());
        let first = frame("fixture", &session, Some(0)).unwrap();
        assert_eq!(STANDARD.decode(first.data).unwrap().len(), FRAME_LIMIT);
        assert!(frame("fixture", &session, Some(OUTPUT_LIMIT as u64 + 1)).is_err());
        session.cancel.send_replace(true);
        assert!(tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .is_err());
    }
    #[test]
    fn full_input_queue_reports_busy_without_replaying_or_closing_the_shell() {
        let id = format!("{:032x}", u128::from(std::process::id()) + 0x100000000);
        let mut s = session();
        let (sender, mut receiver) = mpsc::channel(1);
        s.commands = sender;
        let s = Arc::new(s);
        manager()
            .lock()
            .unwrap()
            .sessions
            .insert(id.clone(), s.clone());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                close(&self.0)
            }
        }
        let _cleanup = Cleanup(id.clone());
        action_typed(Action::Input {
            id: id.clone(),
            data: STANDARD.encode(b"one"),
        })
        .unwrap();
        let error = action_typed(Action::Input {
            id: id.clone(),
            data: STANDARD.encode(b"two"),
        })
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::Busy);
        assert_eq!(frame(&id, &s, None).unwrap().phase, Phase::Ready);
        assert!(matches!(receiver.try_recv().unwrap(),Command::Input(bytes) if bytes==b"one"));
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            frame(&id, &s, Some(7)).unwrap_err().code,
            ErrorCode::Conflict
        );
    }
}
