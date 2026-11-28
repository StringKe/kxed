use super::compute::Compute;
use kxed::prelude::*;
use kxed::prelude::{Deserialize, Serialize};
use kxed_bench::resources::{self, Sample};
use kxed_runtime::event::EventService;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{Notify, Semaphore};

static LEDGER: OnceLock<Mutex<Ledger>> = OnceLock::new();
static BLOCK_SECOND: AtomicBool = AtomicBool::new(false);
static SECOND_GATE: Semaphore = Semaphore::const_new(0);
static FAULT_FIRST: AtomicU64 = AtomicU64::new(0);
static FAULT_SECOND: AtomicU64 = AtomicU64::new(0);
static READY_SENDERS: OnceLock<Mutex<BTreeSet<u32>>> = OnceLock::new();
pub static CHANGED: Notify = Notify::const_new();
/// 等待方只在计数达到目标时读取账本与 metrics，不为每个回调付一次读取。
static WAKE_AT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

#[event]
pub struct Probe {
    pub run: u64,
    pub sequence: u32,
    pub sent_micros: u64,
    pub payload: Bytes,
}

#[event]
pub struct Fault {
    pub panic: bool,
}

#[event]
pub struct Convergence {
    pub publisher: u32,
}

#[on(Convergence, every_process)]
async fn observe_convergence(event: Convergence) {
    READY_SENDERS
        .get_or_init(Mutex::default)
        .lock()
        .expect("convergence ledger")
        .insert(event.publisher);
}

pub fn ready_senders() -> Vec<u32> {
    READY_SENDERS
        .get_or_init(Mutex::default)
        .lock()
        .expect("convergence ledger")
        .iter()
        .copied()
        .collect()
}

#[on(Probe, every_process)]
async fn observe_first(event: Probe) {
    record(0, event, None);
}

#[on(Probe, every_process)]
async fn observe_second(event: Probe) {
    if BLOCK_SECOND.load(Ordering::Acquire) {
        SECOND_GATE
            .acquire()
            .await
            .expect("benchmark gate")
            .forget();
    }
    record(1, event, None);
}

#[on(Fault, every_process)]
async fn fault_first(event: Fault) {
    assert!(!event.panic, "intentional Event subscriber panic");
    FAULT_FIRST.fetch_add(1, Ordering::Relaxed);
}

#[on(Fault, every_process)]
async fn fault_second(_event: Fault) {
    FAULT_SECOND.fetch_add(1, Ordering::Relaxed);
}

#[derive(Default)]
struct Listener {
    seen: Vec<bool>,
    latencies: Vec<u64>,
    completion_latencies: Vec<u64>,
    checksum: u64,
    duplicates: u64,
    invalid: u64,
}

