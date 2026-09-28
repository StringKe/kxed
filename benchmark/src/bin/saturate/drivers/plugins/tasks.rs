use super::yielded;
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::plugin::{
    Plugin, PluginError, PluginFuture, PluginManager, PluginResult, PluginStart, PluginTasks,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const NAME_LIMIT: usize = 256;
const MANAGED_LIMIT: &str = "managed task limit";
const NAME_REJECTED: &str = "managed task name exceeds 256 bytes";
const QUEUE_LIMIT: &str = "blocking executor reached its 1024 queued task limit";

/// 只把自己的 `PluginTasks` 发布出去，驱动从 app state 取用它施加负载。
struct Scope;

impl Plugin for Scope {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.provide(ctx.tasks()?)?;
            Ok(())
        })
    }
}

async fn scoped() -> Result<(PluginManager, Arc<PluginTasks>), String> {
    let mut manager = PluginManager::new();
    manager.register(Scope).map_err(|error| error.to_string())?;
    manager.boot().await.map_err(|error| error.to_string())?;
    let tasks = manager
        .app_state()
        .require::<PluginTasks>()
        .map_err(|error| error.to_string())?;
    Ok((manager, tasks))
}

fn spawn_outcome(result: PluginResult, rejections: &[&str]) -> Result<Outcome, String> {
    match result {
        Ok(()) => Ok(Outcome::Accepted),
        Err(error) => rejected(&error, rejections),
    }
}

fn rejected(error: &PluginError, rejections: &[&str]) -> Result<Outcome, String> {
    let message = error.to_string();
    if rejections.iter().any(|expected| message.contains(expected)) {
        Ok(Outcome::Rejected)
    } else {
        Err(format!("spawn: {message}"))
    }
}

/// 每个 managed task 睡 20ms 后结束，64 个生产者让在册 task 持续顶在 1024；每 4 次有 1 次用 257 字节名字。
pub(crate) async fn managed_tasks(window: Duration) -> Result<Report, String> {
    let (mut manager, tasks) = scoped().await?;
    let exact = "é".repeat(NAME_LIMIT / 2);
    let long = "x".repeat(NAME_LIMIT + 1);
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let tasks = tasks.clone();
        move || -> LoadFuture {
            let name = if turn.fetch_add(1, Ordering::Relaxed).is_multiple_of(4) {
                long.clone()
            } else {
                exact.clone()
            };
            let result = tasks.spawn(name, async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                Ok(())
            });
            Box::pin(yielded(spawn_outcome(
                result,
                &[MANAGED_LIMIT, NAME_REJECTED],
            )))
        }
    };
    let probe = {
        let tasks = tasks.clone();
        async move {
            let (done, ran) = tokio::sync::oneshot::channel();
            tasks
                .spawn("é".repeat(NAME_LIMIT / 2), async move {
                    let _ = done.send(());
                    Ok(())
                })
                .map_err(|error| error.to_string())?;
            ran.await
                .map_err(|_| "the recovered managed task never ran".to_string())
        }
    };
    let plan = Plan {
        concurrency: 64,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    let shutdown = manager.shutdown().await.map_err(|error| error.to_string());
    let report = report?;
    shutdown.map(|()| report)
}

/// 单个 plugin 的 1024 在册上限先于进程队列触发，所以负载在两个 plugin 间轮换，合计在册数足以压满 1024 深的共享队列。
pub(crate) async fn blocking_queue(window: Duration) -> Result<Report, String> {
    let (mut first_manager, first) = scoped().await?;
    let (mut second_manager, second) = scoped().await?;
    // 首次 spawn_blocking 才创建进程级 worker 线程，先预热，避免线程栈计入窗口内的内存增长。
    first
        .spawn_blocking("warm-up", || ())
        .map_err(|error| error.to_string())?
        .await
        .map_err(|error| error.to_string())?;
    let queue_rejections = Arc::new(AtomicU64::new(0));
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let (first, second, queue_rejections) =
            (first.clone(), second.clone(), queue_rejections.clone());
        move || -> LoadFuture {
            let tasks = if turn.fetch_add(1, Ordering::Relaxed).is_multiple_of(2) {
                first.clone()
            } else {
                second.clone()
            };
            let queue_rejections = queue_rejections.clone();
            Box::pin(async move {
                let spawned = tasks.spawn_blocking("held", || {
                    std::thread::sleep(Duration::from_millis(1));
                });
                let outcome = match spawned {
                    Ok(task) => task
                        .await
                        .map(|()| Outcome::Accepted)
                        .map_err(|error| format!("blocking task: {error}")),
                    Err(error) => {
                        if error.to_string().contains(QUEUE_LIMIT) {
                            queue_rejections.fetch_add(1, Ordering::Relaxed);
                        }
                        rejected(&error, &[QUEUE_LIMIT, MANAGED_LIMIT])
                    }
                };
                yielded(outcome).await
            })
        }
    };
    let probe = {
        let (second, queue_rejections) = (second.clone(), queue_rejections.clone());
        async move {
            if queue_rejections.load(Ordering::Relaxed) == 0 {
                return Err("the shared 1024-deep blocking queue never rejected work".into());
            }
            let task = second
                .spawn_blocking("after-drain", || 7)
                .map_err(|error| error.to_string())?;
            match task.await {
                Ok(7) => Ok(()),
                Ok(other) => Err(format!("recovered blocking task returned {other}")),
                Err(error) => Err(error.to_string()),
            }
        }
    };
    // 最坏只有 1 个 worker 时，排在 1024 深队列末尾的 1ms 任务约等 1.024s。
    let plan = Plan {
        concurrency: 2_560,
        p99_limit: Duration::from_millis(2_000),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    let first_shutdown = first_manager.shutdown().await;
    let second_shutdown = second_manager.shutdown().await;
    let report = report?;
    first_shutdown.map_err(|error| error.to_string())?;
    second_shutdown.map_err(|error| error.to_string())?;
    Ok(report)
}
