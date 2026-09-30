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
    let running = crate::types::SESSION_ASK_HANDLERS as u64;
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
