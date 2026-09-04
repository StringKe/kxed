use crate::config::redis_error;
use crate::health::{probe, HealthGate, HealthVerdict};
use crate::RedisConfig;
use fred::clients::Pool;
use fred::prelude::ClientLike;
use fred::types::ConnectHandle;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDependencies, PluginError, PluginFuture, PluginReady,
    PluginResult, PluginShutdown, PluginStart,
};
use std::sync::Arc;
use std::time::Instant;
use tokio::time::{sleep, timeout};

pub struct RedisCapability;

impl PluginCapability for RedisCapability {}

#[derive(Default)]
pub struct RedisPlugin {
    pool: Option<Arc<Pool>>,
    // WHY: Pool::connect() 只返回聚合 task，abort 它等于 detach 每个 client 自己的 router task
    connection_tasks: Vec<ConnectHandle>,
}

impl RedisPlugin {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for RedisPlugin {
    fn drop(&mut self) {
        for task in self.connection_tasks.drain(..) {
            task.abort();
        }
    }
}

impl Plugin for RedisPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<RedisCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<RedisConfig>()?;
            let started = Instant::now();
            let startup_timeout = config.startup_timeout();
            let pool = config.build_pool()?;
            let connection_tasks = pool.connect_pool();
            match timeout(startup_timeout, pool.wait_for_connect()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => {
                    let remaining = startup_timeout.saturating_sub(started.elapsed());
                    return Err(startup_failure(
                        &pool,
                        connection_tasks,
                        remaining,
                        redis_error("redis connection failed"),
                    )
                    .await);
                }
                Err(_) => {
                    let remaining = startup_timeout.saturating_sub(started.elapsed());
                    return Err(startup_failure(
                        &pool,
                        connection_tasks,
                        remaining,
                        redis_error("redis startup timed out"),
                    )
                    .await);
                }
            }
            let pool = match ctx.provide(pool.clone()) {
                Ok(state) => state,
                Err(error) => {
                    let remaining = startup_timeout.saturating_sub(started.elapsed());
                    close_pool(&pool, connection_tasks, remaining).await?;
                    return Err(error);
                }
            };
            self.pool = Some(pool);
            self.connection_tasks = connection_tasks;
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<RedisConfig>()?;
            let pool = ctx.state::<Pool>()?;
            probe(&pool, config.health_check_timeout()).await?;
            let health = ctx.health();
            let stop = ctx.stop_token();
            let interval = config.health_check_interval();
            let probe_timeout = config.health_check_timeout();
            let mut gate = HealthGate::new(config.health_failure_threshold);
            ctx.spawn("redis-health", async move {
                loop {
                    // WHY: 先探测再等待，恢复不必先耗掉一个完整 health_check_interval
                    match gate.record(probe(&pool, probe_timeout).await.is_ok()) {
                        Some(HealthVerdict::Ready) => health.ready(),
                        Some(HealthVerdict::NotReady) => {
                            health.not_ready_soft("redis health check failed");
                        }
                        None => {}
                    }
                    tokio::select! {
                        _ = stop.cancelled() => return Ok(()),
                        _ = sleep(interval) => {}
                    }
                }
            })
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            let pool = self.pool.take();
            let tasks = std::mem::take(&mut self.connection_tasks);
            match pool {
                Some(pool) => close_pool(&pool, tasks, ctx.remaining()).await,
                None => Ok(()),
            }
        })
    }
}

async fn startup_failure(
    pool: &Pool,
    tasks: Vec<ConnectHandle>,
    duration: std::time::Duration,
    primary: PluginError,
) -> PluginError {
    match close_pool(pool, tasks, duration).await {
        Ok(()) => primary,
        Err(cleanup) => PluginError::Rollback {
            primary: Box::new(primary),
            errors: vec![cleanup],
        },
    }
}

async fn close_pool(
    pool: &Pool,
    tasks: Vec<ConnectHandle>,
    duration: std::time::Duration,
) -> PluginResult {
    let started = Instant::now();
    let remaining = || duration.saturating_sub(started.elapsed());
    match timeout(remaining(), pool.quit()).await {
        Ok(Ok(())) => {}
        Ok(Err(_)) => {
            abort_tasks(tasks).await;
            return Err(redis_error("redis shutdown failed"));
        }
        Err(_) => {
            abort_tasks(tasks).await;
            return Err(redis_error("redis shutdown timed out"));
        }
    }
    let mut outcome = Ok(());
    for mut task in tasks {
        match timeout(remaining(), &mut task).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(_))) | Ok(Err(_)) => {
                outcome = outcome.and(Err(redis_error("redis connection task failed")));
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

async fn abort_tasks(tasks: Vec<ConnectHandle>) {
    for task in tasks {
        task.abort();
        let _ = task.await;
    }
}

#[cfg(test)]
mod drop_tests {
    use super::RedisPlugin;
    use fred::types::ConnectHandle;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    struct DropSignal(Arc<AtomicBool>);

    impl Drop for DropSignal {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    async fn pending_task(dropped: &Arc<AtomicBool>) -> ConnectHandle {
        let signal = DropSignal(dropped.clone());
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _signal = signal;
            let _ = started_tx.send(());
            std::future::pending::<Result<(), fred::error::Error>>().await
        });
        started_rx.await.unwrap();
        task
    }

    #[tokio::test]
    async fn emergency_drop_aborts_every_client_connection_task() {
        let first = Arc::new(AtomicBool::new(false));
        let second = Arc::new(AtomicBool::new(false));
        let tasks = vec![pending_task(&first).await, pending_task(&second).await];
        drop(RedisPlugin {
            pool: None,
            connection_tasks: tasks,
        });

        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            while !(first.load(Ordering::Acquire) && second.load(Ordering::Acquire)) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
}
