//! Session-wide TCP credit budget: bytes sent and not yet received by the peer.
//! Permits return on peer wire receipt, not on acceptance by an SSH writer.
//! Per-flow application-consumption credit remains a separate constraint.
//!
//! Without a call the budget keeps the queue on the path short. A fixed 8 MiB
//! let sixteen downloads park 0.9 s of data in the agent and the SSH path on an
//! 80 Mbit/s link, and a request on any other connection waited behind it
//! (speed test loaded ping 109-188 ms on a 52 ms path). It starts at 1 MiB and,
//! once per round trip, compares the delay its own bytes saw in that round,
//! weighted by size, with the uncongested delay: it doubles while there is no
//! queue, then grows by a
//! quarter; a queue of more than max(base/4, 50 ms) shrinks it to leave
//! max(base/8, 20 ms). Judging each sample instead cut the budget on every
//! Wi-Fi delay spike: a phone uploaded 63 instead of 120 Mbit/s. The fastest
//! sample of a round hid the queue instead: light packets and flows with little
//! backlog pass the writer's round robin at once, so with 1 MiB per flow the
//! budget kept growing while 13% of a speed test's frames waited over 100 ms.
//! Light packets therefore only report the path delay. Some queue is
//! kept on purpose so the bottleneck never runs dry; with 10 ms a phone's
//! uplink still dropped to 46-52 Mbit/s.
//!
//! The uncongested delay is the lowest of the last 10-20 s, so a path that
//! really became slower is not throttled for the rest of the session. A kept
//! queue would make that estimate creep upwards, so after 5 s without an
//! uncongested sample the budget is halved for two round trips to drain it.
//!
//! A budget that is kept full makes its waiters queue, and permits are granted
//! in order: a ping reply on an idle connection waited behind sixteen downloads
//! and the loaded ping got worse as the budget got tighter. A flow with almost
//! nothing in flight therefore draws on a small shared reserve first.
//!
//! During a call, while a voice-like UDP flow is active, the budget is tighter.
//! "Voice-like" is a run of short datagrams on one flow. Counting them per
//! session let six DNS lookups (twelve short datagrams on a dozen flows) cap all
//! TCP for the whole hold time on every page load.
//!
//! During a call the budget starts at the negotiated size and grows by
//! one TCP chunk per clear round. A queue halves it towards the starting
//! size. On a persistently queued upload, try one smaller read's worth
//! below that size and restore it if peer delivery slows. With
//! experimental-udp-trim a busy sender may trim up to two chunks on a slow
//! link. Each decision uses the byte-weighted mean delivery time for
//! one round. Growth is additive because the delay signal arrives a
//! round trip late: doubling overran a 2 Mbit/s, 300 ms path before the queue
//! showed and doubled voice p95. A fixed 96 KiB
//! capped every download at 96 KiB per round trip (14.8 Mbit/s at 53 ms) and
//! held small TCP messages, such as an app's own pings, behind it; apps that
//! merely look like a call (reconnect bursts, latency probes) triggered that.
use crate::{Result, Role};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const MAX: usize = 8 * 1024 * 1024;
/// Budget without a call: where it starts, and the least it shrinks to.
const BULK_START: usize = 1024 * 1024;
const BULK_FLOOR: usize = 256 * 1024;
/// Queue a round may show and still grow, and the queue a cut leaves; an
/// eighth of the path delay on long paths.
const BULK_KEEP: Duration = Duration::from_millis(20);
/// Queue that shrinks the budget; a quarter of the path delay on long paths.
const BULK_CUT: Duration = Duration::from_millis(50);
/// Shortest round judged at once, for paths of a few milliseconds.
const ROUND: Duration = Duration::from_millis(20);
/// Time without an uncongested sample after which the queue is drained.
const DRAIN_AFTER: Duration = Duration::from_secs(5);
/// A flow with at most this much in flight, the new bytes included, is light.
const LIGHT_FLOW: usize = 2 * crate::TCP_CHUNK;
/// Reserve shared by light flows, beside the budget.
const LIGHT_RESERVE: usize = 512 * 1024;
/// Age of the uncongested-delay estimate without a call.
const BASE_WINDOW: Duration = Duration::from_secs(10);
const DETECTION: Duration = Duration::from_millis(500);
const HOLD: Duration = Duration::from_secs(15);
/// Short datagrams one flow needs within `DETECTION` to activate the budget.
const SHORT_RUN: usize = 12;
/// Short datagrams each direction needs within a window; the quieter one must
/// also carry at least 30% of the busier one's.
const MIN_EACH_WAY: usize = 3;
/// An encoded datagram up to this size counts as short.
pub(super) const SHORT_DATAGRAM: usize = 512;

/// Bytes one flow may carry within `DETECTION` and still look like a call.
///
/// A QUIC download sends short ACKs too, enough to reach `SHORT_RUN`, but they
/// travel with megabytes of full-size datagrams. A call stays far below this:
/// voice is tens of kbit/s and a video call a few Mbit/s, while 384 KiB per
/// 500 ms is 6.3 Mbit/s.
const BULK_BYTES: usize = 384 * 1024;
/// Full-size datagrams allowed per short one within a window. A video call
/// sends about three video packets per voice packet; a QUIC download sends
/// eight or more data packets per ACK, at any rate.
const BULK_RATIO: usize = 4;

/// One `Delivered` round trip against the uncongested path while active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Delay {
    /// Essentially no queue: the budget may grow.
    Clear,
    Hold,
    /// A queue that would delay voice: halve the budget.
    Queued,
}
fn delay(base: Duration, sample: Duration) -> Delay {
    if sample <= base + (base / 8).max(Duration::from_millis(10)) {
        Delay::Clear
    } else if sample >= base + (base / 4).max(Duration::from_millis(30)) {
        Delay::Queued
    } else {
        Delay::Hold
    }
}

#[cfg(any(test, feature = "experimental-udp-trim"))]
/// Estimate the bytes this round delivered in one unloaded RTT plus a
/// small queue. Round up to whole writes, with at most two chunks of
/// reduction below the negotiated starting window.
fn interactive_limit(minimum: usize, current: usize, base: Duration, mean: Duration) -> usize {
    let keep = (base / 8).max(Duration::from_millis(10));
    let bytes = (current as u128 * (base + keep).as_nanos()).div_ceil(mean.as_nanos()) as usize;
    let chunk = crate::TCP_CHUNK;
    (bytes.div_ceil(chunk) * chunk).max(minimum).min(current)
}

/// Datagrams sent and received on one flow within the current window.
pub(super) struct ShortRun {
    since: Instant,
    /// Short datagrams this endpoint sent and received in the window.
    outgoing: usize,
    incoming: usize,
    large: usize,
    bytes: usize,
    /// Bytes of the previous window, so a sustained download stays bulk while
    /// a new window has only begun.
    previous_bytes: usize,
}
impl ShortRun {
    pub(super) fn new(now: Instant) -> Self {
        Self { since: now, outgoing: 0, incoming: 0, large: 0, bytes: 0, previous_bytes: 0 }
    }
    /// Count one datagram of `len` bytes, sent by this endpoint when
    /// `outgoing`; true while the flow keeps a run of short datagrams in both
    /// directions at a call-like volume.
    ///
    /// A call carries voice both ways. Short datagrams in one direction only
    /// are the ACKs of a download: an Instagram feed's QUIC flows below the
    /// volume limit held the call budget on 18 of 19 snapshots and capped TCP
    /// at 96 KiB per round trip (7-12 Mbit/s on an 85 ms path).
    pub(super) fn note(&mut self, now: Instant, len: usize, outgoing: bool) -> bool {
        let mut elapsed = now.duration_since(self.since);
        if elapsed > DETECTION {
            self.previous_bytes = if elapsed > DETECTION * 2 { 0 } else { self.bytes };
            self.since = now;
            self.outgoing = 0;
            self.incoming = 0;
            self.large = 0;
            self.bytes = 0;
            elapsed = Duration::ZERO;
        }
        self.bytes += len;
        if len > SHORT_DATAGRAM {
            self.large += 1;
            return false;
        }
        if outgoing {
            self.outgoing += 1;
        } else {
            self.incoming += 1;
        }
        let count = self.outgoing + self.incoming;
        let (fewer, more) = (self.outgoing.min(self.incoming), self.outgoing.max(self.incoming));
        // Compare rates, not totals: a download reaches twelve ACKs within tens
        // of milliseconds of a window, long before it accumulates its volume.
        let span = elapsed.max(DETECTION / 5).as_micros();
        let allowed = BULK_BYTES as u128 * span / DETECTION.as_micros();
        count >= SHORT_RUN
            && fewer >= MIN_EACH_WAY
            && fewer * 10 >= more * 3
            && self.large <= count * BULK_RATIO
            && self.previous_bytes <= BULK_BYTES
            && self.bytes as u128 <= allowed
    }
}

