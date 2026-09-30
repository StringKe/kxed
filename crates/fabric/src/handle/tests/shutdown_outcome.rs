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
