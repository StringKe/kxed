use super::*;
use crate::plugin::Plugin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Stall {
    Drain,
    Shutdown,
}

/// 记录三个 cleanup hook 的调用次数；`stall` 阶段的第一次调用永不返回，模拟调用方在该阶段取消。
struct Rerun {
    counts: Arc<[AtomicUsize; 3]>,
    stall: Stall,
}

impl Rerun {
    async fn enter(&self, index: usize, phase: Option<Stall>) {
        let calls = self.counts[index].fetch_add(1, Ordering::SeqCst) + 1;
        if calls == 1 && phase == Some(self.stall) {
            std::future::pending::<()>().await;
        }
    }
}

impl Plugin for Rerun {
    fn begin_drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.enter(0, None).await;
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.enter(1, Some(Stall::Drain)).await;
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.enter(2, Some(Stall::Shutdown)).await;
            Ok(())
        })
    }
}

async fn cancel_then_shutdown_again(stall: Stall) -> [usize; 3] {
    let counts: Arc<[AtomicUsize; 3]> = Arc::default();
    let mut manager = PluginManager::new();
    manager
        .register(Rerun {
            counts: counts.clone(),
            stall,
        })
        .unwrap();
    manager.boot().await.unwrap();
    let cancelled = tokio::time::timeout(Duration::from_millis(100), manager.shutdown()).await;
    assert!(
        cancelled.is_err(),
        "the first shutdown must stall in its hook"
    );
    manager.shutdown().await.unwrap();
    [0, 1, 2].map(|index| counts[index].load(Ordering::SeqCst))
}

/// shutdown 阶段被取消时 drain 已经完成，再次 shutdown 只重跑 shutdown hook。
#[tokio::test]
async fn a_shutdown_cancelled_during_shutdown_reruns_only_the_shutdown_hook() {
    assert_eq!(cancel_then_shutdown_again(Stall::Shutdown).await, [1, 1, 2]);
}

/// drain 阶段被取消时再次 shutdown 从 begin_drain 起全部重跑。
#[tokio::test]
async fn a_shutdown_cancelled_during_drain_reruns_from_begin_drain() {
    assert_eq!(cancel_then_shutdown_again(Stall::Drain).await, [2, 2, 1]);
}