/// Port of a datagram in the SOCKS5 UDP form STMUX003 flows carry: destination
/// when sent by the client, source when relayed back by the agent.
pub(super) fn datagram_port(data: &[u8]) -> Option<u16> {
    if data.get(..3) != Some(&[0, 0, 0]) {
        return None;
    }
    let offset = match *data.get(3)? {
        1 => 8,
        4 => 20,
        3 => 5 + usize::from(*data.get(4)?),
        _ => return None,
    };
    Some(u16::from_be_bytes([*data.get(offset)?, *data.get(offset + 1)?]))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TcpFlightSnapshot {
    pub interactive: bool,
    pub configured_bytes: Option<usize>,
    pub effective_bytes: usize,
    pub held_bytes: usize,
    pub flows_with_credit: usize,
    /// Uncongested `Delivered` round trip the budget follows without a call.
    pub path_delay_ms: Option<u64>,
}
/// Lowest round trip of the last one to two `BASE_WINDOW`s.
#[derive(Default)]
struct Recent {
    since: Option<Instant>,
    current: Option<Duration>,
    previous: Option<Duration>,
}
impl Recent {
    fn observe(&mut self, sample: Duration, now: Instant) -> Duration {
        let since = *self.since.get_or_insert(now);
        let age = now.saturating_duration_since(since);
        if age >= BASE_WINDOW {
            self.previous = if age >= BASE_WINDOW * 2 { None } else { self.current };
            self.current = None;
            self.since = Some(now);
        }
        let current = self.current.map_or(sample, |known| known.min(sample));
        self.current = Some(current);
        self.previous.map_or(current, |previous| previous.min(current))
    }
}
/// Delay of the budget's own bytes within one round trip.
#[derive(Default)]
struct Round {
    #[cfg(not(feature = "experimental-udp-trim"))]
    slow_upload: bool,
    start: Option<Instant>,
    /// Nanoseconds times bytes, and those bytes.
    delay_bytes: u128,
    bytes: u128,
}
impl Round {
    /// Add one `Delivered`; at the end of a round, the byte-weighted mean
    /// delay and the number of charged bytes, if any were acknowledged.
    fn add(&mut self, sample: Duration, bytes: usize, now: Instant, length: Duration) -> Option<(Duration, u128)> {
        self.delay_bytes += sample.as_nanos() * bytes as u128;
        self.bytes += bytes as u128;
        let start = *self.start.get_or_insert(now);
        if now.saturating_duration_since(start) < length {
            return None;
        }
        let (delay_bytes, bytes) = (std::mem::take(&mut self.delay_bytes), std::mem::take(&mut self.bytes));
        self.start = Some(now);
        (bytes > 0).then(|| (Duration::from_nanos((delay_bytes / bytes) as u64), bytes))
    }
}
/// Per-round state of the budget without a call.
#[derive(Default)]
struct Bulk {
    round_start: Option<Instant>,
    checked_first_round: bool,
    /// Short-lived peak delivery estimate for one subsequent download burst.
    restart_window: Option<(Instant, usize)>,
    /// Light-only preflight traffic has no bulk history to restart.
    used: bool,
    /// Last peer receipt that drained the entire TCP session.
    empty_since: Option<Instant>,
    /// Delay of the budget's bytes acknowledged in the current round, as a sum
    /// of nanoseconds times bytes, and those bytes.
    delay_bytes: u128,
    bytes: u128,
    /// Last sample within a few ms of the uncongested delay, or last drain.
    fresh_at: Option<Instant>,
    /// A drain in progress and the budget it returns to.
    drain_until: Option<Instant>,
    restore: usize,
}
struct Packet {
    payload: usize,
    permit: Permit,
    sent_at: Instant,
}
/// Charge for one packet, from the budget or from the light reserve.
struct Permit {
    permit: OwnedSemaphorePermit,
    light: bool,
}
impl Permit {
    fn bytes(&self) -> usize {
        self.permit.num_permits()
    }
}
/// Payload acknowledged by the peer, independent of rounded semaphore charges.
/// The first receipt starts the clock and belongs to the preceding interval.
#[derive(Default)]
struct DeliveryRate {
    start: Option<Instant>,
    last: Option<Instant>,
    bytes: u64,
    trial: Option<(Instant, u64)>,
    blocked: bool,
}
impl DeliveryRate {
    fn idle(&self, now: Instant, base: Duration) -> bool {
        self.last.is_some_and(|last| {
            now.saturating_duration_since(last) > (base * 4).max(Duration::from_secs(1))
        })
    }

    fn record(&mut self, sent_at: Instant, now: Instant, bytes: usize, base: Duration) {
        // Old-window receipts can mask a slowdown. Ignore the whole batch
        // if its first packet predates the cut, then start a fresh interval.
        if self.trial.is_some_and(|(cut, _)| sent_at < cut) {
            return;
        }
        #[cfg(feature = "experimental-udp-trim")]
        if self.idle(now, base) {
            *self = Self::default();
        }
        self.last = Some(now);
        // Long-running calls should compare against recent traffic.
        if self.trial.is_none() && self.start.is_some_and(|start|
            now.saturating_duration_since(start) > (base * 8).max(Duration::from_secs(1)))
        {
            self.restart(now);
            return;
        }
        if self.start.is_some() {
            self.bytes = self.bytes.saturating_add(bytes as u64);
        } else {
            self.start = Some(now);
        }
    }

    fn rate(&self, now: Instant, span: Duration) -> Option<u64> {
        let elapsed = now.saturating_duration_since(self.start?);
        (elapsed >= span).then(|| (self.bytes as u128 * 1_000_000_000 / elapsed.as_nanos()) as u64)
    }

    fn restart(&mut self, now: Instant) {
        self.start = Some(now);
        self.bytes = 0;
    }

    fn begin(&mut self, now: Instant, base: Duration) -> bool {
        if self.blocked || self.trial.is_some() || self.bytes < LIGHT_FLOW as u64 {
            return false;
        }
        let Some(rate) = self.rate(now, base) else { return false };
        self.trial = Some((now, rate));
        self.start = None;
        self.bytes = 0;
        true
    }

    fn rollback(&mut self, now: Instant, base: Duration) -> bool {
        let Some((_, before)) = self.trial else { return false };
        let Some(after) = self.rate(now, base * 3) else { return false };
        // An SSH read may deliver several receipts together. A single
        // 8 KiB receipt at 3 Mbit/s shifts a 300 ms estimate by over 7%.
        // Confirm modest changes over twice the interval.
        #[cfg(not(feature = "experimental-udp-trim"))]
        if u128::from(after) * 100 >= u128::from(before) * 90
            && self.rate(now, base * 6).is_none()
        {
            return false;
        }
        self.trial = None;
        self.restart(now);
        // Do not oscillate between budgets on a throughput-limited path.
        // Another call or a gap in TCP delivery allows a fresh trial.
        self.blocked = u128::from(after) * 100 < u128::from(before) * 97;
        self.blocked
    }
}

struct State {
    limit: usize,
    debt: usize,
    held: HashMap<u32, VecDeque<Packet>>,
    active_until: Option<Instant>,
    /// Lowest `Delivered` round trip of the session; see `elastic::Path` for
    /// why it never ages.
    base: Option<Duration>,
    /// Uncongested delay for the budget without a call.
    recent: Recent,
    /// Doubling until the first queue, and again after a call.
    slow_start: bool,
    bulk: Bulk,
    // A reply already in the ordered SSH stream cannot pass a bulk burst.
    last_dns: Option<Instant>,
    /// Rounds while a call is active.
    call: Round,
    rate: DeliveryRate,
}
pub(super) struct TcpFlight {
    /// This hint controls I/O granularity only. Credit remains protected by the lock.
    tight_window: AtomicBool,
    available: Arc<Semaphore>,
    light: Arc<Semaphore>,
    state: Mutex<State>,
    normal: usize,
    target: Option<usize>,
    role: Role,
    #[cfg(any(test, feature = "experimental-udp-trim"))]
    trim_floor: usize,
}
pub(super) struct Reservation {
    budget: Arc<TcpFlight>,
    permit: Option<Permit>,
    payload: usize,
}
impl TcpFlight {
    pub(super) fn for_role(role: Role, normal: usize, target: Option<usize>) -> Arc<Self> {
        Self::with_reserve(role, normal, target, LIGHT_RESERVE)
    }
    #[cfg(test)]
    fn new(normal: usize, target: Option<usize>) -> Arc<Self> {
        Self::for_role(Role::Server, normal, target)
    }
    fn with_reserve(role: Role, normal: usize, target: Option<usize>, light: usize) -> Arc<Self> {
        let normal = normal.min(MAX);
        // Without a negotiated budget TCP is not charged here at all.
        let limit = if target.is_some() { BULK_START.min(normal) } else { normal };
        Arc::new(Self {
            tight_window: AtomicBool::new(false),
            available: Arc::new(Semaphore::new(limit)),
            light: Arc::new(Semaphore::new(light)),
            normal,
            target,
            // Uploads over SSH need more headroom for delayed peer receipts.
            #[cfg(any(test, feature = "experimental-udp-trim"))]
            trim_floor: target.unwrap_or(normal).min(normal)
                .saturating_sub(if matches!(role, Role::Client) { crate::TCP_CHUNK } else { 2 * crate::TCP_CHUNK })
                .max(crate::BASE_TCP_WINDOW),
            role,
            state: Mutex::new(State {
                limit,
                debt: 0,
                held: HashMap::new(),
                active_until: None,
                base: None,
                recent: Recent::default(),
                slow_start: true,
                bulk: Bulk::default(),
                last_dns: None,
                call: Round::default(),
                rate: DeliveryRate::default(),
            }),
        })
    }
    fn resize(&self, state: &mut State, limit: usize) {
        if limit < state.limit {
            let amount = state.limit - limit;
            state.debt += amount - self.available.forget_permits(amount);
        } else {
            let amount = limit - state.limit;
            let cancel = amount.min(state.debt);
            state.debt -= cancel;
            self.available.add_permits(amount - cancel);
        }
        state.limit = limit;
        if state.active_until.is_some() {
            // Resume normal packet sizes as soon as the path earns more credit.
            self.tight_window.store(limit <= self.floor(), Ordering::Relaxed);
        }
    }
    pub(super) fn tight_window(&self) -> bool {
        self.tight_window.load(Ordering::Relaxed)
    }

    /// Whether a TCP budget was negotiated for this session at all.
    pub(super) fn enabled(&self) -> bool {
        self.target.is_some()
    }
    fn restart_after_idle(&self) -> bool {
        matches!(self.role, Role::Server) && self.enabled()
    }
    fn floor(&self) -> usize {
        self.target.unwrap_or(self.normal).min(self.normal)
    }
    /// A flow carries a voice-like run: cap TCP and (re)start the hold time.
    /// A run that continues keeps the budget the delay has earned meanwhile.
    pub(super) fn activate(&self, now: Instant) {
        if self.target.is_none() {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if state.active_until.replace(now + HOLD).is_none() {
            state.call = Round::default();
            state.rate = DeliveryRate::default();
            self.resize(&mut state, self.floor());
        }
    }
    /// DNS should not activate the voice budget. On a long path, avoid
    /// opening with a full MiB ahead of repeated latency-sensitive replies.
    pub(super) fn dns_reply(&self, now: Instant) {
        if !self.restart_after_idle() {
            return;
        }
        let mut state = self.state.lock().unwrap();
        state.bulk.restart_window = None;
        let repeated = state.last_dns.replace(now)
            .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_secs(1));
        if repeated && state.active_until.is_none() && state.slow_start
            && state.base.is_some_and(|base| base >= Duration::from_millis(40))
        {
            state.slow_start = false;
            let limit = state.limit.min(BULK_FLOOR);
            self.resize(&mut state, limit);
        }
    }

    /// Adapt the budget to one `Delivered` round trip of `bytes`.
    fn follow_delay(&self, state: &mut State, sample: Duration, bytes: usize, now: Instant) {
        let base = state.base.map_or(sample, |known| known.min(sample));
        state.base = Some(base);
        let recent = state.recent.observe(sample, now);
        if self.target.is_none() {
            return;
        }
        if state.active_until.is_none() {
            self.follow_bulk(state, recent, sample, bytes, now);
            return;
        }
        // Once per round trip, on the mean delay of the budget's own bytes:
        // judging every sample halved the budget on each delay spike of a
        // jittery Wi-Fi path and held it at the floor. Light packets were
        // not charged, so they report delay but take no part.
        let Some((mean, _delivered)) = state.call.add(sample, bytes, now, base.max(ROUND)) else {
            return;
        };
        let target = self.floor();
        #[cfg(feature = "experimental-udp-trim")]
        if state.rate.rollback(now, base.max(ROUND)) {
            self.resize(state, state.limit.max(target));
            return;
        }
        #[cfg(not(feature = "experimental-udp-trim"))]
        if matches!(self.role, Role::Client) {
            // Wait for new-window payload, not the old queue draining.
            let span = base.max(Duration::from_millis(100));
            if state.limit < target && state.rate.rollback(now, span) {
                self.resize(state, target);
                return;
            }
            // A single slow round can be SSH startup. Wait for a standing
            // queue before removing one upload block.
            let slow = state.limit == target && state.debt == 0
                && self.available.available_permits() <= target / 2
                && mean >= Duration::from_millis(180)
                && mean.saturating_sub(base) >= (base / 2).max(BULK_CUT);
            if slow && state.call.slow_upload && target > crate::BASE_TCP_WINDOW
                // After a sample reset, one compressed batch of SSH
                // receipts can overstate the pre-cut throughput.
                && state.rate.begin(now, span * 3)
            {
                let limit = target.saturating_sub(crate::TCP_CHUNK / 2).max(crate::BASE_TCP_WINDOW);
                self.resize(state, limit);
            } else if state.limit < target
                && (mean < Duration::from_millis(150) || delay(base, mean) == Delay::Clear)
            {
                state.rate = DeliveryRate::default();
                self.resize(state, target);
                return;
            }
            state.call.slow_upload = slow;
        }
        match delay(base, mean) {
            Delay::Clear => {
                let limit = (state.limit + crate::TCP_CHUNK).min(self.normal);
                self.resize(state, limit);
            }
            Delay::Hold => {}
            Delay::Queued if state.limit > target => {
                let limit = (state.limit / 2).max(target);
                self.resize(state, limit);
            }
            #[cfg(feature = "experimental-udp-trim")]
            Delay::Queued => {
                // On a slow link even the starting window can leave a standing
                // queue. Only trim a busy window, after the last cut has drained.
                let queue = mean.saturating_sub(base);
                // The first short round can include TCP startup delay. Require
                // more evidence unless even this round took a long time.
                let enough = _delivered > LIGHT_FLOW as u128 || mean >= Duration::from_millis(180);
                if enough
                    && state.debt == 0
                    && self.available.available_permits() <= state.limit / 2
                    && queue >= (base / 2).max(BULK_CUT)
                {
                    let limit = interactive_limit(self.trim_floor, state.limit, base, mean);
                    if limit < state.limit && state.rate.begin(now, base.max(ROUND)) {
                        self.resize(state, limit);
                    }
                }
            }
            #[cfg(not(feature = "experimental-udp-trim"))]
            Delay::Queued => {}
        }
    }
    /// Without a call, follow the byte-weighted mean delay of each round.
    fn follow_bulk(&self, state: &mut State, base: Duration, sample: Duration, bytes: usize, now: Instant) {
        // Bytes in flight when this packet was acknowledged, itself included.
        let flight = (state.limit.saturating_sub(self.available.available_permits()) + bytes).min(state.limit);
        // Keep adapting when the usual floor still queues more than a
        // round trip in front of DNS. Preserve the negotiated voice floor.
        let dns = self.restart_after_idle() && state.last_dns.is_some_and(|last|
            now.saturating_duration_since(last) < Duration::from_secs(1));
        let floor = if dns && base >= Duration::from_millis(40) {
            (128 * 1024).max(self.floor()).min(BULK_FLOOR)
        } else {
            BULK_FLOOR
        }.min(self.normal);
        let bulk = &mut state.bulk;
        bulk.delay_bytes += sample.as_nanos() * bytes as u128;
        bulk.bytes += bytes as u128;
        if sample <= base + (base / 16).max(Duration::from_millis(2)) {
            bulk.fresh_at = Some(now);
        }
        let fresh_at = *bulk.fresh_at.get_or_insert(now);
        if let Some(until) = bulk.drain_until {
            if now < until {
                return;
            }
            bulk.drain_until = None;
            bulk.round_start = Some(now);
            (bulk.delay_bytes, bulk.bytes) = (0, 0);
            let restore = bulk.restore.max(state.limit);
            self.resize(state, restore);
            return;
        }
        let started = *bulk.round_start.get_or_insert(now);
        if now.saturating_duration_since(started) < base.max(ROUND) {
            return;
        }
        bulk.round_start = Some(now);
        let delay_bytes = std::mem::take(&mut bulk.delay_bytes);
        let acknowledged = std::mem::take(&mut bulk.bytes);
        if acknowledged == 0 {
            return;
        }
        let mean = Duration::from_nanos((delay_bytes / acknowledged) as u64);
        let queue = mean.saturating_sub(base);
        let keep = (base / 8).max(BULK_KEEP);
        if self.restart_after_idle() && !dns {
            // A full reset after every segment costs several RTTs. Allow
            // half a round of headroom for batched Delivered frames, never
            // more than a new session or the current congestion limit.
            let elapsed = now.saturating_duration_since(started);
            let bdp = acknowledged.saturating_mul(base.as_nanos()) / elapsed.as_nanos();
            let cap = (bdp.min(BULK_START as u128) as usize * 3 / 2).min(BULK_START);
            if bulk.restart_window.is_none_or(|(at, peak)| {
                now.saturating_duration_since(at) >= BASE_WINDOW || cap >= peak
            }) {
                bulk.restart_window = Some((now, cap));
            }
        }
        // The first receipts after opening or resuming a flow can include
        // SSH startup delay. Do not infer a full session queue from one
        // baseline window while most of the budget is still unused.
        let first = !std::mem::replace(&mut bulk.checked_first_round, true);
        // On shorter paths the saved round is cheap and a full window
        // can cost more in queue delay than a conservative restart.
        let startup = first && self.restart_after_idle() && !dns
            && base >= crate::elastic::LONG_RTT
            && acknowledged <= crate::BASE_TCP_WINDOW as u128 && flight <= BULK_FLOOR;
        if queue <= keep {
            // Only a budget that limits the sender earns more; an idle one
            // would otherwise reach 8 MiB and release it in one burst.
            if flight >= state.limit / 2 {
                let growth = if state.slow_start { flight } else { flight / 4 };
                let limit = (state.limit + growth.max(1024)).min(self.normal);
                self.resize(state, limit);
            }
        } else if !startup && queue > (base / 4).max(BULK_CUT) {
            // Leave `keep` of queue: what the path carried, plus that much.
            let target = (flight as u128 * (base + keep).as_nanos() / mean.as_nanos().max(1)) as usize;
            let limit = target.clamp(floor, self.normal).min(state.limit);
            self.resize(state, limit);
            state.slow_start = false;
        }
        if now.saturating_duration_since(fresh_at) >= DRAIN_AFTER && state.limit > floor {
            state.bulk.fresh_at = Some(now);
            state.bulk.restore = state.limit;
            state.bulk.drain_until = Some(now + base * 2 + ROUND);
            let half = (state.limit / 2).max(floor);
            self.resize(state, half);
        }
    }
    #[cfg(not(feature = "experimental-udp-trim"))]
    fn reset_idle_upload(&self, state: &mut State, now: Instant) {
        if matches!(self.role, Role::Client) && state.active_until.is_some()
            && state.rate.idle(now, state.base.unwrap_or(ROUND))
        {
            // With no new receipts there is no valid comparison. The next
            // burst should start at the negotiated window with a fresh clock.
            state.call = Round::default();
            state.rate = DeliveryRate::default();
            if state.limit < self.floor() {
                self.resize(state, self.floor());
            }
        }
    }

    pub(super) fn tick(&self, now: Instant) {
        let mut state = self.state.lock().unwrap();
        #[cfg(not(feature = "experimental-udp-trim"))]
        self.reset_idle_upload(&mut state, now);
        if state.active_until.is_some_and(|until| now >= until) {
            // Keep the call's budget and earn the rest back by delay: the queue
            // a jump to the full budget built is what the call was spared from.
            self.tight_window.store(false, Ordering::Relaxed);
            state.active_until = None;
            state.slow_start = true;
            state.bulk = Bulk::default();
        }
    }
    /// On a multi-hop download, reusing a full window from a previous burst
    /// can park hundreds of ms of data ahead of UDP in the SSH stream. Wait
    /// for a real idle interval, then earn the bulk window back gradually.
    fn restart_bulk(&self, state: &mut State, now: Instant) {
        let Some(since) = state.bulk.empty_since.take() else { return };
        // At the floor a restart cannot reduce the next burst. Keep the
        // measured feedback unless a pending drain could reopen the window.
        if state.limit <= BULK_FLOOR && state.bulk.drain_until.is_none() {
            state.bulk.restart_window = None;
            return;
        }
        let rtt = state.recent.current.unwrap_or_default();
        let idle = rtt.saturating_mul(4).max(Duration::from_secs(1));
        if now.saturating_duration_since(since) < idle {
            return;
        }
        // Discard the unfinished round and any pending drain restore. Neither
        // should grow a fresh window using measurements from the old burst.
        let cap = state.bulk.restart_window
            .filter(|(at, _)| state.bulk.drain_until.is_none()
                && now.saturating_duration_since(*at) < BASE_WINDOW)
            .map_or(BULK_FLOOR, |(_, peak)| peak.max(BULK_FLOOR));
        state.bulk = Bulk::default();
        state.slow_start = false;
        self.resize(state, state.limit.min(cap));
    }
    /// Charge `payload` bytes of flow `id`.
    pub(super) async fn reserve(self: &Arc<Self>, id: u32, payload: usize) -> Result<Reservation> {
        // Bound metadata too: a one-byte TCP frame still occupies one KiB of
        // the session budget until acknowledged or cancelled.
        let charge = payload.div_ceil(1024) * 1024;
        let light = {
            let mut state = self.state.lock().unwrap();
            if state.bulk.empty_since.is_some() && state.active_until.is_none() && state.held.is_empty() {
                self.restart_bulk(&mut state, Instant::now());
            }
            // The common bulk path only needs to know when the light-flow
            // allowance is exceeded. Avoid scanning the whole queue under
            // the session lock, especially on high-bandwidth, long paths.
            let mut used = charge;
            charge <= LIGHT_FLOW && state.held.get(&id).is_none_or(|packets| {
                packets.iter().all(|p| {
                    used += p.permit.bytes();
                    used <= LIGHT_FLOW
                })
            })
        };
        if light {
            if let Ok(permit) = self.light.clone().try_acquire_many_owned(charge as u32) {
                return Ok(Reservation {
                    budget: self.clone(),
                    permit: Some(Permit { permit, light: true }),
                    payload,
                });
            }
        }
        let permit = self
            .available
            .clone()
            .acquire_many_owned(charge as u32)
            .await
            .map_err(|_| "TCP flight budget closed")?;
        let permit = Permit { permit, light: false };
        Ok(Reservation {
            budget: self.clone(),
            permit: Some(permit),
            payload,
        })
    }
    fn give_back(&self, state: &mut State, permit: Permit) {
        Self::release(&mut state.debt, permit);
    }
    fn release(debt: &mut usize, permit: Permit) {
        let Permit { mut permit, light } = permit;
        if light {
            return;
        }
        let remove = (*debt).min(permit.num_permits());
        if remove > 0 {
            permit.split(remove).unwrap().forget();
            *debt -= remove;
        }
        drop(permit);
    }
    pub(super) fn acknowledge(&self, id: u32, bytes: usize, slots: usize) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let State { held, debt, .. } = &mut *state;
        let Some(packets) = held.get_mut(&id) else {
            return Ok(());
        };
        if slots == 0
            || slots > packets.len()
            || packets.iter().take(slots).map(|p| p.payload).sum::<usize>() != bytes
        {
            return Err("Invalid session TCP credit".into());
        }
        // A normal Delivered returns one packet. Release in place after
        // validating the whole prefix, without allocating a temporary list.
        let sent_at = packets.front().map(|packet| packet.sent_at);
        let mut charged = 0;
        for _ in 0..slots {
            let permit = packets.pop_front().unwrap().permit;
            if !permit.light {
                charged += permit.bytes();
            }
            Self::release(debt, permit);
        }
        if packets.is_empty() {
            held.remove(&id);
        }
        // Light packets still report the path delay; they charge nothing.
        if let Some(sent_at) = sent_at {
            let now = Instant::now();
            #[cfg(not(feature = "experimental-udp-trim"))]
            self.reset_idle_upload(&mut state, now);
            if state.active_until.is_some()
                && (matches!(self.role, Role::Client) || cfg!(feature = "experimental-udp-trim"))
            {
                let base = state.base.unwrap_or(ROUND);
                state.rate.record(sent_at, now, bytes, base);
            }
            self.follow_delay(&mut state, now.duration_since(sent_at), charged, now);
            if self.restart_after_idle() && state.active_until.is_none() {
                // A light receipt may be the last one after a charged packet.
                state.bulk.used |= charged > 0;
                if state.bulk.used && state.held.is_empty() {
                    state.bulk.empty_since = Some(now);
                }
            }
        }
        Ok(())
    }
    pub(super) fn retire(&self, id: u32, outbound_closed: &AtomicBool, cancelled: bool) {
        let mut state = self.state.lock().unwrap();
        outbound_closed.store(true, Ordering::Relaxed);
        if cancelled {
            self.clear_locked(&mut state, id);
        }
        // Graceful retirement keeps permits until late Delivered/Close. EOF
        // enqueued locally is not evidence that the peer received the bytes.
    }
    fn clear_locked(&self, state: &mut State, id: u32) {
        if let Some(packets) = state.held.remove(&id) {
            for packet in packets {
                self.give_back(state, packet.permit);
            }
        }
    }
    pub(super) fn clear(&self, id: u32) {
        let mut state = self.state.lock().unwrap();
        self.clear_locked(&mut state, id);
    }
    pub(super) fn close(&self) {
        self.available.close();
        self.light.close();
    }
    pub(super) fn snapshot(&self) -> TcpFlightSnapshot {
        let state = self.state.lock().unwrap();
        TcpFlightSnapshot {
            interactive: state.active_until.is_some(),
            configured_bytes: self.target,
            effective_bytes: state.limit,
            held_bytes: state
                .held
                .values()
                .flatten()
                .map(|p| p.permit.bytes())
                .sum(),
            flows_with_credit: state.held.len(),
            path_delay_ms: state.recent.current.map(|current| {
                state.recent.previous.map_or(current, |previous| previous.min(current)).as_millis() as u64
            }),
        }
    }
}
impl Reservation {
    pub(super) fn commit(
        mut self,
        id: u32,
        closed: &AtomicBool,
        send: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let mut state = self.budget.state.lock().unwrap();
        if closed.load(Ordering::Relaxed) {
            return Err("Flow closed".into());
        }
        state.held.entry(id).or_default().push_back(Packet {
            payload: self.payload,
            permit: self.permit.take().unwrap(),
            sent_at: Instant::now(),
        });
        let result = send();
        if result.is_err() {
            let packets = state.held.get_mut(&id).unwrap();
            self.permit = Some(packets.pop_back().unwrap().permit);
            if packets.is_empty() {
                state.held.remove(&id);
            }
        }
        result
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(permit) = self.permit.take() {
            let mut state = self.budget.state.lock().unwrap();
            self.budget.give_back(&mut state, permit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// One flow's short datagrams, as `Inner::note_datagram` feeds them: a
    /// call, alternating between the two directions.
    fn note_short(budget: &TcpFlight, run: &mut ShortRun, now: Instant) {
        let outgoing = run.outgoing <= run.incoming;
        if run.note(now, 160, outgoing) {
            budget.activate(now);
        }
    }
    fn activate(budget: &TcpFlight, now: Instant) {
        let mut run = ShortRun::new(now);
        for _ in 0..SHORT_RUN {
            note_short(budget, &mut run, now);
        }
    }
    #[test]
    fn isolated_datagrams_do_not_activate_and_short_gaps_do_not_release_bulk() {
        let budget = TcpFlight::new(MAX, Some(65536));
        let now = Instant::now();
        let mut run = ShortRun::new(now);
        for i in 0..20 {
            note_short(&budget, &mut run, now + Duration::from_secs(i));
        }
        assert!(!budget.snapshot().interactive);
        let now = now + Duration::from_secs(21);
        activate(&budget, now);
        budget.tick(now + Duration::from_secs(3));
        assert!(budget.snapshot().interactive);
        assert_eq!(budget.snapshot().effective_bytes, 65536);
        budget.tick(now + HOLD);
        assert!(!budget.snapshot().interactive);
        // The call's budget stays; delivery delay earns the rest back.
        assert_eq!(budget.snapshot().effective_bytes, 65536);
    }
    #[test]
    fn a_run_is_counted_per_flow_and_needs_twelve_within_the_window() {
        let budget = TcpFlight::new(MAX, Some(65536));
        let now = Instant::now();
        // Six lookups: twelve short datagrams, but two on each of six flows.
        for _ in 0..6 {
            let mut run = ShortRun::new(now);
            note_short(&budget, &mut run, now);
            note_short(&budget, &mut run, now + Duration::from_millis(40));
        }
        assert!(!budget.snapshot().interactive);
        // Eleven on one flow are not enough; the twelfth is, within 500 ms.
        let mut run = ShortRun::new(now);
        for index in 0..11 {
            note_short(&budget, &mut run, now + Duration::from_millis(20 * index));
        }
        assert!(!budget.snapshot().interactive);
        note_short(&budget, &mut run, now + Duration::from_millis(240));
        assert!(budget.snapshot().interactive);
        // Without a negotiated budget nothing activates.
        let disabled = TcpFlight::new(MAX, None);
        assert!(!disabled.enabled());
        activate(&disabled, now);
        assert!(!disabled.snapshot().interactive);
    }
    #[test]
    fn short_acks_of_a_bulk_download_do_not_look_like_a_call() {
        let budget = TcpFlight::new(MAX, Some(65536));
        let now = Instant::now();
        // QUIC downloads, slow to fast, with an ACK every second or eighth
        // datagram and a short last packet of a response every twentieth.
        // At 1 Mbit/s with an ACK every second datagram the volume limit alone
        // let a feed's flow pass for a call.
        for (mbit, every) in [(1u64, 2), (1, 8), (2, 2), (5, 8), (20, 8)] {
            let gap = Duration::from_micros(1200 * 8 / mbit);
            let mut run = ShortRun::new(now);
            for index in 0..(2_000_000 / gap.as_micros() as u64) {
                let at = now + gap * index as u32;
                let len = if index % 20 == 19 { 300 } else { 1200 };
                if run.note(at, len, false) {
                    budget.activate(at);
                }
                if index % every == every - 1 && run.note(at, 60, true) {
                    budget.activate(at);
                }
            }
            assert!(!budget.snapshot().interactive, "{mbit} Mbit/s QUIC, ACK per {every}, looked like a call");
        }
        // Short datagrams one way only, like a game server's state updates.
        let mut run = ShortRun::new(now);
        for index in 0..100u64 {
            if run.note(now + Duration::from_millis(10 * index), 120, false) {
                budget.activate(now);
            }
        }
        assert!(!budget.snapshot().interactive);
        // A video call: 50 voice packets and 150 video packets per second each way.
        let mut run = ShortRun::new(now);
        for index in 0..100u64 {
            let at = now + Duration::from_millis(5 * index);
            let len = if index % 8 < 2 { 160 } else { 1200 };
            if run.note(at, len, index % 2 == 0) {
                budget.activate(at);
            }
        }
        assert!(budget.snapshot().interactive);
    }
    #[test]
    fn a_call_with_a_quieter_side_still_counts() {
        let budget = TcpFlight::new(MAX, Some(65536));
        let now = Instant::now();
        // 50 voice packets per second out, 20 back (comfort noise and RTCP).
        let mut run = ShortRun::new(now);
        for index in 0..25u64 {
            let at = now + Duration::from_millis(20 * index);
            if run.note(at, 160, true) {
                budget.activate(at);
            }
            if index % 5 < 2 && run.note(at, 80, false) {
                budget.activate(at);
            }
        }
        assert!(budget.snapshot().interactive);
    }
    #[test]
    fn delay_thresholds_scale_with_the_path() {
        let ms = Duration::from_millis;
        assert_eq!(delay(ms(50), ms(60)), Delay::Clear);
        assert_eq!(delay(ms(50), ms(61)), Delay::Hold);
        assert_eq!(delay(ms(50), ms(80)), Delay::Queued);
        assert_eq!(delay(ms(300), ms(337)), Delay::Clear);
        assert_eq!(delay(ms(300), ms(374)), Delay::Hold);
        assert_eq!(delay(ms(300), ms(375)), Delay::Queued);
    }
    /// Send and acknowledge one packet of `size` on flow `id`, `rtt` later.
    async fn round(budget: &Arc<TcpFlight>, id: u32, size: usize, start: Instant, rtt: Duration) {
        let closed = AtomicBool::new(false);
        budget.reserve(id, size).await.unwrap().commit(id, &closed, || Ok(())).unwrap();
        // Model the round trip by back-dating the send time.
        budget.state.lock().unwrap().held.get_mut(&id).unwrap().back_mut().unwrap().sent_at = start;
        let mut state = budget.state.lock().unwrap();
        let packet = state.held.get_mut(&id).unwrap().pop_front().unwrap();
        if state.held[&id].is_empty() {
            state.held.remove(&id);
        }
        let charged = packet.permit.bytes();
        budget.give_back(&mut state, packet.permit);
        budget.follow_delay(&mut state, rtt, charged, start + rtt);
    }
    #[tokio::test]
    async fn an_active_budget_grows_on_a_clear_path_and_shrinks_to_the_floor_on_a_queue() {
        let floor = 96 * 1024;
        let budget = TcpFlight::new(MAX, Some(floor));
        let ms = Duration::from_millis;
        let now = Instant::now();
        // Without a call an idle sender earns nothing, whatever the delay.
        round(&budget, 1, 16384, now, ms(50)).await;
        assert_eq!(budget.snapshot().effective_bytes, BULK_START);
        assert!(!budget.tight_window());
        // Activation starts at the configured size, as the fixed budget did.
        budget.activate(now);
        assert_eq!(budget.snapshot().effective_bytes, floor);
        assert!(budget.tight_window());
        // Fast delivery: each round trip adds one chunk.
        for index in 1..=8 {
            round(&budget, 1, 16384, now + ms(50 * index), ms(52)).await;
        }
        let grown = budget.snapshot().effective_bytes;
        assert_eq!(grown, floor + 7 * 16384);
        assert!(!budget.tight_window());
        // A continuing call does not reset what the delay has earned.
        budget.activate(now + ms(100));
        assert_eq!(budget.snapshot().effective_bytes, grown);
        // One delay spike among a round's deliveries is jitter, not a queue.
        // (`round` reports a delivery at send time plus its delay.)
        round(&budget, 1, 16384, now + ms(312), ms(150)).await;
        for index in 0..9 {
            round(&budget, 1, 16384, now + ms(410 + 5 * index), ms(52)).await;
        }
        assert_eq!(budget.snapshot().effective_bytes, grown);
        // A queue halves it once per round trip. A lightly used window stays at the floor.
        round(&budget, 1, 16384, now + ms(500), ms(150)).await;
        assert_eq!(budget.snapshot().effective_bytes, grown / 2);
        round(&budget, 1, 16384, now + ms(510), ms(150)).await;
        assert_eq!(budget.snapshot().effective_bytes, grown / 2);
        for index in 0..10 {
            round(&budget, 1, 16384, now + ms(600 + 160 * index), ms(150)).await;
        }
        assert_eq!(budget.snapshot().effective_bytes, floor);
        assert!(budget.tight_window());
        // Expiry keeps the floor and slow-starts from it.
        budget.tick(now + ms(100) + HOLD);
        assert!(!budget.tight_window());
        assert_eq!(budget.snapshot().effective_bytes, floor);
        assert!(!budget.snapshot().interactive);
        for index in 0..3 {
            bulk_round(&budget, ms(50), now + HOLD + ms(200 + 60 * index)).await;
        }
        assert_eq!(budget.snapshot().effective_bytes, 4 * floor);
    }
    /// One 16 KiB `Delivered` while the sender keeps the whole budget in flight.
    async fn bulk_round(budget: &Arc<TcpFlight>, rtt: Duration, now: Instant) {
        acknowledged(budget, rtt, now, 16384);
    }
    /// A `Delivered` of `bytes` charged bytes (0 for a light packet) while the
    /// sender keeps the whole budget in flight.
    fn acknowledged(budget: &Arc<TcpFlight>, rtt: Duration, now: Instant, bytes: usize) {
        let spare = budget.available.available_permits();
        let taken = (spare > 0).then(|| budget.available.clone().try_acquire_many_owned(spare as u32).unwrap());
        let mut state = budget.state.lock().unwrap();
        if state.active_until.is_some() {
            let base = state.base.unwrap_or(ROUND);
            state.rate.record(now - rtt, now, bytes, base);
        }
        budget.follow_delay(&mut state, rtt, bytes, now);
        if let Some(permit) = taken {
            budget.give_back(&mut state, Permit { permit, light: false });
        }
    }
    #[cfg(feature = "experimental-udp-trim")]
    #[test]
    fn busy_call_can_trim_a_standing_queue_and_grow_back() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        for role in [Role::Client, Role::Server] {
            let budget = TcpFlight::for_role(role, MAX, Some(96 * 1024));
            budget.activate(start);
            // Light traffic can establish the baseline but cannot trigger a cut.
            acknowledged(&budget, ms(100), start, 0);
            acknowledged(&budget, ms(200), start + ms(100), 0);
            assert_eq!(budget.snapshot().effective_bytes, 96 * 1024);
            let low = if matches!(role, Role::Client) { 80 } else { 64 };
            for (at, delay, kib) in [
                (200, 155, 80),
                // Wait for receipts from the new window and three RTTs
                // of delivery before considering a second reduction.
                (300, 200, 80),
                (400, 200, 80),
                (500, 200, 80),
                (600, 200, 80),
                (700, 200, 80),
                (800, 200, low),
                (900, 101, low + 16),
                (1000, 101, low + 32),
                (1100, 101, low + 48),
                (1200, 200, 96),
            ] {
                acknowledged(&budget, ms(delay), start + ms(at), 3 * crate::TCP_CHUNK);
                assert_eq!(budget.snapshot().effective_bytes, kib * 1024);
                assert_eq!(budget.available.available_permits(), kib * 1024);
            }
        }
    }

    #[cfg(not(feature = "experimental-udp-trim"))]
    #[test]
    fn only_a_persistent_upload_queue_borrows_one_block_until_delay_recovers() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        for role in [Role::Client, Role::Server] {
            let budget = TcpFlight::for_role(role, MAX, Some(96 * 1024));
            budget.activate(start);
            acknowledged(&budget, ms(100), start, 0);
            for i in 1..=4 {
                acknowledged(&budget, ms(240), start + ms(100 * i), 3 * crate::TCP_CHUNK);
                let expected = if matches!(role, Role::Client) && i >= 3 { 88 } else { 96 };
                assert_eq!(budget.snapshot().effective_bytes, expected * 1024);
                assert_eq!(budget.available.available_permits(), expected * 1024);
            }
            acknowledged(&budget, ms(135), start + ms(500), crate::TCP_CHUNK);
            assert_eq!(budget.snapshot().effective_bytes, 96 * 1024);
            budget.tick(start + HOLD + ms(600));
            assert!(!budget.tight_window());
        }
    }

    #[cfg(not(feature = "experimental-udp-trim"))]
    #[test]
    fn upload_queue_evidence_expires_with_the_call() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let budget = TcpFlight::for_role(Role::Client, MAX, Some(96 * 1024));
        for now in [start, start + HOLD + ms(200)] {
            budget.activate(now);
            acknowledged(&budget, ms(100), now, 0);
            acknowledged(&budget, ms(230), now + ms(100), crate::TCP_CHUNK);
            assert_eq!(budget.snapshot().effective_bytes, 96 * 1024);
            budget.tick(now + HOLD + ms(100));
        }
    }

