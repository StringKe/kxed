//! 互斥锁后台续租守卫：按 `ttl / 3` 周期续租并在失锁时通过 `watch` 通道发出取消信号，守卫丢弃时立刻停止后台任务。

use super::{renew_lock, CacheLock};
use crate::cache::handle::clamp;
use crate::cache::{Cache, CacheKey};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const MAX_RETRY_PAUSE: Duration = Duration::from_secs(1);

/// [`CacheLock::spawn_renewal`] 返回的后台续租守卫；丢弃或调用 [`Self::stop`] 时立刻取消后台续租任务。
#[must_use = "dropping CacheLockRenewal stops background lease renewal at once"]
pub struct CacheLockRenewal {
    stop: watch::Sender<bool>,
    lost: watch::Receiver<bool>,
    task: Option<JoinHandle<()>>,
}

impl CacheLockRenewal {
    /// 后台续租是否已确认失锁（续租返回 `false` 或连续错误跨越整个租约期限）。
    pub fn is_lost(&self) -> bool {
        *self.lost.borrow()
    }

    /// 等待直至确认失锁；正常停止续租时保持挂起而不误触发。
    pub async fn lost(&self) {
        let mut rx = self.lost.clone();
        if rx.wait_for(|lost| *lost).await.is_err() {
            std::future::pending::<()>().await;
        }
    }

    /// 立刻停止后台续租任务（等价于丢弃守卫）。
    pub fn stop(mut self) {
        self.cancel_task();
    }

    fn cancel_task(&mut self) {
        let _ = self.stop.send(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Drop for CacheLockRenewal {
    fn drop(&mut self) {
        self.cancel_task();
    }
}

impl CacheLock {
    /// 启动后台续租任务，按 `ttl / 3` 周期调用原子续租；返回值丢弃时立刻停止续租，失锁时可通过 [`CacheLockRenewal::is_lost`] 与 [`CacheLockRenewal::lost`] 感知。
    pub fn spawn_renewal(&self, ttl: Duration) -> CacheLockRenewal {
        let (stop_tx, stop_rx) = watch::channel(false);
        let (lost_tx, lost_rx) = watch::channel(self.released);
        if self.released {
            return CacheLockRenewal {
                stop: stop_tx,
                lost: lost_rx,
                task: None,
            };
        }
        let ttl = clamp(ttl);
        let cache = self.cache.clone();
        let key = self.key.clone();
        let owner = self.owner.clone();
        let task = match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                Some(runtime.spawn(renew_loop(cache, key, owner, ttl, stop_rx, lost_tx)))
            }
            Err(_) => {
                tracing::warn!(
                    key = %key,
                    "cache: cannot spawn background lock renewal without a tokio runtime"
                );
                None
            }
        };
        CacheLockRenewal {
            stop: stop_tx,
            lost: lost_rx,
            task,
        }
    }
}

pub(crate) fn renewal_interval(ttl: Duration) -> Duration {
    (ttl / 3).max(Duration::from_millis(1))
}

async fn renew_loop(
    cache: Cache,
    key: CacheKey,
    owner: String,
    ttl: Duration,
    mut stop: watch::Receiver<bool>,
    lost: watch::Sender<bool>,
) {
    let period = renewal_interval(ttl);
    let mut lease_deadline = Instant::now().checked_add(ttl);
    let mut wait = period;
    loop {
        tokio::select! {
            _ = stop.wait_for(|stopped| *stopped) => return,
            () = tokio::time::sleep(wait) => {}
        }
        if *stop.borrow() {
            return;
        }
        match renew_lock(&cache, &key, &owner, ttl).await {
            Ok(true) => {
                lease_deadline = Instant::now().checked_add(ttl);
                wait = period;
            }
            Ok(false) => {
                tracing::warn!(
                    key = %key,
                    "cache: background lock renewal lost ownership"
                );
                let _ = lost.send(true);
                return;
            }
            Err(error) => {
                let now = Instant::now();
                let remaining =
                    lease_deadline.map(|deadline| deadline.saturating_duration_since(now));
                if remaining.is_some_and(|left| left.is_zero()) {
                    tracing::warn!(
                        error = %error,
                        key = %key,
                        "cache: background lock renewal failed past lease expiry"
                    );
                    let _ = lost.send(true);
                    return;
                }
                tracing::warn!(
                    error = %error,
                    key = %key,
                    "cache: background lock renewal failed; retrying before lease expiry"
                );
                wait = remaining
                    .map_or(period, |left| left.min(period).min(MAX_RETRY_PAUSE))
                    .max(Duration::from_millis(1));
            }
        }
    }
}
