use crate::fabric::config::FabricConfigError;
use crate::fabric::handle::{FabricHandle, Inner, OwnedTask, TaskKind};
use crate::fabric::session::{CloseReason, PeerHello, PeerSession, SessionFailureHook};
use crate::fabric::types::{FABRIC_TASK_SLOTS, TASK_FAILURE_MESSAGES, TASK_FAILURE_MESSAGE_BYTES};
use crate::fabric::TaskAdmissionGates;
use futures_util::stream::FuturesUnordered;
use futures_util::{FutureExt, StreamExt};
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(in crate::fabric::handle) fn register_task<F>(
    inner: &Arc<Inner>,
    kind: TaskKind,
    name: &'static str,
    future: F,
) -> bool
where
    F: Future<Output = ()> + Send + 'static,
{
    let mut tasks = inner.tasks.lock();
    if inner.shutdown_done.load(Ordering::Acquire) || inner.closed.load(Ordering::Acquire) {
        return false;
    }
    if tasks.len() >= FABRIC_TASK_SLOTS {
        tasks.retain(|_, task| !task.is_finished());
    }
    if tasks.len() >= FABRIC_TASK_SLOTS {
        inner.metrics.task_reject.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    let id = inner.next_task.fetch_add(1, Ordering::Relaxed);
    let weak_inner = Arc::downgrade(inner);
    let task = tokio::spawn(async move {
        let result = std::panic::AssertUnwindSafe(future).catch_unwind().await;
        if let Some(inner) = weak_inner.upgrade() {
            match result {
                Ok(()) if kind == TaskKind::Service && !inner.closed.load(Ordering::Acquire) => {
                    let message = format!("Fabric service {name} ({id}) exited before shutdown");
                    tracing::error!(
                        task_id = id,
                        task = name,
                        "fabric service exited unexpectedly"
                    );
                    record_task_failure(&inner, message);
                }
                Err(_) => {
                    let message = format!("Fabric task {name} ({id}) panicked");
                    tracing::error!(task_id = id, task = name, "fabric owned task panicked");
                    record_task_failure(&inner, message);
                }
                _ => {}
            }
        }
    });
    tasks.insert(id, OwnedTask::new(task));
    true
}

pub(in crate::fabric::handle) fn register_required_task<F>(
    inner: &Arc<Inner>,
    name: &'static str,
    future: F,
) -> Result<(), FabricConfigError>
where
    F: Future<Output = ()> + Send + 'static,
{
    register_task(inner, TaskKind::Service, name, future)
        .then_some(())
        .ok_or_else(|| {
            FabricConfigError::Invalid(format!("could not register Fabric service {name}"))
        })
}

pub(in crate::fabric::handle) fn record_task_failure(inner: &Inner, message: String) {
    inner.task_failed.store(true, Ordering::Release);
    let mut count = inner.task_failure_count.load(Ordering::Acquire);
    while let Err(observed) = inner.task_failure_count.compare_exchange_weak(
        count,
        count.saturating_add(1),
        Ordering::AcqRel,
        Ordering::Acquire,
    ) {
        count = observed;
    }
    inner.metrics.task_failure.fetch_add(1, Ordering::Relaxed);
    {
        let mut failures = inner.task_failures.lock();
        if failures.len() < TASK_FAILURE_MESSAGES {
            failures.push(truncate_task_failure(message));
        }
    }
    // 消息先入表再唤醒订阅者，被唤醒的宿主读 `task_failures` 时一定能看到原因。
    inner.task_failure_signal.send_replace(true);
}

pub(in crate::fabric::handle) fn session_failure_hook(inner: &Arc<Inner>) -> SessionFailureHook {
    let inner = Arc::downgrade(inner);
    Arc::new(move |message| {
        if let Some(inner) = inner.upgrade() {
            record_task_failure(&inner, message);
        }
    })
}

fn truncate_task_failure(mut message: String) -> String {
    if message.len() <= TASK_FAILURE_MESSAGE_BYTES {
        return message;
    }
    message.truncate(message.floor_char_boundary(TASK_FAILURE_MESSAGE_BYTES));
    message
}

pub(in crate::fabric::handle) fn retire_session(inner: &Arc<Inner>, session: Arc<PeerSession>) {
    session.close(CloseReason::Retired);
    {
        let mut retired = inner.retired_sessions.lock();
        if inner.closed.load(Ordering::Acquire) {
            drop(retired);
            session.abort();
            return;
        }
        if retired.iter().any(|item| Arc::ptr_eq(item, &session)) {
            return;
        }
        retired.push(session.clone());
    }
    let weak_inner = Arc::downgrade(inner);
    let cleanup_session = session.clone();
    // 上界来自 `fabric.session.retire_timeout`：无上界等待会把任何一次漏唤醒变成永久泄漏。
    let deadline = Instant::now() + inner.retire_timeout;
    let task = async move {
        cleanup_session.shutdown_by(deadline).await;
        if let Some(inner) = weak_inner.upgrade() {
            inner
                .retired_sessions
                .lock()
                .retain(|item| !Arc::ptr_eq(item, &cleanup_session));
        }
    };
    if !register_task(inner, TaskKind::Work, "retired-session", task) {
        inner
            .retired_sessions
            .lock()
            .retain(|item| !Arc::ptr_eq(item, &session));
        session.abort();
    }
}

pub(in crate::fabric::handle) async fn drain_tasks(inner: &Arc<Inner>) {
    loop {
        let tasks = std::mem::take(&mut *inner.tasks.lock());
        if tasks.is_empty() {
            return;
        }
        for task in tasks.values() {
            task.abort();
        }
        let mut joins = tasks
            .into_values()
            .map(OwnedTask::join)
            .collect::<FuturesUnordered<_>>();
        while joins.next().await.is_some() {}
        // Accept 与 mesh 可能在观察到 shutdown 前立刻注册 child。等待上述 parent 后，下一次 drain 才会稳定，并确保每个 network task 都已 join。
    }
}

pub(in crate::fabric::handle) fn reserve_gossip_addr(
    addr: SocketAddr,
) -> Result<SocketAddr, FabricConfigError> {
    let socket = std::net::UdpSocket::bind(addr)?;
    let actual = socket.local_addr()?;
    drop(socket);
    Ok(actual)
}

pub(in crate::fabric::handle) fn advertised_with_actual_port(
    advertise: SocketAddr,
    actual: SocketAddr,
) -> SocketAddr {
    if advertise.port() == 0 {
        SocketAddr::new(advertise.ip(), actual.port())
    } else {
        advertise
    }
}

pub(in crate::fabric::handle) async fn deadline_wheel(handle: FabricHandle) {
    let mut interval = tokio::time::interval(Duration::from_millis(10));
    loop {
        tokio::select! {
            _ = interval.tick() => {
                handle.inner.asks.sweep();
                handle.inner.acks.sweep();
            }
            _ = handle.inner.close_notify.notified() => return,
        }
    }
}

pub(in crate::fabric::handle) async fn busy_ratio_monitor(handle: FabricHandle) {
    let first_sample = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut samples = tokio::time::interval_at(first_sample, Duration::from_secs(60));
    samples.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut previous_ok = handle.inner.metrics.tell_ok.load(Ordering::Relaxed);
    let mut previous_busy = handle.inner.metrics.tell_busy.load(Ordering::Relaxed);
    loop {
        tokio::select! {
            _ = samples.tick() => {
                let current_ok = handle.inner.metrics.tell_ok.load(Ordering::Relaxed);
                let current_busy = handle.inner.metrics.tell_busy.load(Ordering::Relaxed);
                let ok = current_ok.saturating_sub(previous_ok);
                let busy = current_busy.saturating_sub(previous_busy);
                previous_ok = current_ok;
                previous_busy = current_busy;
                if busy_ratio_exceeds_threshold(ok, busy) {
                    let attempts = ok.saturating_add(busy);
                    tracing::warn!(
                        busy,
                        attempts,
                        ratio = busy as f64 / attempts as f64,
                        "fabric Busy ratio exceeded 0.1 during the last minute"
                    );
                }
            }
            _ = handle.inner.close_notify.notified() => return,
        }
    }
}

pub(in crate::fabric::handle) fn busy_ratio_exceeds_threshold(ok: u64, busy: u64) -> bool {
    let attempts = ok.saturating_add(busy);
    attempts > 0 && (busy as u128) * 10 > attempts as u128
}

pub(in crate::fabric::handle) fn local_hello(inner: &Inner) -> PeerHello {
    PeerHello {
        node: inner.local_id,
        generation: inner.generation,
        capabilities: inner.capabilities,
        task_gates: TaskAdmissionGates::from_bits(inner.task_gates.load(Ordering::Acquire))
            .expect("stored Task admission gates"),
    }
}