    #[cfg(not(feature = "experimental-udp-trim"))]
    #[test]
    fn upload_rollback_uses_only_new_payload_and_suppresses_another_cut() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let budget = TcpFlight::for_role(Role::Client, MAX, Some(96 * 1024));
        budget.activate(start);
        acknowledged(&budget, ms(100), start, 0);
        for at in [100, 200, 300] {
            acknowledged(&budget, ms(200), start + ms(at), 48 * 1024);
        }
        // The large receipt is for data sent before the reduction.
        acknowledged(&budget, ms(200), start + ms(400), 96 * 1024);
        for at in [500, 600, 700] {
            acknowledged(&budget, ms(200), start + ms(at), 32 * 1024);
            assert_eq!(budget.snapshot().effective_bytes, 88 * 1024);
        }
        for at in [800, 900, 1000, 1100] {
            acknowledged(&budget, ms(200), start + ms(at), 32 * 1024);
            assert_eq!(budget.snapshot().effective_bytes, 96 * 1024);
            assert_eq!(budget.available.available_permits(), 96 * 1024);
        }
        assert!(budget.state.lock().unwrap().rate.blocked);
        budget.tick(start + HOLD);
        budget.activate(start + HOLD + ms(100));
        assert!(!budget.state.lock().unwrap().rate.blocked);
    }

    #[cfg(not(feature = "experimental-udp-trim"))]
    #[test]
    fn idle_upload_abandons_an_incomplete_comparison() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let budget = TcpFlight::for_role(Role::Client, MAX, Some(96 * 1024));
        budget.activate(start);
        acknowledged(&budget, ms(100), start, 0);
        for at in [100, 200, 300] {
            acknowledged(&budget, ms(200), start + ms(at), 48 * 1024);
        }
        assert_eq!(budget.snapshot().effective_bytes, 88 * 1024);
        budget.tick(start + ms(1301));
        assert_eq!(budget.available.available_permits(), 96 * 1024);
        assert!(budget.state.lock().unwrap().rate.trial.is_none());
        assert!(budget.snapshot().interactive);
    }

    #[cfg(not(feature = "experimental-udp-trim"))]
    #[test]
    fn compressed_receipts_after_a_rate_reset_cannot_start_a_trial() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let budget = TcpFlight::for_role(Role::Client, MAX, Some(96 * 1024));
        budget.activate(start);
        acknowledged(&budget, ms(80), start, 0);
        for at in [500, 1000] {
            acknowledged(&budget, ms(120), start + ms(at), 48 * 1024);
        }
        acknowledged(&budget, ms(210), start + ms(1100), 8192);
        acknowledged(&budget, ms(210), start + ms(1200), 88 * 1024);
        assert_eq!(budget.snapshot().effective_bytes, 96 * 1024);
        acknowledged(&budget, ms(210), start + ms(1400), 40 * 1024);
        assert_eq!(budget.snapshot().effective_bytes, 88 * 1024);
    }

    #[test]
    fn moderate_queue_or_spare_capacity_keeps_the_starting_window() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        for (base, mean) in [(100, 145), (200, 280)] {
            let budget = TcpFlight::new(MAX, Some(96 * 1024));
            budget.activate(start);
            acknowledged(&budget, ms(base), start, 0);
            acknowledged(&budget, ms(mean), start + ms(base), 3 * crate::TCP_CHUNK);
            assert_eq!(budget.snapshot().effective_bytes, 96 * 1024);
            // Even a long delay on a lightly used connection is insufficient.
            {
                let mut state = budget.state.lock().unwrap();
                budget.follow_delay(&mut state, ms(500), crate::TCP_CHUNK, start + ms(2 * base));
            }
            assert_eq!(budget.snapshot().effective_bytes, 96 * 1024);
        }
    }

    #[cfg(feature = "experimental-udp-trim")]
    #[test]
    fn short_startup_sample_needs_more_evidence_before_a_cut() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let budget = TcpFlight::new(MAX, Some(96 * 1024));
        budget.activate(start);
        acknowledged(&budget, ms(87), start, 0);
        acknowledged(&budget, ms(171), start + ms(91), 2 * crate::TCP_CHUNK);
        assert_eq!(budget.snapshot().effective_bytes, 96 * 1024);
        acknowledged(&budget, ms(185), start + ms(182), 2 * crate::TCP_CHUNK);
        assert_eq!(budget.snapshot().effective_bytes, 64 * 1024);
    }

    #[cfg(feature = "experimental-udp-trim")]
    #[test]
    fn slow_delivery_restores_the_window_and_suppresses_repeated_cuts() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        for role in [Role::Client, Role::Server] {
            let budget = TcpFlight::for_role(role, MAX, Some(96 * 1024));
            budget.activate(start);
            acknowledged(&budget, ms(100), start, 0);
            acknowledged(&budget, ms(200), start + ms(100), 48 * 1024);
            assert!(budget.snapshot().effective_bytes < 96 * 1024);
            // A large acknowledgement for old data must not hide a slowdown.
            acknowledged(&budget, ms(200), start + ms(200), 96 * 1024);
            for at in [300, 400, 500] {
                acknowledged(&budget, ms(200), start + ms(at), 32 * 1024);
                assert!(budget.snapshot().effective_bytes < 96 * 1024);
            }
            for at in [600, 700, 800] {
                acknowledged(&budget, ms(200), start + ms(at), 32 * 1024);
                assert_eq!(budget.snapshot().effective_bytes, 96 * 1024);
                assert_eq!(budget.available.available_permits(), 96 * 1024);
            }
            acknowledged(&budget, ms(200), start + ms(2000), 32 * 1024);
            acknowledged(&budget, ms(200), start + ms(2100), 32 * 1024);
            assert!(budget.snapshot().effective_bytes < 96 * 1024);
        }
    }

    #[cfg(not(feature = "experimental-udp-trim"))]
    #[test]
    fn borderline_drop_needs_a_longer_sample() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        for (next, rollback) in [(114000, true), (126000, false)] {
            let mut rate = DeliveryRate::default();
            rate.record(t, t, 8192, ms(100));
            rate.record(t, t + ms(100), 40000, ms(100));
            assert!(rate.begin(t + ms(100), ms(100)));
            rate.record(t + ms(110), t + ms(210), 8192, ms(100));
            rate.record(t + ms(410), t + ms(510), 114000, ms(100));
            assert!(!rate.rollback(t + ms(510), ms(100)));
            assert!(rate.trial.is_some());
            rate.record(t + ms(710), t + ms(810), next, ms(100));
            assert_eq!(rate.rollback(t + ms(810), ms(100)), rollback);
            assert!(rate.trial.is_none());
        }
    }

    #[test]
    fn delivery_rate_counts_payload_over_elapsed_time_and_tolerates_three_percent() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut rate = DeliveryRate::default();
        rate.record(t, t, 64000, ms(100));
        rate.record(t, t + ms(100), 40000, ms(100));
        assert_eq!(rate.rate(t + ms(100), ms(100)), Some(400000));
        assert!(rate.begin(t + ms(100), ms(100)));
        rate.record(t, t + ms(200), 50000, ms(100));
        assert!(rate.start.is_none());
        rate.record(t + ms(110), t + ms(210), 123, ms(100));
        rate.record(t + ms(300), t + ms(810), 232800, ms(100));
        assert!(!rate.rollback(t + ms(810), ms(100)));
        assert!(rate.trial.is_none());
        assert!(!rate.blocked);
    }

    #[test]
    fn interactive_trim_respects_small_and_custom_budgets() {
        let ms = Duration::from_millis;
        for (start, expected) in [(64, 64), (80, 64), (96, 64), (256, 224)] {
            let budget = TcpFlight::new(MAX, Some(start * 1024));
            assert_eq!(
                interactive_limit(budget.trim_floor, start * 1024, ms(70), ms(300)),
                expected * 1024
            );
        }
    }

    #[test]
    fn dns_and_bulk_share_a_bounded_long_path_without_activating_voice() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        for (role, base, expected) in [(Role::Client, 75, BULK_START),
            (Role::Server, 10, BULK_START), (Role::Server, 75, BULK_FLOOR)] {
            let b = TcpFlight::for_role(role, MAX, Some(65536));
            acknowledged(&b, ms(base), now, 0);
            b.dns_reply(now);
            b.dns_reply(now + ms(1500));
            assert_eq!(b.snapshot().effective_bytes, BULK_START);
            b.dns_reply(now + ms(1600));
            assert_eq!(b.snapshot().effective_bytes, expected);
            assert!(!b.snapshot().interactive);
            if expected == BULK_FLOOR {
                acknowledged(&b, ms(350), now + ms(1700), 16384);
                assert_eq!(b.snapshot().effective_bytes, 128 * 1024);
                acknowledged(&b, ms(75), now + ms(1900), 16384);
                assert!(b.snapshot().effective_bytes > 128 * 1024);
                assert_eq!(b.available.available_permits(), b.snapshot().effective_bytes);
            }
        }
    }

    #[tokio::test]
    async fn light_only_preflight_must_not_restart_the_first_bulk_download() {
        let budget = TcpFlight::new(MAX, Some(65536));
        let closed = AtomicBool::new(false);
        for id in 1..=4 {
            budget.reserve(id, 1024).await.unwrap().commit(id, &closed, || Ok(())).unwrap();
            budget.acknowledge(id, 1024, 1).unwrap();
        }
        let mut state = budget.state.lock().unwrap();
        budget.restart_bulk(&mut state, Instant::now() + Duration::from_secs(3));
        assert_eq!(state.limit, BULK_START);
        assert!(state.slow_start);
    }
    #[test]
    fn idle_at_the_floor_preserves_feedback_unless_a_drain_would_restore_a_larger_window() {
        let budget = TcpFlight::new(MAX, Some(65536));
        let now = Instant::now();
        let mut state = budget.state.lock().unwrap();
        budget.resize(&mut state, BULK_FLOOR);
        state.slow_start = false;
        state.bulk.empty_since = Some(now);
        state.bulk.bytes = 16384;
        state.bulk.delay_bytes = 16384 * 50_000_000;
        budget.restart_bulk(&mut state, now + Duration::from_secs(2));
        assert_eq!(state.bulk.bytes, 16384);
        assert_eq!(state.bulk.delay_bytes, 16384 * 50_000_000);
        assert!(state.bulk.empty_since.is_none());
        state.bulk.empty_since = Some(now);
        state.bulk.restore = BULK_START;
        state.bulk.drain_until = Some(now + Duration::from_millis(100));
        budget.restart_bulk(&mut state, now + Duration::from_secs(2));
        assert!(state.bulk.drain_until.is_none());
        assert_eq!(state.bulk.restore, 0);
        assert_eq!(state.limit, BULK_FLOOR);
    }
    #[tokio::test]
    async fn idle_restart_is_server_only_and_requires_final_peer_receipt() {
        let closed = AtomicBool::new(false);
        for (role, target, enabled) in [
            (Role::Client, Some(65536), false),
            (Role::Server, None, false),
            (Role::Server, Some(65536), true),
        ] {
            let budget = TcpFlight::for_role(role, MAX, target);
            for _ in 0..3 {
                budget.reserve(1, crate::TCP_CHUNK).await.unwrap().commit(1, &closed, || Ok(())).unwrap();
            }
            budget.reserve(2, 1024).await.unwrap().commit(2, &closed, || Ok(())).unwrap();
            budget.acknowledge(1, 3 * crate::TCP_CHUNK, 3).unwrap();
            assert!(budget.state.lock().unwrap().bulk.empty_since.is_none());
            budget.acknowledge(2, 1024, 1).unwrap();
            assert_eq!(budget.state.lock().unwrap().bulk.empty_since.is_some(), enabled);
            drop(budget.reserve(3, 1024).await.unwrap());
            assert!(budget.state.lock().unwrap().bulk.empty_since.is_none());
            assert_eq!(budget.snapshot().effective_bytes, if target.is_some() { BULK_START } else { MAX });
        }
    }
    #[test]
    fn idle_restart_waits_four_rtts_and_discards_stale_growth() {
        let budget = TcpFlight::new(MAX, Some(65536));
        let now = Instant::now();
        let mut state = budget.state.lock().unwrap();
        state.recent.current = Some(Duration::from_millis(400));
        state.bulk.empty_since = Some(now);
        budget.restart_bulk(&mut state, now + Duration::from_millis(1599));
        assert_eq!(state.limit, BULK_START);
        state.bulk.empty_since = Some(now);
        state.bulk.restore = MAX;
        state.bulk.bytes = BULK_START as u128;
        budget.restart_bulk(&mut state, now + Duration::from_millis(1600));
        assert_eq!(state.limit, BULK_FLOOR);
        assert_eq!(budget.available.available_permits(), BULK_FLOOR);
        assert_eq!((state.bulk.restore, state.bulk.bytes), (0, 0));
        assert!(!state.slow_start);
        assert!(state.bulk.empty_since.is_none());
    }
    #[test]
    fn only_a_sparse_first_download_round_can_defer_a_cut() {
        let start = Instant::now();
        let late = Duration::from_millis(300);
        for (role, dns, bytes, rtt, expected) in [
            (Role::Server, false, 65536, 100, BULK_START),
            (Role::Server, false, 65536, 99, BULK_FLOOR),
            (Role::Server, false, 65537, 120, BULK_FLOOR),
            (Role::Client, false, 65536, 120, BULK_FLOOR),
            (Role::Server, true, 65536, 120, 128 * 1024),
        ] {
            let base = Duration::from_millis(rtt);
            let budget = TcpFlight::for_role(role, MAX, Some(65536));
            if dns {
                budget.dns_reply(start);
            }
            let mut state = budget.state.lock().unwrap();
            budget.follow_bulk(&mut state, base, late, bytes, start);
            budget.follow_bulk(&mut state, base, base, 0, start + base);
            assert_eq!(state.limit, expected);
            budget.follow_bulk(&mut state, base, late, bytes, start + base * 2);
            assert!(state.limit <= BULK_FLOOR);
        }
    }

    #[test]
    fn segmented_download_reuses_one_bounded_delivery_estimate() {
        let rtt = Duration::from_millis(100);
        for (bytes, limit, expected) in [
            (32, 1024, 256),
            (384, 1024, 576),
            (768, 2048, 1024),
            (512, 640, 640),
        ] {
            let budget = TcpFlight::new(MAX, Some(65536));
            let now = Instant::now();
            let mut state = budget.state.lock().unwrap();
            budget.follow_delay(&mut state, rtt, bytes * 512, now);
            budget.follow_delay(&mut state, rtt, bytes * 512, now + rtt);
            budget.resize(&mut state, limit * 1024);
            state.bulk.empty_since = Some(now + rtt);
            budget.restart_bulk(&mut state, now + Duration::from_secs(2));
            assert_eq!(state.limit, expected * 1024);
            assert_eq!(budget.available.available_permits(), state.limit);
            assert!(state.bulk.restart_window.is_none());
            state.bulk.empty_since = Some(now + Duration::from_secs(2));
            budget.restart_bulk(&mut state, now + Duration::from_secs(4));
            assert_eq!(state.limit, BULK_FLOOR);
        }
    }

    #[test]
    fn stale_delivery_pending_drain_and_dns_force_conservative_restart() {
        let now = Instant::now();
        for (age, drain, dns) in [
            (BASE_WINDOW, false, false),
            (Duration::from_secs(2), true, false),
            (Duration::from_secs(2), false, true),
        ] {
            let budget = TcpFlight::new(MAX, Some(65536));
            let mut state = budget.state.lock().unwrap();
            state.bulk.restart_window = Some((now, BULK_START));
            state.bulk.empty_since = Some(now);
            state.bulk.drain_until = drain.then_some(now + age);
            state.bulk.restore = MAX;
            drop(state);
            if dns {
                budget.dns_reply(now + age);
            }
            let mut state = budget.state.lock().unwrap();
            budget.restart_bulk(&mut state, now + age);
            assert_eq!(state.limit, BULK_FLOOR);
            assert_eq!(state.bulk.restore, 0);
        }
    }

    #[tokio::test]
    async fn idle_restart_respects_voice_and_outstanding_reservations() {
        let budget = TcpFlight::with_reserve(Role::Server, MAX, Some(65536), 0);
        let mut pending = Vec::new();
        for _ in 0..20 {
            pending.push(budget.reserve(1, crate::TCP_CHUNK).await.unwrap());
        }
        let now = Instant::now();
        {
            let mut state = budget.state.lock().unwrap();
            state.bulk.empty_since = Some(now);
            budget.restart_bulk(&mut state, now + Duration::from_secs(1));
            assert_eq!(state.debt, 20 * crate::TCP_CHUNK - BULK_FLOOR);
        }
        drop(pending);
        assert_eq!(budget.available.available_permits(), BULK_FLOOR);
        budget.activate(now);
        budget.state.lock().unwrap().bulk.empty_since = Some(now);
        drop(budget.reserve(2, 1024).await.unwrap());
        assert_eq!(budget.snapshot().effective_bytes, 65536);
        assert!(budget.state.lock().unwrap().bulk.empty_since.is_some());
    }
    #[tokio::test]
    async fn without_a_call_the_budget_follows_the_mean_delay_of_each_round() {
        let normal = 4 * 1024 * 1024;
        let budget = TcpFlight::new(normal, Some(96 * 1024));
        let ms = Duration::from_millis;
        let now = Instant::now();
        assert_eq!(budget.snapshot().effective_bytes, BULK_START);
        // Slow start: each round trip without a queue doubles a full budget.
        bulk_round(&budget, ms(50), now).await;
        bulk_round(&budget, ms(50), now + ms(50)).await;
        assert_eq!(budget.snapshot().effective_bytes, 2 * BULK_START);
        bulk_round(&budget, ms(50), now + ms(100)).await;
        assert_eq!(budget.snapshot().effective_bytes, normal);
        // A round whose bytes were 60 ms late: keep 20 ms of queue.
        bulk_round(&budget, ms(110), now + ms(150)).await;
        let cut = normal * 70 / 110;
        assert_eq!(budget.snapshot().effective_bytes, cut);
        // 25 ms of queue is kept as it is.
        bulk_round(&budget, ms(75), now + ms(210)).await;
        assert_eq!(budget.snapshot().effective_bytes, cut);
        // One spike among a round's deliveries is jitter, not a queue.
        bulk_round(&budget, ms(140), now + ms(215)).await;
        for index in 0..8 {
            bulk_round(&budget, ms(52), now + ms(220 + 5 * index)).await;
        }
        assert_eq!(budget.snapshot().effective_bytes, cut);
        bulk_round(&budget, ms(52), now + ms(260)).await;
        assert_eq!(budget.snapshot().effective_bytes, cut + cut / 4);
        // Never below the floor.
        for index in 0..12 {
            bulk_round(&budget, ms(1000), now + ms(400 + 60 * index)).await;
        }
        assert_eq!(budget.snapshot().effective_bytes, BULK_FLOOR);
        assert!(!budget.snapshot().interactive);
        // Never above the session budget.
        let budget = TcpFlight::new(BULK_START + 65536, Some(96 * 1024));
        bulk_round(&budget, ms(50), now).await;
        bulk_round(&budget, ms(50), now + ms(50)).await;
        assert_eq!(budget.snapshot().effective_bytes, BULK_START + 65536);
    }
    #[tokio::test]
    async fn light_packets_passing_the_writer_do_not_hide_a_queue() {
        let normal = 4 * 1024 * 1024;
        let budget = TcpFlight::new(normal, Some(96 * 1024));
        let ms = Duration::from_millis;
        let now = Instant::now();
        for index in 0..3 {
            bulk_round(&budget, ms(50), now + ms(50 * index)).await;
        }
        assert_eq!(budget.snapshot().effective_bytes, normal);
        // Bulk bytes wait 60 ms; ping replies on light flows pass at once.
        for index in 0..5 {
            bulk_round(&budget, ms(110), now + ms(105 + 5 * index)).await;
            acknowledged(&budget, ms(50), now + ms(107 + 5 * index), 0);
        }
        acknowledged(&budget, ms(50), now + ms(150), 0);
        assert_eq!(budget.snapshot().effective_bytes, normal * 70 / 110);
        // A round with light packets only decides nothing.
        acknowledged(&budget, ms(50), now + ms(160), 0);
        acknowledged(&budget, ms(50), now + ms(210), 0);
        assert_eq!(budget.snapshot().effective_bytes, normal * 70 / 110);
    }
    #[tokio::test]
    async fn a_kept_queue_is_drained_so_the_base_stays_the_paths_own() {
        let normal = 4 * 1024 * 1024;
        let budget = TcpFlight::new(normal, Some(96 * 1024));
        let ms = Duration::from_millis;
        let now = Instant::now();
        for index in 0..3 {
            bulk_round(&budget, ms(50), now + ms(50 * index)).await;
        }
        assert_eq!(budget.snapshot().effective_bytes, normal);
        // 25 ms of queue for five seconds: no cut, but no uncongested sample.
        for index in 0..50 {
            bulk_round(&budget, ms(75), now + ms(150 + 100 * index)).await;
            assert_eq!(budget.snapshot().effective_bytes, normal);
        }
        bulk_round(&budget, ms(75), now + ms(5150)).await;
        assert_eq!(budget.snapshot().effective_bytes, normal / 2);
        // Two round trips at half, then back.
        bulk_round(&budget, ms(50), now + ms(5200)).await;
        assert_eq!(budget.snapshot().effective_bytes, normal / 2);
        bulk_round(&budget, ms(50), now + ms(5280)).await;
        assert_eq!(budget.snapshot().effective_bytes, normal);
    }
    #[test]
    fn the_uncongested_delay_ages_so_a_slower_path_is_not_throttled_for_good() {
        let mut recent = Recent::default();
        let ms = Duration::from_millis;
        let now = Instant::now();
        assert_eq!(recent.observe(ms(50), now), ms(50));
        assert_eq!(recent.observe(ms(120), now + ms(5_000)), ms(50));
        // The previous window still remembers the faster path.
        assert_eq!(recent.observe(ms(120), now + ms(12_000)), ms(50));
        assert_eq!(recent.observe(ms(120), now + ms(22_000)), ms(120));
        // After a long silence nothing old is kept.
        assert_eq!(recent.observe(ms(300), now + ms(60_000)), ms(300));
    }
    #[tokio::test]
    async fn partial_credit_reopens_the_light_allowance_only_after_valid_delivery() {
        let budget = TcpFlight::new(MAX, Some(65536));
        let closed = AtomicBool::new(false);
        for size in [16384, 16383, 1] {
            budget.reserve(1, size).await.unwrap().commit(1, &closed, || Ok(())).unwrap();
        }
        // The last byte crossed the light boundary due to KiB rounding.
        assert_eq!(budget.light.available_permits(), LIGHT_RESERVE - LIGHT_FLOW);
        assert!(budget.acknowledge(1, 32768, 2).is_err());
        assert_eq!(budget.snapshot().held_bytes, LIGHT_FLOW + 1024);
        budget.acknowledge(1, 32767, 2).unwrap();
        let next = budget.reserve(1, 16384).await.unwrap();
        assert_eq!(budget.light.available_permits(), LIGHT_RESERVE - 16384);
        drop(next);
        budget.acknowledge(1, 1, 1).unwrap();
        assert_eq!(budget.snapshot().held_bytes, 0);
        assert_eq!(budget.light.available_permits(), LIGHT_RESERVE);
    }
    #[tokio::test]
    async fn a_light_flow_passes_a_full_budget() {
        let budget = TcpFlight::new(MAX, Some(65536));
        budget.activate(Instant::now());
        let closed = AtomicBool::new(false);
        // A download: its first 32 KiB are light, the rest fills the budget.
        for _ in 0..6 {
            budget.reserve(1, 16384).await.unwrap().commit(1, &closed, || Ok(())).unwrap();
        }
        assert_eq!(budget.available.available_permits(), 0);
        let blocked = {
            let budget = budget.clone();
            tokio::spawn(async move { budget.reserve(1, 16384).await })
        };
        // A ping reply on another connection does not wait behind it.
        let ping = tokio::time::timeout(Duration::from_millis(100), budget.reserve(2, 100))
            .await
            .expect("light flow waited")
            .unwrap();
        ping.commit(2, &closed, || Ok(())).unwrap();
        // More than a light flow carries goes through the budget.
        let large = {
            let budget = budget.clone();
            tokio::spawn(async move { budget.reserve(3, 3 * 16384).await })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!blocked.is_finished() && !large.is_finished());
        // Acknowledging light packets returns the reserve, not the budget.
        budget.acknowledge(2, 100, 1).unwrap();
        budget.acknowledge(1, 16384, 1).unwrap();
        assert_eq!(budget.light.available_permits(), LIGHT_RESERVE - 16384);
        assert_eq!(budget.available.available_permits(), 0);
        budget.acknowledge(1, 16384, 1).unwrap();
        assert_eq!(budget.light.available_permits(), LIGHT_RESERVE);
        // The download's first budget packet frees room for its next one.
        budget.acknowledge(1, 16384, 1).unwrap();
        tokio::time::timeout(Duration::from_secs(1), blocked).await.unwrap().unwrap().unwrap();
        budget.clear(1);
        large.abort();
    }
    #[test]
    fn the_datagram_port_is_read_from_every_address_form() {
        let ipv4 = [0, 0, 0, 1, 1, 1, 1, 1, 0, 53, 9, 9];
        assert_eq!(datagram_port(&ipv4), Some(53));
        let mut ipv6 = vec![0, 0, 0, 4];
        ipv6.extend_from_slice(&[0x20; 16]);
        ipv6.extend_from_slice(&[0x01, 0xbb, 7]);
        assert_eq!(datagram_port(&ipv6), Some(443));
        let mut domain = vec![0, 0, 0, 3, 11];
        domain.extend_from_slice(b"example.com");
        domain.extend_from_slice(&[0, 53]);
        assert_eq!(datagram_port(&domain), Some(53));
        // Truncated, fragmented or foreign payloads have no port.
        for invalid in [&[][..], &[0, 0, 0, 1, 1, 1, 1], &[0, 0, 1, 1, 1, 1, 1, 1, 0, 53], &[0, 0, 0, 9, 0, 0]] {
            assert_eq!(datagram_port(invalid), None);
        }
    }
    #[tokio::test]
    async fn shrink_waits_for_peer_credit_and_graceful_retirement_does_not_refund_early() {
        let budget = TcpFlight::with_reserve(Role::Server, MAX, Some(65536), 0);
        let closed = AtomicBool::new(false);
        for id in 0..16 {
            budget
                .reserve(id, 16384)
                .await
                .unwrap()
                .commit(id, &closed, || Ok(()))
                .unwrap();
        }
        activate(&budget, Instant::now());
        {
            // Deliveries report a standing queue, so the active budget stays at
            // its floor and only peer credit releases the excess.
            let mut state = budget.state.lock().unwrap();
            state.base = Some(Duration::from_millis(50));
            let sent_at = Instant::now() - Duration::from_millis(300);
            for packet in state.held.values_mut().flatten() {
                packet.sent_at = sent_at;
            }
        }
        budget.retire(0, &closed, false);
        assert_eq!(budget.snapshot().held_bytes, 262144);
        assert!(budget.acknowledge(0, 1, 1).is_err());
        let waiting = {
            let budget = budget.clone();
            tokio::spawn(async move { budget.reserve(100, 16384).await })
        };
        for id in 0..12 {
            budget.acknowledge(id, 16384, 1).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(!waiting.is_finished());
        budget.acknowledge(12, 16384, 1).unwrap();
        let reservation = tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        drop(reservation);
        for id in 13..16 {
            budget.clear(id);
        }
        assert_eq!(budget.available.available_permits(), 65536);
        assert_eq!(budget.snapshot().held_bytes, 0);
    }
    #[tokio::test]
    async fn cancellation_failed_enqueue_and_idle_recovery_return_exact_permits() {
        let budget = TcpFlight::new(MAX, Some(65536));
        let now = Instant::now();
        activate(&budget, now);
        let closed = AtomicBool::new(false);
        let reservation = budget.reserve(1, 1).await.unwrap();
        assert!(reservation
            .commit(1, &closed, || Err("writer stopped".into()))
            .is_err());
        assert_eq!(budget.available.available_permits(), 65536);
        let reservation = budget.reserve(2, 16384).await.unwrap();
        budget.retire(2, &closed, true);
        assert!(reservation
            .commit(2, &closed, || panic!("must not enqueue retired data"))
            .is_err());
        budget.tick(now + Duration::from_secs(16));
        assert_eq!(budget.available.available_permits(), 65536);
        assert_eq!(budget.light.available_permits(), LIGHT_RESERVE);
        assert!(!budget.snapshot().interactive);
    }
    #[tokio::test]
    async fn closing_budget_wakes_waiters_without_a_peer_ack() {
        let budget = TcpFlight::with_reserve(Role::Server, 65536, Some(65536), 0);
        let held = budget.reserve(1, 65536).await.unwrap();
        let waiting = {
            let budget = budget.clone();
            tokio::spawn(async move { budget.reserve(2, 1).await })
        };
        budget.close();
        assert!(tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .unwrap()
            .unwrap()
            .is_err());
        drop(held);
    }
}
