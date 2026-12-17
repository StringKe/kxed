use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DrainPhase {
    draining: bool,
    shutdown: bool,
}

struct BackgroundDrainInner {
    state: Mutex<DrainPhase>,
    draining_tx: watch::Sender<bool>,
    shutdown_tx: watch::Sender<bool>,
    in_flight: AtomicUsize,
    token: RwLock<CancellationToken>,
}

/// 进程级后台任务排空协调句柄：统一对接管理端口 `/drain/tasks`（预排空暂停/恢复）与进程停机。
/// 框架注入 `AppState`，经 [`crate::plugin::PluginRun::background_drain`] 或 [`crate::AppCtxAccess::background_drain`] 获取。
#[derive(Clone)]
pub struct BackgroundDrain {
    inner: Arc<BackgroundDrainInner>,
}

impl std::fmt::Debug for BackgroundDrain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackgroundDrain")
            .field("draining", &self.is_draining())
            .field("shutdown", &self.is_shutdown())
            .field("in_flight", &self.in_flight())
            .finish()
    }
}

impl Default for BackgroundDrain {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundDrain {
    pub fn new() -> Self {
        let (draining_tx, _) = watch::channel(false);
        let (shutdown_tx, _) = watch::channel(false);
        Self {
            inner: Arc::new(BackgroundDrainInner {
                state: Mutex::new(DrainPhase {
                    draining: false,
                    shutdown: false,
                }),
                draining_tx,
                shutdown_tx,
                in_flight: AtomicUsize::new(0),
                token: RwLock::new(CancellationToken::new()),
            }),
        }
    }

    /// 当前是否处于预排空暂停或停机排空状态。
    pub fn is_draining(&self) -> bool {
        *self.inner.draining_tx.borrow()
    }

    /// 当前进程是否已进入不可逆的停机阶段。
    pub fn is_shutdown(&self) -> bool {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .shutdown
    }

    /// 当前由 [`BackgroundBatchGuard`] 持有的活跃后台批次数。
    pub fn in_flight(&self) -> usize {
        self.inner.in_flight.load(Ordering::Acquire)
    }

    /// 当前生效的后台暂停/排空令牌：`POST /drain/tasks` 或停机时取消，`DELETE /drain/tasks` 或 `POST /drain/tasks/resume` 恢复后换新。
    pub fn token(&self) -> CancellationToken {
        self.inner
            .token
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// 若当前已处于排空/暂停态则立即返回，否则等待直到 `POST /drain/tasks` 或停机触发。
    pub async fn draining(&self) {
        let mut rx = self.inner.draining_tx.subscribe();
        let _ = rx.wait_for(|draining| *draining).await;
    }

    /// 若当前未处于排空/暂停态则立即返回，否则等待直到 `DELETE /drain/tasks` 或 `POST /drain/tasks/resume` 恢复。
    pub async fn wait_resumed(&self) {
        let mut rx = self.inner.draining_tx.subscribe();
        let _ = rx.wait_for(|draining| !*draining).await;
    }

    /// 若当前已进入不可逆停机阶段则立即返回，否则等待直到 [`Self::enter_shutdown`] 被调用。
    pub async fn shutdown(&self) {
        let mut rx = self.inner.shutdown_tx.subscribe();
        let _ = rx.wait_for(|shutdown| *shutdown).await;
    }

    /// 原子检查当前未进入排空/停机并递增活跃批次计数，返回 RAII 守卫；
    /// 若已进入排空或停机则返回 `None`，与 [`Self::begin_drain`] 线性无竞态。
    #[must_use]
    pub fn try_enter_batch(&self) -> Option<BackgroundBatchGuard> {
        let phase = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if phase.draining || phase.shutdown {
            return None;
        }
        self.inner.in_flight.fetch_add(1, Ordering::AcqRel);
        drop(phase);
        Some(BackgroundBatchGuard {
            inner: Arc::clone(&self.inner),
        })
    }

    /// 无条件递增活跃批次计数并返回 RAII 守卫，析构时自动归还计数。
    pub fn enter_batch(&self) -> BackgroundBatchGuard {
        self.inner.in_flight.fetch_add(1, Ordering::AcqRel);
        BackgroundBatchGuard {
            inner: Arc::clone(&self.inner),
        }
    }

    /// 激活后台预排空暂停态：置 `draining = true` 并取消当前暂停令牌。
    pub fn begin_drain(&self) {
        let mut phase = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        phase.draining = true;
        self.inner.draining_tx.send_replace(true);
        self.inner
            .token
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .cancel();
    }

    /// 解除后台预排空暂停态并替换新令牌；若已进入不可逆停机阶段则返回 `false` 且保持 `draining = true`。
    pub fn cancel_drain(&self) -> bool {
        let mut phase = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if phase.shutdown {
            return false;
        }
        phase.draining = false;
        {
            let mut token = self
                .inner
                .token
                .write()
                .unwrap_or_else(|error| error.into_inner());
            if token.is_cancelled() {
                *token = CancellationToken::new();
            }
        }
        self.inner.draining_tx.send_replace(false);
        true
    }

    /// 标记进程进入不可逆停机阶段：同步激活排空态、取消令牌并拒绝后续 `cancel_drain`。
    pub fn enter_shutdown(&self) {
        let mut phase = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        phase.shutdown = true;
        phase.draining = true;
        self.inner.draining_tx.send_replace(true);
        self.inner.shutdown_tx.send_replace(true);
        self.inner
            .token
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .cancel();
    }
}

/// 活跃后台批次 RAII 守卫：持有期间计入 `GET /drain/tasks` 的 `in_flight`，析构时自动扣减。
#[must_use = "BackgroundBatchGuard decrements in_flight immediately if dropped"]
pub struct BackgroundBatchGuard {
    inner: Arc<BackgroundDrainInner>,
}

impl std::fmt::Debug for BackgroundBatchGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackgroundBatchGuard")
            .field("in_flight", &self.inner.in_flight.load(Ordering::Acquire))
            .finish()
    }
}

