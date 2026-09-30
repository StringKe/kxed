use crate::executor::route_tell_contained;
use crate::handle::*;

pub(in crate::handle) fn register_task<F>(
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

pub(in crate::handle) fn register_required_task<F>(
    inner: &Arc<Inner>,
    name: &'static str,
    future: F,
) -> Result<(), ConfigError>
where
    F: Future<Output = ()> + Send + 'static,
{
    register_task(inner, TaskKind::Service, name, future)
        .then_some(())
        .ok_or_else(|| ConfigError::Invalid(format!("could not register Fabric service {name}")))
}

pub(in crate::handle) fn record_task_failure(inner: &Inner, message: String) {
    inner.task_failed.store(true, Ordering::Release);
    let _ = inner
        .task_failure_count
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
            Some(count.saturating_add(1))
        });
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

pub(in crate::handle) fn session_failure_hook(inner: &Arc<Inner>) -> SessionFailureHook {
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

pub(in crate::handle) fn retire_session(inner: &Arc<Inner>, session: Arc<Session>) {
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
    // 上界来自 `fabric.session.retire_deadline_ms`：无上界等待会把任何一次漏唤醒变成永久泄漏。
    let deadline = Instant::now() + inner.retire_deadline;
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

pub(in crate::handle) async fn drain_tasks(inner: &Arc<Inner>) {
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
        // Accept 与 mesh 可能在观察到 shutdown 前立刻注册 child。等待
        // 上述 parent 后，下一次 drain 才会稳定，并确保每个 network task 都已 join。
    }
}

pub(in crate::handle) fn reserve_gossip_addr(addr: SocketAddr) -> Result<SocketAddr, ConfigError> {
    let socket = std::net::UdpSocket::bind(addr)?;
    let actual = socket.local_addr()?;
    drop(socket);
    Ok(actual)
}

pub(in crate::handle) fn advertised_with_actual_port(
    advertise: SocketAddr,
    actual: SocketAddr,
) -> SocketAddr {
    if advertise.port() == 0 {
        SocketAddr::new(advertise.ip(), actual.port())
    } else {
        advertise
    }
}

/// 一次唤醒最多连续处理的本机消息数：摊薄 select 与唤醒开销，同时让 ask 结算与关闭信号每批至少被检查一次。
const LOCAL_DRAIN_BATCH: usize = 64;

pub(in crate::handle) async fn local_worker(
    handle: FabricHandle,
    receiver: Receiver<Budgeted<LocalMsg>>,
) {
    let mut ask_futures = FuturesUnordered::new();
    let mut input_open = true;
    // 关闭信号只登记一次：每轮新建 Notified 会反复加锁登记与注销，且处理消息期间的 notify_waiters 会丢失。
    let mut closed = std::pin::pin!(handle.inner.close_notify.notified());
    closed.as_mut().enable();
    loop {
        if !input_open {
            while ask_futures.next().await.is_some() {}
            return;
        }
        tokio::select! {
            message = receiver.recv_async() => match message {
                Ok(message) => {
                    let batch = std::iter::once(message)
                        .chain(receiver.try_iter().take(LOCAL_DRAIN_BATCH - 1));
                    for message in batch {
                        if let Some(ask) = route_local_tell(&handle, message) {
                            ask_futures.push(execute_local_ask(handle.inner.clone(), ask));
                        }
                    }
                }
                Err(_) => input_open = false,
            },
            _ = ask_futures.next(), if !ask_futures.is_empty() => {}
            () = &mut closed => return,
        }
    }
}

/// 就地执行 Tell；Ask 原样交回，由调用方放进 ask future 集合。
fn route_local_tell(
    handle: &FabricHandle,
    message: Budgeted<LocalMsg>,
) -> Option<Budgeted<LocalMsg>> {
    if matches!(message.item(), LocalMsg::Ask(_, _)) {
        return Some(message);
    }
    let LocalMsg::Tell(parts, _lease) = message.release() else {
        unreachable!("local mailbox message kind changed")
    };
    route_tell_contained(
        handle.inner.handler.as_ref(),
        parts,
        &handle.inner.metrics,
        None,
    );
    None
}

async fn execute_local_ask(inner: Arc<Inner>, message: Budgeted<LocalMsg>) {
    let permit = match inner.ask_handlers.clone().acquire_owned().await {
        Ok(permit) => permit,
        Err(_) => {
            let LocalMsg::Ask(parts, _lease) = message.release() else {
                unreachable!("local mailbox message kind changed")
            };
            inner.asks.complete(parts.corr, Err(AskErr::Closed));
            return;
        }
    };
    let (message, bytes) = message.into_parts();
    let LocalMsg::Ask(parts, lease) = message else {
        unreachable!("local mailbox message kind changed")
    };
    let Some(abandoned) = inner.asks.local_handler_cancellation(parts.corr) else {
        return;
    };
    let handler = inner.handler.clone();
    let asks = inner.asks.clone();
    let failure_inner = inner.clone();
    inner.local_ask_tasks.spawn(
        async move {
            let _resources = (permit, lease, bytes);
            let corr = parts.corr;
            let kind = parts.kind;
            let handler_result = tokio::select! {
                biased;
                () = abandoned.cancelled() => return,
                result = std::panic::AssertUnwindSafe(async move {
                    handler.on_ask_parts(parts).await
                })
                .catch_unwind() => result,
            };
            let result = match handler_result {
                Ok(Ok(parts)) => Ok(parts),
                Ok(Err(AskHandlerError::Handler(payload))) if payload.len() <= MAX_PAYLOAD => {
                    Err(AskErr::Handler(payload))
                }
                Ok(Err(AskHandlerError::Handler(_))) | Ok(Err(AskHandlerError::TooLarge)) => {
                    Err(AskErr::TooLarge)
                }
                Err(_) => {
                    tracing::error!(corr, kind, "fabric local ask handler panicked");
                    Err(AskErr::Handler(Bytes::from_static(HANDLER_PANIC_PAYLOAD)))
                }
            };
            asks.complete(corr, result);
        },
        move || {
            record_task_failure(&failure_inner, "Fabric local Ask execution panicked".into());
        },
    );
}

pub(in crate::handle) async fn deadline_wheel(handle: FabricHandle) {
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

pub(in crate::handle) async fn busy_ratio_monitor(handle: FabricHandle) {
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

pub(in crate::handle) fn busy_ratio_exceeds_threshold(ok: u64, busy: u64) -> bool {
    let attempts = ok.saturating_add(busy);
    attempts > 0 && (busy as u128) * 10 > attempts as u128
}

pub(in crate::handle) fn local_hello(inner: &Inner) -> PeerHello {
    PeerHello {
        node: inner.local_id,
        generation: inner.generation,
        capabilities: inner.capabilities,
        task_gates: TaskAdmissionGates::from_bits(inner.task_gates.load(Ordering::Acquire))
            .expect("stored Task admission gates"),
    }
}
