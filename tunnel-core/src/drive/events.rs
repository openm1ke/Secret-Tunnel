//! Latest-value subscriptions: producers never run platform callbacks or queue packets.
//! Each notification is a complete root-scoped snapshot; revisions may be coalesced.
use super::api::{DriveError, ErrorCode, Progress, RecoveryPhase, RecoveryStatus};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock, Weak},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueState {
    Idle,
    Queued,
    Running,
    Retrying,
    WaitingNetwork,
    Paused,
    Suspended,
    Completed,
    Failed,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u16,
    pub revision: u64,
    pub state: QueueState,
    pub server: Option<String>,
    pub generation: u64,
    pub pending: bool,
    pub automatic: bool,
    pub error: Option<ErrorCode>,
    pub progress: Progress,
}
struct Inner {
    progress_pending: bool,
    epoch: u64,
    value: Snapshot,
    job: bool,
    runner: bool,
    urgent: u64,
}
pub(super) struct Hub {
    inner: Mutex<Inner>,
    changed: Condvar,
}
static HUBS: OnceLock<Mutex<BTreeMap<PathBuf, Weak<Hub>>>> = OnceLock::new();
pub(super) fn hub(root: &Path) -> Arc<Hub> {
    let mut hubs = HUBS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    hubs.retain(|_, v| v.strong_count() > 0);
    if let Some(h) = hubs.get(root).and_then(Weak::upgrade) {
        return h;
    }
    let h = Arc::new(Hub {
        inner: Mutex::new(Inner {
            progress_pending: false,
            epoch: 0,
            value: Snapshot {
                version: 1,
                revision: 0,
                state: QueueState::Idle,
                server: None,
                generation: 0,
                pending: false,
                automatic: false,
                error: None,
                progress: Progress {
                    busy: false,
                    done: 0,
                    total: 0,
                    queue: None,
                    recovery: None,
                },
            },
            job: false,
            runner: false,
            urgent: 0,
        }),
        changed: Condvar::new(),
    });
    hubs.insert(root.into(), Arc::downgrade(&h));
    h
}
impl Hub {
    fn update(&self, urgent: bool, change: impl FnOnce(&mut Inner)) {
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        change(&mut i);
        i.value.progress.busy = i.job || i.runner;
        i.value.revision = i.value.revision.saturating_add(1);
        let wake = urgent || !i.progress_pending;
        if urgent {
            i.urgent = i.value.revision;
        } else {
            i.progress_pending = true;
        }
        // A dirty progress slot already has a delivery deadline. Do not wake
        // every subscriber again for each network chunk while that slot waits.
        if wake {
            self.changed.notify_all();
        }
    }
    pub(super) fn intent(&self, value: Option<(&str, u64, bool)>) {
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((server, generation, enabled)) = value {
            if i.value.pending
                && i.value.server.as_deref() == Some(server)
                && i.value.generation == generation
                && i.value.automatic == enabled
            {
                return;
            }
            if i.value.server.as_deref() != Some(server) || (!i.value.pending && enabled) {
                i.value.progress.done = 0;
                i.value.progress.total = 0;
                i.value.progress.queue = None;
            }
            i.epoch = i.epoch.saturating_add(1);
            i.value.server = Some(server.into());
            i.value.generation = generation;
            i.value.pending = true;
            i.value.automatic = enabled;
            i.value.state = if enabled {
                QueueState::Queued
            } else {
                QueueState::Paused
            };
            i.value.error = None;
        } else {
            if !i.value.pending {
                return;
            }
            i.value.pending = false;
            i.value.automatic = false;
            i.value.state = QueueState::Idle;
        }
        i.value.revision = i.value.revision.saturating_add(1);
        i.urgent = i.value.revision;
        self.changed.notify_all();
    }
    pub(super) fn requested(&self, state: QueueState) {
        self.update(true, |i| {
            i.epoch = i.epoch.saturating_add(1);
            i.value.state = state;
            i.value.progress.recovery = None;
        });
    }
    pub(super) fn job(&self, active: bool) {
        self.update(true, |i| {
            i.job = active;
            if active {
                i.value.progress.done = 0;
                i.value.progress.total = 0;
                i.value.progress.queue = None;
                if !i.runner
                    && !matches!(
                        i.value.state,
                        QueueState::Paused
                            | QueueState::Suspended
                            | QueueState::Completed
                            | QueueState::Failed
                    )
                {
                    i.value.state = QueueState::Running;
                }
            } else if !i.value.pending && !i.runner && i.value.state == QueueState::Running {
                i.value.state = QueueState::Idle;
            }
        });
    }
    pub(super) fn counters(&self, done: u64, total: u64) {
        self.update(false, |i| {
            i.value.progress.done = done;
            i.value.progress.total = total;
        });
    }
    pub(super) fn queue(&self, value: Option<super::api::QueueProgress>) {
        self.update(true, |i| {
            i.value.progress.queue = value;
            i.value.progress.done = 0;
            i.value.progress.total = 0;
        });
    }
    pub(super) fn runner(&self, active: bool) {
        self.update(true, |i| {
            i.runner = active;
            if !active {
                i.value.progress.recovery = None;
            }
        });
    }
    pub(super) fn epoch(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).epoch
    }
    pub(super) fn phase(&self, generation: u64, epoch: u64, phase: RecoveryPhase, attempt: usize) {
        let mut i = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if i.epoch != epoch
            || i.value.generation != generation
            || matches!(i.value.state, QueueState::Paused | QueueState::Suspended)
            || i.value
                .progress
                .recovery
                .as_ref()
                .is_some_and(|s| s.phase == phase && s.attempt == attempt)
        {
            return;
        }
        i.value.state = match phase {
            RecoveryPhase::Running => QueueState::Running,
            RecoveryPhase::Retrying => QueueState::Retrying,
            RecoveryPhase::WaitingNetwork => QueueState::WaitingNetwork,
        };
        i.value.progress.recovery = Some(RecoveryStatus { phase, attempt });
        i.value.revision = i.value.revision.saturating_add(1);
        i.urgent = i.value.revision;
        self.changed.notify_all();
    }
    pub(super) fn finish(&self, generation: u64, epoch: u64, error: Option<ErrorCode>) {
        self.update(true, |i| {
            if i.epoch != epoch || i.value.generation != generation {
                return;
            }
            i.value.state = if error.is_some() {
                QueueState::Failed
            } else {
                QueueState::Completed
            };
            i.value.error = error;
            if error.is_none() {
                if let Some(q) = i.value.progress.queue.as_mut() {
                    q.completed = q.count;
                }
            }
        });
    }
}

