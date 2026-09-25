use futures_util::FutureExt;
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginFuture, PluginManager, PluginShutdown, PluginStart,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

struct DropSignal(Arc<AtomicBool>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct OwnedService {
    entered: Arc<Notify>,
    stopped: Arc<AtomicBool>,
    observed_shutdown: Arc<AtomicBool>,
}

impl Plugin for OwnedService {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let entered = self.entered.clone();
            let guard = DropSignal(self.stopped.clone());
            ctx.spawn("held-service", async move {
                let _guard = guard;
                entered.notify_one();
                std::future::pending().await
            })?;
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.observed_shutdown
                .store(self.stopped.load(Ordering::Acquire), Ordering::Release);
            Ok(())
        })
    }
}

#[tokio::test]
async fn cancelled_cleanup_keeps_tasks_owned_until_a_resumed_shutdown_joins_them() {
    let stopped = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(Notify::new());
    let observed_shutdown = Arc::new(AtomicBool::new(false));
    let mut manager = PluginManager::new();
    manager
        .register(OwnedService {
            entered: entered.clone(),
            stopped: stopped.clone(),
            observed_shutdown: observed_shutdown.clone(),
        })
        .unwrap();
    manager.boot().await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), entered.notified())
        .await
        .unwrap();

    assert!(manager.shutdown().now_or_never().is_none());
    let resumed = tokio::time::timeout(Duration::from_secs(1), manager.shutdown())
        .await
        .unwrap();
    assert!(
        resumed.is_ok(),
        "joining a task the cancelled shutdown aborted is not a task failure: {resumed:?}"
    );
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(manager
        .readiness()
        .statuses()
        .iter()
        .all(|status| status.failure_count == 0));
    assert!(
        stopped.load(Ordering::Acquire),
        "the service remained detached after shutdown"
    );
    assert!(
        observed_shutdown.load(Ordering::Acquire),
        "plugin shutdown ran before its service was released"
    );
}
