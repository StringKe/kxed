use crate::config::{fred_error, redis_error};
use fred::clients::Pool;
use fred::prelude::ClientLike;
use fred::types::ConnectHandle;
use kxed_core::plugin::{PluginError, PluginResult};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::time::timeout;

/// 每个 client 自己的 Fred router task。plugin 从 `connect_pool` 起就持有它们，
/// shutdown 与 emergency drop 据此 join 或 abort；health task 共享同一份以发现已退出的 router。
#[derive(Clone, Default)]
pub(crate) struct ConnectionTasks(Arc<Mutex<Vec<ConnectHandle>>>);

impl ConnectionTasks {
    fn lock(&self) -> MutexGuard<'_, Vec<ConnectHandle>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn hold(&self, tasks: Vec<ConnectHandle>) {
        self.lock().extend(tasks);
    }

    pub(crate) fn take(&self) -> Vec<ConnectHandle> {
        std::mem::take(&mut *self.lock())
    }

    /// Fred 只在 quit 或重连次数耗尽时结束 router task，之后该 client 不会再连接。
    pub(crate) fn any_exited(&self) -> bool {
        self.lock().iter().any(ConnectHandle::is_finished)
    }
}

/// 回收从未发布的 pool：没有调用方在等 QUIT，abort 后 join 即完成回收。
/// 已按连接错误结束的 task 就是首因本身，只有 panic 才算回收失败。
pub(crate) async fn abort_and_join(tasks: Vec<ConnectHandle>) -> Vec<PluginError> {
    for task in &tasks {
        task.abort();
    }
    let mut errors = Vec::new();
    for task in tasks {
        if task.await.is_err_and(|error| error.is_panic()) {
            errors.push(redis_error("redis connection task panicked"));
        }
    }
    errors
}

pub(crate) async fn close_pool(
    pool: &Pool,
    tasks: Vec<ConnectHandle>,
    duration: Duration,
) -> PluginResult {
    let started = Instant::now();
    let remaining = || duration.saturating_sub(started.elapsed());
    let quit = match timeout(remaining(), pool.quit()).await {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(fred_error("redis shutdown failed", &error)),
        Err(_) => Some(redis_error("redis shutdown timed out")),
    };
    if let Some(error) = quit {
        abort_and_join(tasks).await;
        return Err(error);
    }
    let mut outcome = Ok(());
    for mut task in tasks {
        match timeout(remaining(), &mut task).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => {
                outcome = outcome.and(Err(fred_error("redis connection task failed", &error)));
            }
            Ok(Err(_)) => {
                outcome = outcome.and(Err(redis_error("redis connection task panicked")));
            }
            Err(_) => {
                task.abort();
                let _ = task.await;
                outcome = outcome.and(Err(redis_error("redis shutdown timed out")));
            }
        }
    }
    outcome
}
