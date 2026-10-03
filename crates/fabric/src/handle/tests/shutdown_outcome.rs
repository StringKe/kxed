use super::*;
use std::pin::Pin;

struct PendingAsk(Arc<Notify>);

impl MailboxHandler for PendingAsk {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        self.0.notify_one();
        Box::pin(std::future::pending())
    }
}

/// 被取消的 shutdown 由 guard 走 emergency stop 强制收尾，之后的调用不能再报告优雅完成。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_shutdown_reports_the_forced_stop_to_later_calls() {
    let started = Arc::new(Notify::new());
    let handle = FabricHandle::local_only(Arc::new(PendingAsk(started.clone()))).await;
    let asker = handle.clone();
    let ask = tokio::spawn(async move {
        asker
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    tokio::time::timeout(Duration::from_secs(1), started.notified())
        .await
        .expect("local inbound handler did not start");

    let far = Instant::now() + Duration::from_secs(30);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), handle.shutdown_by(far))
            .await
            .is_err(),
        "shutdown waits for the pending inbound ask"
    );
    assert!(!handle.is_running());
    assert!(
        !handle
            .shutdown_by(Instant::now() + Duration::from_secs(1))
            .await
    );
    assert!(
        !handle
            .shutdown_by(Instant::now() + Duration::from_secs(1))
            .await
    );
    let result = tokio::time::timeout(Duration::from_secs(1), ask)
        .await
        .expect("local ask caller remained detached")
        .expect("local ask caller panicked");
    assert_eq!(result, Err(AskErr::Interrupted));
}

struct StartedPendingAsk(AtomicU64);

impl MailboxHandler for StartedPendingAsk {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        self.0.fetch_add(1, Ordering::AcqRel);
        Box::pin(std::future::pending())
    }
}

