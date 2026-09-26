use crate::audit::check_entities;
use crate::health::{probe, HealthGate, HealthVerdict};
use crate::DatabaseConfig;
use kxed_core::audit::AuditConfig;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDependencies, PluginFuture, PluginReady, PluginResult,
    PluginShutdown, PluginStart,
};
use sea_orm::{Database, DatabaseConnection};
use std::sync::Arc;
use std::time::Instant;
use tokio::time::{sleep, timeout};

pub struct DatabaseCapability;

impl PluginCapability for DatabaseCapability {}

#[derive(Default)]
pub struct SeaOrmPlugin {
    connection: Option<Arc<DatabaseConnection>>,
}

impl SeaOrmPlugin {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for SeaOrmPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<DatabaseCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            check_entities(ctx.config::<AuditConfig>()?.actor_id_kind())?;
            let config = ctx.config::<DatabaseConfig>()?;
            let started = Instant::now();
            let startup_timeout = config.startup_timeout();
            let connection = timeout(startup_timeout, Database::connect(config.connect_options()))
                .await
                .map_err(|_| database_error("database startup timed out"))?
                .map_err(|_| database_error("database connection failed"))?;
            let connection = match ctx.provide(connection.clone()) {
                Ok(connection) => connection,
                Err(error) => {
                    close_connection(
                        &connection,
                        startup_timeout.saturating_sub(started.elapsed()),
                    )
                    .await?;
                    return Err(error);
                }
            };
            self.connection = Some(connection);
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<DatabaseConfig>()?;
            let connection = ctx.state::<DatabaseConnection>()?;
            probe(&connection, config.health_check_timeout()).await?;
            let health = ctx.health();
            let stop = ctx.stop_token();
            let interval = config.health_check_interval();
            let probe_timeout = config.health_check_timeout();
            let mut gate = HealthGate::new(config.health_failure_threshold);
            ctx.spawn("database-health", async move {
                loop {
                    // WHY: 先探测再等待，恢复不必先耗掉一个完整 health_check_interval
                    match gate.record(probe(&connection, probe_timeout).await.is_ok()) {
                        Some(HealthVerdict::Ready) => health.ready(),
                        Some(HealthVerdict::NotReady) => {
                            health.not_ready_soft("database health check failed");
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
            let Some(connection) = self.connection.take() else {
                return Ok(());
            };
            close_connection(&connection, ctx.remaining()).await
        })
    }
}

async fn close_connection(
    connection: &DatabaseConnection,
    duration: std::time::Duration,
) -> PluginResult {
    timeout(duration, connection.close_by_ref())
        .await
        .map_err(|_| database_error("database close timed out"))?
        .map_err(|_| database_error("database close failed"))
}

pub(crate) fn database_error(message: &'static str) -> kxed_core::plugin::PluginError {
    kxed_core::plugin::PluginError::message(message)
}