#[derive(Default)]
struct Ledger {
    run: u64,
    payload_bytes: usize,
    expected: Option<Vec<u64>>,
    listeners: [Listener; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Counts {
    pub delivered: [usize; 2],
    pub duplicates: u64,
    pub invalid: u64,
    pub faults: [u64; 2],
    pub dropped: u64,
    pub item_rejects: u64,
    pub byte_rejects: u64,
    pub process_rejects: u64,
    pub panics: u64,
    pub in_flight_bytes: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    pub counts: Counts,
    pub latencies: Vec<u64>,
    pub completion_latencies: Vec<u64>,
    pub checksums: [u64; 2],
    pub resources: Sample,
}

pub fn reset(run: u64, total: u32, payload_bytes: usize, block_second: bool) {
    *ledger().lock().expect("benchmark ledger") = Ledger {
        run,
        payload_bytes,
        expected: None,
        listeners: std::array::from_fn(|_| Listener {
            seen: vec![false; total as usize],
            latencies: Vec::with_capacity(total as usize),
            ..Listener::default()
        }),
    };
    while let Ok(permit) = SECOND_GATE.try_acquire() {
        permit.forget();
    }
    BLOCK_SECOND.store(block_second, Ordering::Release);
}

pub fn reset_compute(run: u64, expected: Vec<u64>) {
    reset(run, expected.len() as u32, 0, false);
    ledger().lock().expect("benchmark ledger").expected = Some(expected);
}

pub fn release() {
    BLOCK_SECOND.store(false, Ordering::Release);
    SECOND_GATE.add_permits(1);
}

pub fn wake_at(first: usize, second: usize) {
    WAKE_AT[0].store(first, Ordering::Relaxed);
    WAKE_AT[1].store(second, Ordering::Relaxed);
}

pub fn now_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("host clock after Unix epoch")
        .as_micros() as u64
}

pub fn counts(service: &EventService) -> Counts {
    let ledger = ledger().lock().expect("benchmark ledger");
    let metrics = service.metrics_snapshot();
    Counts {
        delivered: std::array::from_fn(|index| ledger.listeners[index].latencies.len()),
        duplicates: ledger
            .listeners
            .iter()
            .map(|listener| listener.duplicates)
            .sum(),
        invalid: ledger
            .listeners
            .iter()
            .map(|listener| listener.invalid)
            .sum(),
        faults: [
            FAULT_FIRST.load(Ordering::Relaxed),
            FAULT_SECOND.load(Ordering::Relaxed),
        ],
        dropped: metrics.drop_total,
        item_rejects: metrics.subscriber_item_reject_total,
        byte_rejects: metrics.subscriber_byte_reject_total,
        process_rejects: metrics.process_byte_reject_total,
        panics: metrics.panic_total,
        in_flight_bytes: metrics.in_flight_bytes,
    }
}

pub fn report(service: &EventService) -> Result<Report, String> {
    let counts = counts(service);
    let ledger = ledger().lock().expect("benchmark ledger");
    let latencies = ledger
        .listeners
        .iter()
        .flat_map(|listener| listener.latencies.iter().copied())
        .collect();
    Ok(Report {
        counts,
        latencies,
        completion_latencies: ledger
            .listeners
            .iter()
            .flat_map(|listener| listener.completion_latencies.iter().copied())
            .collect(),
        checksums: std::array::from_fn(|index| ledger.listeners[index].checksum),
        resources: resources::capture()?,
    })
}

fn ledger() -> &'static Mutex<Ledger> {
    LEDGER.get_or_init(|| Mutex::new(Ledger::default()))
}

pub fn record_computed(index: usize, event: Compute, received: u64, value: u64) {
    record(
        index,
        Probe {
            run: event.run,
            sequence: event.sequence,
            sent_micros: event.sent_micros,
            payload: Bytes::new(),
        },
        Some((received, value)),
    );
}

fn record(index: usize, event: Probe, computation: Option<(u64, u64)>) {
    let completed = now_micros();
    let received = computation.map_or(completed, |(received, _)| received);
    let mut ledger = ledger().lock().expect("benchmark ledger");
    let result_valid = match (&ledger.expected, computation) {
        (Some(expected), Some((_, value))) => expected.get(event.sequence as usize) == Some(&value),
        (None, None) => true,
        _ => false,
    };
    let valid = event.run == ledger.run
        && result_valid
        && event.payload.len() == ledger.payload_bytes
        && event
            .payload
            .iter()
            .all(|byte| *byte == event.sequence as u8);
    let listener = &mut ledger.listeners[index];
    let Some(seen) = listener.seen.get_mut(event.sequence as usize) else {
        listener.invalid += 1;
        CHANGED.notify_one();
        return;
    };
    if !valid {
        listener.invalid += 1;
    } else if *seen {
        listener.duplicates += 1;
    } else {
        *seen = true;
        // ssh 多机下收发两端墙钟有 NTP 偏差，负延迟不代表投递错误。
        listener
            .latencies
            .push(received.saturating_sub(event.sent_micros));
        listener
            .completion_latencies
            .push(completed.saturating_sub(event.sent_micros));
        if let Some((_, value)) = computation {
            listener.checksum = listener.checksum.wrapping_add(value);
        }
        if listener.latencies.len() < WAKE_AT[index].load(Ordering::Relaxed) {
            return;
        }
    }
    CHANGED.notify_one();
}
