use crate::config::redis_error;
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
    connection_task: Option<ConnectHandle>,
}

impl RedisPlugin {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for RedisPlugin {
    fn drop(&mut self) {
        if let Some(task) = self.connection_task.take() {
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
            let connection_task = pool.connect();
            match timeout(startup_timeout, pool.wait_for_connect()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => {
                    let remaining = startup_timeout.saturating_sub(started.elapsed());
                    return Err(startup_failure(
                        &pool,
                        connection_task,
                        remaining,
                        redis_error("redis connection failed"),
                    )
                    .await);
                }
                Err(_) => {
                    let remaining = startup_timeout.saturating_sub(started.elapsed());
                    return Err(startup_failure(
                        &pool,
                        connection_task,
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
                    close_pool(&pool, Some(connection_task), remaining).await?;
                    return Err(error);
                }
            };
            self.pool = Some(pool);
            self.connection_task = Some(connection_task);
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
            ctx.spawn("redis-health", async move {
                loop {
                    tokio::select! {
                        _ = stop.cancelled() => return Ok(()),
                        _ = sleep(interval) => {}
                    }
                    if probe(&pool, probe_timeout).await.is_ok() {
                        health.ready();
                    } else {
                        health.not_ready("redis health check failed");
                    }
                }
            })
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            let pool = self.pool.take();
            let task = self.connection_task.take();
            match pool {
                Some(pool) => close_pool(&pool, task, ctx.remaining()).await,
                None => Ok(()),
            }
        })
    }
}

async fn startup_failure(
    pool: &Pool,
    task: ConnectHandle,
    duration: std::time::Duration,
    primary: PluginError,
) -> PluginError {
    match close_pool(pool, Some(task), duration).await {
        Ok(()) => primary,
        Err(cleanup) => PluginError::Rollback {
            primary: Box::new(primary),
            errors: vec![cleanup],
        },
    }
}

async fn probe(pool: &Pool, duration: std::time::Duration) -> PluginResult {
    let pong = timeout(duration, pool.ping::<String>(None))
        .await
        .map_err(|_| redis_error("redis health check timed out"))?
        .map_err(|_| redis_error("redis health check failed"))?;
    if pong == "PONG" {
        Ok(())
    } else {
        Err(redis_error(
            "redis health check returned an invalid response",
        ))
    }
}

async fn close_pool(
    pool: &Pool,
    mut task: Option<ConnectHandle>,
    duration: std::time::Duration,
) -> PluginResult {
    let started = Instant::now();
    let remaining = || duration.saturating_sub(started.elapsed());
    match timeout(remaining(), pool.quit()).await {
        Ok(Ok(())) => {}
        Ok(Err(_)) => {
            abort_task(task.take()).await;
            return Err(redis_error("redis shutdown failed"));
        }
        Err(_) => {
            abort_task(task.take()).await;
            return Err(redis_error("redis shutdown timed out"));
        }
    }
    let Some(mut task) = task else {
        return Ok(());
    };
    match timeout(remaining(), &mut task).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(_))) | Ok(Err(_)) => Err(redis_error("redis connection task failed")),
        Err(_) => {
            task.abort();
            let _ = task.await;
            Err(redis_error("redis shutdown timed out"))
        }
    }
}

async fn abort_task(task: Option<ConnectHandle>) {
    if let Some(task) = task {
        task.abort();
        let _ = task.await;
    }
}

#[cfg(test)]
mod drop_tests {
    use super::RedisPlugin;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    struct DropSignal(Arc<AtomicBool>);

    impl Drop for DropSignal {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    #[tokio::test]
    async fn emergency_drop_aborts_the_connection_owner() {
        let dropped = Arc::new(AtomicBool::new(false));
        let signal = DropSignal(dropped.clone());
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _signal = signal;
            let _ = started_tx.send(());
            std::future::pending::<Result<(), fred::error::Error>>().await
        });
        started_rx.await.unwrap();
        drop(RedisPlugin {
            pool: None,
            connection_task: Some(task),
        });

        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            while !dropped.load(Ordering::Acquire) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
}
