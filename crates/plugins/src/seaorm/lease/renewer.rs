//! 分布式 `WorkerLease` 后台自动续租守卫：按 `ttl / 3`（夹紧下界）周期续租，
//! 失租或连续错误达上限时立即标脏，取消或 `Drop` 时中止后台任务。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sea_orm::DatabaseConnection;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::{WorkerLease, WorkerLeaseStore};

const MIN_RENEW_INTERVAL: Duration = Duration::from_millis(20);
const DEFAULT_MAX_CONSECUTIVE_ERRORS: u32 = 3;

/// 后台自动续租守卫：持有期间按 `ttl / 3` 周期续租，失租或连续错误达阈值时将 `is_owned()` 置为 `false`。
///
/// 主动调用 [`LeaseRenewer::stop`] 可优雅等待后台任务退出；直接丢弃时 `Drop` 会立即取消并中止后台任务。
pub struct LeaseRenewer {
    owned: Arc<AtomicBool>,
    cancel_tx: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

impl LeaseRenewer {
    /// 在默认租约表上启动后台自动续租守卫。
    #[must_use]
    pub fn spawn(db: DatabaseConnection, lease: WorkerLease, ttl: Duration) -> Self {
        Self::spawn_with_store(WorkerLeaseStore::default(), db, lease, ttl)
    }

    /// 在指定 [`WorkerLeaseStore`] 上启动后台自动续租守卫。
    #[must_use]
    pub fn spawn_with_store(
        store: WorkerLeaseStore,
        db: DatabaseConnection,
        lease: WorkerLease,
        ttl: Duration,
    ) -> Self {
        let owned = Arc::new(AtomicBool::new(true));
        let owned_bg = Arc::clone(&owned);
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let interval = renew_interval_for(ttl);

        let task = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // 跳过首拍立即触发，首个续租周期在一个 interval 后执行。
            ticker.tick().await;
            let mut consecutive_errors: u32 = 0;

            loop {
                tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_err() || *cancel_rx.borrow() {
                            break;
                        }
                    }
                    _ = ticker.tick() => {
                        match store.renew(&db, &lease, ttl).await {
                            Ok(Some(_)) => {
                                consecutive_errors = 0;
                            }
                            Ok(None) => {
                                owned_bg.store(false, Ordering::Release);
                                tracing::warn!(
                                    target: "kxed::seaorm::lease",
                                    lease_key = %lease.lease_key,
                                    owner_id = %lease.owner_id,
                                    fencing_token = lease.fencing_token,
                                    "worker 租约续租返回空，已标记失租"
                                );
                                break;
                            }
                            Err(err) => {
                                consecutive_errors = consecutive_errors.saturating_add(1);
                                tracing::warn!(
                                    target: "kxed::seaorm::lease",
                                    lease_key = %lease.lease_key,
                                    owner_id = %lease.owner_id,
                                    fencing_token = lease.fencing_token,
                                    consecutive_errors,
                                    error = %err,
                                    "worker 租约续租数据库异常"
                                );
                                if consecutive_errors >= DEFAULT_MAX_CONSECUTIVE_ERRORS {
                                    owned_bg.store(false, Ordering::Release);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        });

        Self {
            owned,
            cancel_tx,
            task: Some(task),
        }
    }

    /// 当前守卫是否仍认为租约有效归属本持有者。
    #[must_use]
    pub fn is_owned(&self) -> bool {
        self.owned.load(Ordering::Acquire)
    }

    /// 当前守卫是否已检测到失租（等价于 `!self.is_owned()`）。
    #[must_use]
    pub fn is_lost(&self) -> bool {
        !self.is_owned()
    }

    /// 发送取消信号，停止后续续租（非阻塞）。
    pub fn cancel(&self) {
        let _ = self.cancel_tx.send(true);
    }

    /// 发送取消信号并等待后台续租任务干净退出。
    pub async fn stop(mut self) {
        let _ = self.cancel_tx.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for LeaseRenewer {
    fn drop(&mut self) {
        let _ = self.cancel_tx.send(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

pub(super) fn renew_interval_for(ttl: Duration) -> Duration {
    let third = ttl.checked_div(3).unwrap_or(MIN_RENEW_INTERVAL);
    let half = ttl
        .checked_div(2)
        .unwrap_or(MIN_RENEW_INTERVAL)
        .max(MIN_RENEW_INTERVAL);
    third.clamp(MIN_RENEW_INTERVAL, half)
}