/// 停机超过 deadline 时，排在挂起 handler 后面、从未执行的远端 ask 必须回 never-delivered 的 `Closed`，
/// 调用方才能改投；只有已在执行的 ask 才按 `Interrupted` 结算。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queued_remote_asks_settle_closed_when_shutdown_overruns() {
    let handler = Arc::new(StartedPendingAsk(AtomicU64::new(0)));
    let (caller, callee) = tcp_pair(CountingHandler::new(), handler.clone())
        .await
        .unwrap();
    let peer = callee.local_id();
    let running = crate::session::SESSION_ASK_CLASS_HANDLERS as u64;
    let asks = (0..=running)
        .map(|_| {
            let caller = caller.clone();
            tokio::spawn(async move {
                caller
                    .ask(Dest::Node(peer), 40, Bytes::new(), Duration::from_secs(30))
                    .await
            })
        })
        .collect::<Vec<_>>();
    tokio::time::timeout(Duration::from_secs(5), async {
        while handler.0.load(Ordering::Acquire) < running {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the per-session handler slots did not fill");
    tokio::time::sleep(Duration::from_millis(50)).await;

    assert!(
        !callee
            .shutdown_by(Instant::now() + Duration::from_millis(200))
            .await
    );
    let mut outcomes = Vec::new();
    for ask in asks {
        outcomes.push(
            tokio::time::timeout(Duration::from_secs(5), ask)
                .await
                .expect("the caller was not settled")
                .unwrap(),
        );
    }
    assert_eq!(handler.0.load(Ordering::Acquire), running);
    let closed = outcomes
        .iter()
        .filter(|outcome| **outcome == Err(AskErr::Closed))
        .count();
    let interrupted = outcomes
        .iter()
        .filter(|outcome| **outcome == Err(AskErr::Interrupted))
        .count();
    assert_eq!((closed, interrupted), (1, running as usize), "{outcomes:?}");
    caller.shutdown().await;
}

async fn wait_inbound_busy(handle: &FabricHandle) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while tokio::time::timeout(Duration::from_millis(5), handle.inner.inbound.wait_idle())
            .await
            .is_ok()
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the ask never reached the inbound gate");
}

/// 已取得 session 额度、仍在等全局 handler 额度的远端 ask，停机开始后拿到全局额度也不能再执行。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_ask_waiting_for_a_global_slot_settles_closed_after_shutdown_begins() {
    let handler = Arc::new(StartedPendingAsk(AtomicU64::new(0)));
    let (caller, callee) = tcp_pair(CountingHandler::new(), handler.clone())
        .await
        .unwrap();
    let all_slots = callee
        .inner
        .ask_handlers
        .clone()
        .acquire_many_owned(crate::types::ASK_SLOTS as u32)
        .await
        .unwrap();
    let peer = callee.local_id();
    let asker = caller.clone();
    let ask = tokio::spawn(async move {
        asker
            .ask(Dest::Node(peer), 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    wait_inbound_busy(&callee).await;

    callee.begin_shutdown();
    drop(all_slots);
    let outcome = tokio::time::timeout(Duration::from_secs(5), ask)
        .await
        .expect("the caller was not settled")
        .unwrap();
    assert_eq!(outcome, Err(AskErr::Closed));
    assert_eq!(handler.0.load(Ordering::Acquire), 0);
    callee.shutdown().await;
    caller.shutdown().await;
}

/// 本机 mailbox 里排队、停机开始时尚未取得执行额度的 ask 回 `Closed`，不在 handler 停止后执行。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queued_local_ask_settles_closed_after_shutdown_begins() {
    let handler = Arc::new(StartedPendingAsk(AtomicU64::new(0)));
    let handle = FabricHandle::local_only(handler.clone()).await;
    let all_slots = handle
        .inner
        .ask_handlers
        .clone()
        .acquire_many_owned(crate::types::ASK_SLOTS as u32)
        .await
        .unwrap();
    let asker = handle.clone();
    let ask = tokio::spawn(async move {
        asker
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    wait_inbound_busy(&handle).await;

    handle.begin_shutdown();
    drop(all_slots);
    let outcome = tokio::time::timeout(Duration::from_secs(5), ask)
        .await
        .expect("the caller was not settled")
        .unwrap();
    assert_eq!(outcome, Err(AskErr::Closed));
    assert_eq!(handler.0.load(Ordering::Acquire), 0);
    assert!(
        handle
            .shutdown_by(Instant::now() + Duration::from_secs(5))
            .await
    );
}

/// 已交给执行器、首次 poll 前就遇到停机的本机 ask，handler 从未执行，调用方得到 `Closed` 而不是 `Interrupted`。
#[tokio::test]
async fn a_spawned_but_unpolled_local_ask_settles_closed_on_shutdown() {
    let handler = Arc::new(StartedPendingAsk(AtomicU64::new(0)));
    let handle = FabricHandle::local_only(handler.clone()).await;
    let all_slots = handle
        .inner
        .ask_handlers
        .clone()
        .acquire_many_owned(crate::types::ASK_SLOTS as u32)
        .await
        .unwrap();
    let asker = handle.clone();
    let ask = tokio::spawn(async move {
        asker
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    wait_inbound_busy(&handle).await;

    handle.inner.local_ask_tasks.close();
    drop(all_slots);
    tokio::time::timeout(Duration::from_secs(5), handle.inner.inbound.wait_idle())
        .await
        .expect("the spawned ask task never released its inbound lease");
    handle.shutdown().await;
    let outcome = tokio::time::timeout(Duration::from_secs(5), ask)
        .await
        .expect("the caller was not settled")
        .unwrap();
    assert_eq!(outcome, Err(AskErr::Closed));
    assert_eq!(handler.0.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn a_completed_graceful_shutdown_stays_graceful_on_later_calls() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    assert!(
        handle
            .shutdown_by(Instant::now() + Duration::from_secs(5))
            .await
    );
    assert!(
        handle
            .shutdown_by(Instant::now() + Duration::from_secs(5))
            .await
    );
}
