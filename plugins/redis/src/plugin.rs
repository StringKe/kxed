use crate::config::{fred_error, redis_error};
use crate::connections::{abort_and_join, close_pool, ConnectionTasks};
use crate::health::{probe, HealthGate, HealthWatch};
use crate::RedisConfig;
use fred::clients::Pool;
use fred::prelude::ClientLike;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDependencies, PluginError, PluginFuture, PluginReady,
    PluginShutdown, PluginStart,
};
use std::sync::Arc;
use tokio::time::timeout;

pub struct RedisCapability;

impl PluginCapability for RedisCapability {}

#[derive(Default)]
pub struct RedisPlugin {
    pool: Option<Arc<Pool>>,
    // WHY: Pool::connect() 只返回聚合 task，abort 它等于 detach 每个 client 自己的 router task
    connections: ConnectionTasks,
}

impl RedisPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    async fn abandon_start(&mut self, primary: PluginError) -> PluginError {
        let errors = abort_and_join(self.connections.take()).await;
        if errors.is_empty() {
            primary
        } else {
            PluginError::Rollback {
                primary: Box::new(primary),
                errors,
            }
        }
    }
}

impl Drop for RedisPlugin {
    fn drop(&mut self) {
        for task in self.connections.take() {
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
            let pool = config.build_pool()?;
            // WHY: handle 立即交给 self，start 在等待连接时被取消也会由 shutdown 或 Drop 收回
            self.connections.hold(pool.connect_pool());
            let connected = match timeout(config.startup_timeout(), pool.wait_for_connect()).await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => Err(fred_error("redis connection failed", &error)),
                Err(_) => Err(redis_error("redis startup timed out")),
            };
            if let Err(primary) = connected {
                return Err(self.abandon_start(primary).await);
            }
            match ctx.provide(pool) {
                Ok(pool) => {
                    self.pool = Some(pool);
                    Ok(())
                }
                Err(primary) => Err(self.abandon_start(primary).await),
            }
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<RedisConfig>()?;
            let pool = ctx.state::<Pool>()?;
            probe(&pool, config.health_check_timeout()).await?;
            let watch = HealthWatch {
                pool,
                connections: self.connections.clone(),
                health: ctx.health(),
                stop: ctx.stop_token(),
                interval: config.health_check_interval(),
                probe_timeout: config.health_check_timeout(),
                gate: HealthGate::new(config.health_failure_threshold),
            };
            ctx.spawn("redis-health", watch.run())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            let tasks = self.connections.take();
            match self.pool.take() {
                Some(pool) => close_pool(&pool, tasks, ctx.remaining()).await,
                None => abort_and_join(tasks)
                    .await
                    .into_iter()
                    .next()
                    .map_or(Ok(()), Err),
            }
        })
    }
}

#[cfg(test)]
mod drop_tests {
    use super::RedisPlugin;
    use crate::connections::ConnectionTasks;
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
        let connections = ConnectionTasks::default();
        connections.hold(vec![
            pending_task(&first).await,
            pending_task(&second).await,
        ]);
        drop(RedisPlugin {
            pool: None,
            connections,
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