/// One bounded latest-value slot per subscription, not a buffered event queue.
/// Close wakes an idle receiver and joins its worker; no callback follows close.
pub struct Observer {
    hub: Arc<Hub>,
    closed: Arc<std::sync::atomic::AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl Observer {
    pub fn close(&mut self) {
        // Serialize the stop flag with the condition-variable predicate to avoid lost wakeups.
        {
            let _i = self.hub.inner.lock().unwrap_or_else(|e| e.into_inner());
            self.closed
                .store(true, std::sync::atomic::Ordering::Release);
            self.hub.changed.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}
impl Drop for Observer {
    fn drop(&mut self) {
        self.close();
    }
}
/// The callback must enqueue UI work and return promptly; it must not wait on the UI.
pub fn observe(
    root: &Path,
    mut callback: impl FnMut(Snapshot) -> bool + Send + 'static,
) -> Result<Observer, DriveError> {
    if !root.is_absolute() {
        return Err(ErrorCode::InvalidRequest.into());
    }
    let hub = hub(root);
    super::recovery::seed_events(root, &hub)?;
    let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = closed.clone();
    let source = hub.clone();
    let worker = thread::Builder::new()
        .name("drive-events".into())
        .spawn(move || {
            let mut seen = None;
            let mut delivered = Instant::now() - Duration::from_secs(1);
            loop {
                let mut i = source.inner.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if stop.load(std::sync::atomic::Ordering::Acquire) {
                        return;
                    }
                    let changed = seen != Some(i.value.revision);
                    if changed {
                        let urgent = seen.is_none_or(|s| i.urgent > s);
                        let remaining =
                            Duration::from_millis(100).saturating_sub(delivered.elapsed());
                        if urgent || remaining.is_zero() {
                            break;
                        }
                        i = source
                            .changed
                            .wait_timeout(i, remaining)
                            .unwrap_or_else(|e| e.into_inner())
                            .0;
                    } else {
                        i = source.changed.wait(i).unwrap_or_else(|e| e.into_inner());
                    }
                }
                let value = i.value.clone();
                i.progress_pending = false;
                seen = Some(value.revision);
                drop(i);
                delivered = Instant::now();
                if !std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(value)))
                    .unwrap_or(false)
                {
                    return;
                }
            }
        })
        .map_err(|_| ErrorCode::Internal)?;
    Ok(Observer {
        hub,
        closed,
        worker: Some(worker),
    })
}
// Native adapters use handles rather than pointers into movable Rust objects.
static OBSERVERS: OnceLock<Mutex<BTreeMap<u64, Observer>>> = OnceLock::new();
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
pub fn start(
    root: &Path,
    callback: impl FnMut(Snapshot) -> bool + Send + 'static,
) -> Result<u64, DriveError> {
    let mut observers = OBSERVERS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| ErrorCode::Internal)?;
    if observers.len() >= 16 {
        return Err(ErrorCode::Busy.into());
    }
    let id = NEXT
        .try_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |v| v.checked_add(1).filter(|n| *n <= i64::MAX as u64),
        )
        .map_err(|_| ErrorCode::Internal)?;
    observers.insert(id, observe(root, callback)?);
    Ok(id)
}
pub fn stop(id: u64) {
    let observer = OBSERVERS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
    // Never join under the registry lock: an in-flight callback may close itself.
    drop(observer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    fn recv(rx: &mpsc::Receiver<Snapshot>, predicate: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let v = rx
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .expect("snapshot deadline");
            if predicate(&v) {
                return v;
            }
        }
    }
    #[test]
    fn initial_snapshot_idle_wait_and_close_are_root_scoped() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::channel();
        let mut observer = observe(a.path(), move |v| tx.send(v).is_ok()).unwrap();
        assert_eq!(recv(&rx, |_| true).state, QueueState::Idle);
        hub(b.path()).requested(QueueState::Paused);
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        observer.close();
        hub(a.path()).job(true);
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
    }
    #[test]
    fn progress_is_coalesced_and_slow_callback_cannot_block_producer() {
        let d = tempfile::tempdir().unwrap();
        let h = hub(d.path());
        let (tx, rx) = mpsc::channel();
        let _observer = observe(d.path(), move |v| {
            thread::sleep(Duration::from_millis(25));
            tx.send(v).is_ok()
        })
        .unwrap();
        recv(&rx, |_| true);
        h.job(true);
        let start = Instant::now();
        for n in 0..10000 {
            h.counters(n, 10000);
        }
        assert!(start.elapsed() < Duration::from_secs(2));
        let end = recv(&rx, |v| v.progress.done == 9999);
        assert_eq!(end.progress.total, 10000);
        // Every delivery replaces old progress; no 10000-element backlog exists.
        assert!(rx.try_iter().count() < 100);
    }
    #[test]
    fn pause_and_suspend_survive_stale_worker_and_resubscribe() {
        use super::super::api::{RecoveryCommand as C, TransferPlan};
        let d = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::channel();
        let mut observer = observe(d.path(), move |v| tx.send(v).is_ok()).unwrap();
        recv(&rx, |_| true);
        super::super::api::control(
            d.path(),
            C::Begin {
                server: "qa".into(),
                request: TransferPlan::RunQueue {},
            },
        )
        .unwrap();
        let queued = recv(&rx, |v| v.state == QueueState::Queued);
        let h = hub(d.path());
        h.runner(true);
        super::super::api::control(d.path(), C::Pause {}).unwrap();
        let paused = recv(&rx, |v| v.state == QueueState::Paused);
        assert!(!paused.automatic);
        assert!(paused.pending);
        assert!(paused.generation > queued.generation);
        h.finish(queued.generation, 1, None);
        h.phase(queued.generation, 1, RecoveryPhase::Running, 0);
        h.runner(false);
        let stable = recv(&rx, |v| !v.progress.busy);
        assert_eq!(stable.state, QueueState::Paused);
        observer.close();
        drop(observer);
        drop(h);
        let (tx, rx) = mpsc::channel();
        let _second = observe(d.path(), move |v| tx.send(v).is_ok()).unwrap();
        let restored = recv(&rx, |_| true);
        assert_eq!(restored.state, QueueState::Paused);
        assert_eq!(restored.generation, paused.generation);
        super::super::api::control(
            d.path(),
            C::Begin {
                server: "qa".into(),
                request: TransferPlan::RunQueue {},
            },
        )
        .unwrap();
        super::super::api::control(d.path(), C::Suspend {}).unwrap();
        let suspended = recv(&rx, |v| v.state == QueueState::Suspended);
        assert!(suspended.automatic);
    }
    #[test]
    fn repeated_network_phase_is_quiet_and_completion_is_consistent() {
        let d = tempfile::tempdir().unwrap();
        let h = hub(d.path());
        h.intent(Some(("qa", 5, true)));
        let (tx, rx) = mpsc::channel();
        let _o = observe(d.path(), move |v| tx.send(v).is_ok()).unwrap();
        recv(&rx, |_| true);
        // Seed without disk intent above clears pending; install a matching test intent.
        h.intent(Some(("qa", 5, true)));
        h.runner(true);
        h.phase(5, h.epoch(), RecoveryPhase::WaitingNetwork, 1);
        recv(&rx, |v| v.state == QueueState::WaitingNetwork);
        for _ in 0..100 {
            h.phase(5, h.epoch(), RecoveryPhase::WaitingNetwork, 1);
        }
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        h.queue(Some(super::super::api::QueueProgress {
            completed: 0,
            count: 2,
            name: "file".into(),
            completed_bytes: 0,
            total_bytes: 100,
            direction: None,
        }));
        h.intent(None);
        h.finish(5, h.epoch(), None);
        h.runner(false);
        let complete = recv(&rx, |v| {
            v.state == QueueState::Completed && !v.progress.busy
        });
        assert!(!complete.pending);
        assert!(!complete.automatic);
        assert_eq!(complete.progress.queue.unwrap().completed, 2);
    }
}

