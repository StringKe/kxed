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

/// 首次连接失败时报告的文案：业务 pool 在 start 阶段，探测 client 在 ready 阶段。
pub(crate) struct Stage {
    pub(crate) failed: &'static str,
    timed_out: &'static str,
    exited: &'static str,
}

pub(crate) const STARTUP: Stage = Stage {
    failed: "redis connection failed",
    timed_out: "redis startup timed out",
    exited: "redis connection task exited during startup",
};

pub(crate) const PROBE: Stage = Stage {
    failed: "redis health check failed",
    timed_out: "redis probe connection timed out",
    exited: "redis probe connection task exited",
};

/// Fred 只向已订阅者广播首次连接结果，router task 在订阅前就失败时 `wait_for_connect` 永远等不到；
/// 因此同时等待任一 task 结束，不把一次拒绝连接拖成完整的 startup timeout。
pub(crate) async fn await_connected(
    tasks: &ConnectionTasks,
    connect: impl Future<Output = Result<(), Error>>,
    limit: Duration,
    stage: &Stage,
) -> PluginResult {
    tokio::select! {
        result = timeout(limit, connect) => match result {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(fred_error(stage.failed, &error)),
            Err(_) => Err(redis_error(stage.timed_out)),
        },
        () = tasks.exited() => Err(redis_error(stage.exited)),
    }
}

/// 单个 client 的首次连接，与 pool 同样监视 router task 提前结束；失败时回收 task，
/// 已结束的 task 带回的 Fred 错误比超时或退出信号更具体，取它作首因。
pub(crate) async fn connect_single(
    task: ConnectHandle,
    connect: impl Future<Output = Result<(), Error>>,
    limit: Duration,
    stage: &Stage,
) -> PluginResult<ConnectHandle> {
    let tasks = ConnectionTasks::default();
    tasks.hold(vec![task]);
    let _held = AbortHeldOnDrop(&tasks);
    let connected = await_connected(&tasks, connect, limit, stage).await;
    let mut held = tasks.take();
    match connected {
        Ok(()) => held.pop().ok_or_else(|| redis_error(stage.exited)),
        Err(primary) => {
            let Reclaimed { failure, errors } = abort_and_join(held).await;
            let primary = failure.map_or(primary, |error| fred_error(stage.failed, &error));
            Err(with_attached(primary, errors))
        }
    }
}

/// 等待首次连接的 future 被丢弃时，abort 尚未取回的 router task。
struct AbortHeldOnDrop<'a>(&'a ConnectionTasks);

impl Drop for AbortHeldOnDrop<'_> {
    fn drop(&mut self) {
        for task in self.0.take() {
            task.abort();
        }
    }
}

/// 回收结果：`failure` 是已按连接错误结束的 task 带回的 Fred 错误，只有 panic 才算回收失败。
pub(crate) struct Reclaimed {
    pub(crate) failure: Option<Error>,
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
                reclaimed.failure = Some(error);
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

pub(crate) fn with_attached(primary: PluginError, errors: Vec<PluginError>) -> PluginError {
    if errors.is_empty() {
        primary
    } else {
        PluginError::Rollback {
            primary: Box::new(primary),
            errors,
        }
    }
}

/// 首条错误作首因，其余附带在 `Rollback` 里，不丢弃任何一个 task 的结局。
fn first_as_primary(errors: Vec<PluginError>) -> PluginResult {
    let mut errors = errors.into_iter();
    match errors.next() {
        None => Ok(()),
        Some(primary) => Err(with_attached(primary, errors.collect())),
    }
}

pub(crate) async fn abort_on_shutdown(tasks: Vec<ConnectHandle>) -> PluginResult {
    first_as_primary(abort_and_join(tasks).await.errors)
}

/// 关闭 future 被外层期限丢弃时 JoinHandle 只会 detach，由它在 drop 时逐个 abort，router task 不脱离生命周期。
struct AbortOnDrop(Vec<ConnectHandle>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

/// `quit` 由调用方传入 `Pool::quit()`。Fred 先等在途命令全部回复才写出 QUIT，网络黑洞下它在期限内完成不了；
/// 期限内没关完的连接 abort 即关闭，属于正常完成，只有 task 失败或 panic 才是停机错误。
pub(crate) async fn close_pool(
    quit: impl Future<Output = Result<(), Error>>,
    tasks: Vec<ConnectHandle>,
    duration: Duration,
) -> PluginResult {
    let mut pending = AbortOnDrop(tasks);
    let started = Instant::now();
    let remaining = || duration.saturating_sub(started.elapsed());
    match timeout(remaining(), quit).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(error = %error, "redis quit failed; closing the connections without it");
            return abort_on_shutdown(std::mem::take(&mut pending.0)).await;
        }
        Err(_) => {
            tracing::warn!("redis quit did not finish within the shutdown budget; closing the connections without it");
            return abort_on_shutdown(std::mem::take(&mut pending.0)).await;
        }
    }
    let mut errors = Vec::new();
    for task in &mut pending.0 {
        match timeout(remaining(), &mut *task).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => {
                errors.push(fred_error("redis connection task failed", &error));
            }
            Ok(Err(_)) => errors.push(redis_error("redis connection task panicked")),
            Err(_) => {
                tracing::warn!(
                    "redis connection did not close within the shutdown budget; aborting it"
                );
                task.abort();
                if let Err(error) = (&mut *task).await {
                    if error.is_panic() {
                        errors.push(redis_error("redis connection task panicked"));
                    }
                }
            }
        }
    }
    first_as_primary(errors)
}