impl Drop for BackgroundBatchGuard {
    fn drop(&mut self) {
        self.inner.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pause_tracks_in_flight_resumes_with_fresh_token_and_locks_on_shutdown() {
        let drain = BackgroundDrain::new();
        assert!(!drain.is_draining());
        assert!(!drain.is_shutdown());
        assert_eq!(drain.in_flight(), 0);

        let token1 = drain.token();
        assert!(!token1.is_cancelled());

        let batch = drain.try_enter_batch().expect("admit batch while active");
        assert_eq!(drain.in_flight(), 1);

        drain.begin_drain();
        assert!(drain.is_draining());
        assert!(token1.is_cancelled());
        assert!(
            drain.try_enter_batch().is_none(),
            "new batches must be rejected while draining"
        );
        assert_eq!(drain.in_flight(), 1);

        drop(batch);
        assert_eq!(drain.in_flight(), 0);

        let resumed_waiter = tokio::spawn({
            let drain = drain.clone();
            async move {
                drain.wait_resumed().await;
            }
        });
        tokio::task::yield_now().await;
        assert!(!resumed_waiter.is_finished());

        assert!(drain.cancel_drain());
        assert!(!drain.is_draining());
        resumed_waiter.await.expect("wait_resumed should resolve");

        let token2 = drain.token();
        assert!(!token2.is_cancelled());
        let batch2 = drain.try_enter_batch().expect("admit batch after resume");
        assert_eq!(drain.in_flight(), 1);
        drop(batch2);
        assert_eq!(drain.in_flight(), 0);

        let shutdown_waiter = tokio::spawn({
            let drain = drain.clone();
            async move {
                drain.shutdown().await;
            }
        });
        tokio::task::yield_now().await;
        assert!(!shutdown_waiter.is_finished());

        drain.enter_shutdown();
        assert!(drain.is_shutdown());
        assert!(drain.is_draining());
        assert!(token2.is_cancelled());
        shutdown_waiter.await.expect("shutdown should resolve");
        assert!(!drain.cancel_drain());
        assert!(drain.is_draining());
        assert!(drain.try_enter_batch().is_none());
    }
}