#[cfg(test)]
#[test]
fn shared_snapshots_round_trip_without_profile_credentials() {
    let fixtures: serde_json::Value = serde_json::from_str(include_str!(
        "../../fixtures/drive-api/drive-events-contract.json"
    ))
    .unwrap();
    for value in fixtures.as_array().unwrap() {
        let parsed: Snapshot = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), *value);
        assert!(value.get("root").is_none());
        assert!(value.get("request").is_none());
    }
}

#[cfg(test)]
#[test]
fn cleared_and_recreated_generation_rejects_the_previous_runner_epoch() {
    use super::api::{RecoveryCommand as C, TransferPlan};
    let d = tempfile::tempdir().unwrap();
    let h = hub(d.path());
    super::api::control(
        d.path(),
        C::Begin {
            server: "qa".into(),
            request: TransferPlan::RunQueue {},
        },
    )
    .unwrap();
    let old = h.epoch();
    super::api::control(d.path(), C::Clear {}).unwrap();
    super::api::control(
        d.path(),
        C::Begin {
            server: "qa".into(),
            request: TransferPlan::RunQueue {},
        },
    )
    .unwrap();
    // Journal generations restart at 1 after explicit clear. Epochs do not.
    h.phase(1, old, RecoveryPhase::Running, 0);
    h.finish(1, old, None);
    let i = h.inner.lock().unwrap();
    assert_eq!(i.value.generation, 1);
    assert!(i.epoch > old);
    assert_eq!(i.value.state, QueueState::Queued);
    assert!(i.value.pending);
}
