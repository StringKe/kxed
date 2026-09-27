use crate::config::{fred_error, redis_error};
use fred::error::Error;
use fred::types::ConnectHandle;
use kxed_core::plugin::{PluginError, PluginResult};
use std::future::Future;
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

    async fn exited(&self) {
        while !self.any_exited() {
            tokio::time::sleep(EXIT_POLL).await;
        }
    }
}

const EXIT_POLL: Duration = Duration::from_millis(10);

/// Fred 只向已订阅者广播首次连接结果，router task 在订阅前就失败时 `wait_for_connect` 永远等不到；
/// 因此同时等待任一 task 结束，不把一次拒绝连接拖成完整的 startup timeout。
pub(crate) async fn await_connected(
    tasks: &ConnectionTasks,
    connect: impl Future<Output = Result<(), Error>>,
    limit: Duration,
) -> PluginResult {
    tokio::select! {
        result = timeout(limit, connect) => match result {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(fred_error("redis connection failed", &error)),
            Err(_) => Err(redis_error("redis startup timed out")),
        },
        () = tasks.exited() => Err(redis_error("redis connection task exited during startup")),
    }
}

/// 回收结果：`failure` 是已按连接错误结束的 task 带回的 Fred 错误，只有 panic 才算回收失败。
pub(crate) struct Reclaimed {
    pub(crate) failure: Option<PluginError>,
    pub(crate) errors: Vec<PluginError>,
}

/// 回收从未发布的 pool：没有调用方在等 QUIT，abort 后 join 即完成回收。
pub(crate) async fn abort_and_join(tasks: Vec<ConnectHandle>) -> Reclaimed {
    for task in &tasks {
        task.abort();
    }
    let mut reclaimed = Reclaimed {
        failure: None,
        errors: Vec::new(),
    };
    for task in tasks {
        match task.await {
            Ok(Err(error)) if reclaimed.failure.is_none() => {
                reclaimed.failure = Some(fred_error("redis connection failed", &error));
            }
            Err(error) if error.is_panic() => {
                reclaimed
                    .errors
                    .push(redis_error("redis connection task panicked"));
            }
            _ => {}
        }
    }
    reclaimed
}

/// 跳过 QUIT 的停机路径：首个 panic 作首因，其余 panic 附带在 `Rollback` 里，不丢弃。
pub(crate) async fn abort_on_shutdown(tasks: Vec<ConnectHandle>) -> PluginResult {
    let mut errors = abort_and_join(tasks).await.errors.into_iter();
    let Some(primary) = errors.next() else {
        return Ok(());
    };
    let errors: Vec<PluginError> = errors.collect();
    Err(if errors.is_empty() {
        primary
    } else {
        PluginError::Rollback {
            primary: Box::new(primary),
            errors,
        }
    })
}

/// `quit` 由调用方传入 `Pool::quit()`；quit 失败时首因是 quit 错误，abort 后回收到的 task panic 作附带错误。
pub(crate) async fn close_pool(
    quit: impl Future<Output = Result<(), Error>>,
    tasks: Vec<ConnectHandle>,
    duration: Duration,
) -> PluginResult {
    let started = Instant::now();
    let remaining = || duration.saturating_sub(started.elapsed());
    let quit = match timeout(remaining(), quit).await {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(fred_error("redis shutdown failed", &error)),
        Err(_) => Some(redis_error("redis shutdown timed out")),
    };
    if let Some(primary) = quit {
        let Reclaimed { errors, .. } = abort_and_join(tasks).await;
        return Err(if errors.is_empty() {
            primary
        } else {
            PluginError::Rollback {
                primary: Box::new(primary),
                errors,
            }
        });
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
