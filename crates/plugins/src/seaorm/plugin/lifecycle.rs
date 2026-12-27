use super::{SeaOrmPlugin, close_budget, close_connection_for_shutdown, database_error};
use crate::seaorm::audit::check_entities;
use crate::seaorm::connection::{cause, dialect::dialect, replica};
use crate::seaorm::pool::{
    health::{ProbeError, probe},
    identity::require_same_database,
    memory, relative,
};
use crate::seaorm::{DatabaseCapability, DatabaseConfig};
use kxed_core::ExposeSecret as _;
use kxed_core::audit::AuditConfig;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    HealthGate, HealthVerdict, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginHealth,
    PluginResult, PluginRun, PluginStop, PluginStopToken, ProcessLocalProbe,
};
use sea_orm::{Database, DatabaseConnection};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::{sleep, timeout};

impl Plugin for SeaOrmPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<DatabaseCapability>();
        if let Some(connection) = &self.supplied {
            dependencies.publish(memory::SuppliedDatabaseProcessLocal(
                memory::is_connection_process_local(connection),
            ));
        }
    }

    /// 预检对无配置值的段跳过默认校验，显式读取一次以确保漏配 `database.url` 与启动阶段同结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<DatabaseConfig>()?;
        check_entities(probe.config::<AuditConfig>()?.actor_id_kind())
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::seaorm::trace::SeaOrmTraceContributor))
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<DatabaseConfig>()?;
        self.named_ops.validate(&config)?;
        let started = Instant::now();
        let startup_timeout = config.startup_timeout;
        // 启动超时后回滚关闭连接池仍保留至少一次归还检查期限。
        let rollback = || {
            startup_timeout
                .saturating_sub(started.elapsed())
                .max(config.release_ping_timeout())
        };
        if CommandProcess::is_active(&ctx.app_state()) {
            let working_dir = std::env::current_dir()
                .map_err(|error| PluginError::context("working directory", error))?;
            let named = config.connections.values().map(|named| &named.url);
            let supplied = self.supplied.is_some();
            for url in (!supplied).then_some(&config.url).into_iter().chain(named) {
                relative::refuse_missing_relative_file(url.expose_secret(), &working_dir)?;
            }
        }
        let connection = match self.supplied.take() {
            Some(connection) => connection,
            None => timeout(startup_timeout, config.connect())
                .await
                .map_err(|_| {
                    tracing::warn!(reason = "timeout", "database startup timed out");
                    database_error("database startup timed out")
                })?
                .map_err(|error| {
                    cause::warn("database connection failed", &error);
                    database_error(format!(
                        "database connection failed: {}",
                        cause::summary(&error)
                    ))
                })?,
        };
        // 先登记连接句柄，后续任一 await 取消触发 shutdown 回滚时可正常关池。
        self.connection = Some(Arc::new(connection.clone()));
        let process_local =
            memory::is_connection_process_local(&connection) || config.is_process_local();
        if process_local {
            let remaining = startup_timeout.saturating_sub(started.elapsed());
            match memory::hold(&connection, remaining).await {
                Ok(keepalive) => self.keepalive = Some(keepalive),
                Err(error) => return Err(self.abandon(&connection, rollback(), error).await),
            }
        }
        let remaining = startup_timeout.saturating_sub(started.elapsed());
        let detected = match timeout(remaining, dialect(&connection)).await {
            Ok(Ok(dialect)) => dialect,
            failed => {
                let error = match failed {
                    Ok(Err(error)) => {
                        cause::warn("database dialect detection failed", &error);
                        database_error(format!(
                            "database dialect detection failed: {}",
                            cause::summary(&error)
                        ))
                    }
                    _ => {
                        tracing::warn!(reason = "timeout", "database startup timed out");
                        database_error("database startup timed out")
                    }
                };
                return Err(self.abandon(&connection, rollback(), error).await);
            }
        };
        #[cfg(feature = "seaorm-mysql")]
        crate::seaorm::pool::dialect::record_sql_dialect(&connection, detected);
        #[cfg(feature = "seaorm-migration")]
        let resolved_migration = match &self.migration {
            Some(reg) => match ctx.process_local_probe() {
                Ok(probe) => Some((reg.lock.clone(), reg.resolve(&probe))),
                Err(error) => return Err(self.abandon(&connection, rollback(), error).await),
            },
            None => None,
        };
        #[cfg(feature = "seaorm-migration")]
        let run_startup_migration = should_run_startup_migration(
            &ctx,
            config.auto_migrate,
            resolved_migration.is_some() || self.named_ops.has_migrations(),
        );
        #[cfg(feature = "seaorm-migration")]
        if run_startup_migration
            && let Some((lock, ops)) = resolved_migration.clone()
            && let Err(error) = crate::seaorm::migration::within_startup_auto_migrate(ops.run_up(
                &connection,
                lock,
                None,
            ))
            .await
        {
            cause::warn_migration("database migration failed", None, Some("up"), &error);
            let error = PluginError::message(format!("database migration failed: {error}"));
            return Err(self.abandon(&connection, rollback(), error).await);
        }
        if let Err(error) = self.named.open(&config, started + startup_timeout).await {
            return Err(self.abandon(&connection, rollback(), error).await);
        }
        #[cfg(feature = "seaorm-migration")]
        if run_startup_migration
            && let Err(error) = crate::seaorm::migration::within_startup_auto_migrate(
                self.named_ops.migrate(&self.named),
            )
            .await
        {
            return Err(self.abandon(&connection, rollback(), error).await);
        }
        let provided = ctx
            .provide(DatabaseCapability {
                dialect: detected,
                process_local,
            })
            .and_then(|_| ctx.provide(self.named.state()))
            .and_then(|_| self.named_ops.provide(&ctx, &self.named))
            .and_then(|_| replica::install(&ctx, &config))
            .and_then(|_| ctx.provide(connection.clone()))
            .and_then(|connection| {
                self.provide_registered(
                    &ctx,
                    connection,
                    #[cfg(feature = "seaorm-migration")]
                    resolved_migration,
                )
            });
        let connection = match provided {
            Ok(connection) => connection,
            Err(error) => return Err(self.abandon(&connection, rollback(), error).await),
        };
        self.connection = Some(connection);
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<DatabaseConfig>()?;
        let connection = ctx.require_state::<DatabaseConnection>()?;
        let fallback = Database::connect(config.probe_connect_options())
            .await
            .map_err(|error| {
                cause::warn("database probe pool setup failed", &error);
                database_error(format!(
                    "database probe pool setup failed: {}",
                    cause::summary(&error)
                ))
            })?;
        self.probe = Some(fallback.clone());
        let limit = config.health_check_timeout;
        require_same_database(&connection, &fallback, self.from_connection, limit).await?;
        let writable = config.require_writable;
        if let Err(error) = probe(
            &connection,
            &fallback,
            config.health_check_timeout,
            writable,
        )
        .await
        {
            error.log("database health check failed before ready");
            return Err(error.into());
        }
        self.named.ready(limit).await?;
        let mut named = self.named.watch();
        let health = ctx.health();
        let stop = ctx.stop_token();
        let interval = config.health_check_interval;
        let probe_timeout = config.health_check_timeout;
        let threshold = config.health_check_failure_threshold;
        if !named.is_empty() {
            let named_stop = stop.clone();
            ctx.spawn("database-named-health", async move {
                loop {
                    tokio::select! {
                        _ = named_stop.cancelled() => return Ok(()),
                        _ = named.probe(probe_timeout) => {}
                    }
                    tokio::select! {
                        _ = named_stop.cancelled() => return Ok(()),
                        _ = sleep(interval) => {}
                    }
                }
            })?;
        }
        ctx.spawn("database-health", async move {
            run_primary_health_loop(health, stop, interval, threshold, || {
                let connection = connection.clone();
                let fallback = fallback.clone();
                async move { probe(&connection, &fallback, probe_timeout, writable).await }
            })
            .await
        })
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        if let Some(supplied) = self.supplied.take() {
            self.connection = Some(Arc::new(supplied));
        }
        if self.probe.is_none() && self.connection.is_none() {
            return Ok(());
        }
        let release = ctx.config::<DatabaseConfig>()?.release_ping_timeout();
        let deadline = Instant::now() + close_budget(&ctx, release);
        let left = || deadline.saturating_duration_since(Instant::now());
        let probe = self.probe.take();
        let connection = self.connection.take();
        let (named, probe, closed) = tokio::join!(
            self.named.close_for_shutdown(left),
            async {
                match probe {
                    Some(probe) => close_connection_for_shutdown(&probe, "probe", left()).await,
                    None => Ok(()),
                }
            },
            async {
                match connection {
                    Some(connection) => {
                        close_connection_for_shutdown(&connection, "business", left()).await
                    }
                    None => Ok(()),
                }
            },
        );
        self.keepalive = None;
        closed.and(probe).and(named)
    }
}

#[cfg(feature = "seaorm-migration")]
fn should_run_startup_migration(
    ctx: &PluginRun,
    mode: crate::seaorm::AutoMigrateMode,
    has_migrations: bool,
) -> bool {
    if CommandProcess::is_active(&ctx.app_state()) {
        return false;
    }
    let role = ctx.process_role();
    if mode.should_migrate_on_startup(role) {
        return true;
    }
    if has_migrations {
        tracing::info!(
            auto_migrate = mode.as_str(),
            role = role.as_str(),
            "skipping startup database auto-migration according to database.auto_migrate policy"
        );
    }
    false
}

pub(super) async fn run_primary_health_loop<T, F, Fut>(
    health: PluginHealth,
    stop: PluginStopToken,
    interval: Duration,
    threshold: u32,
    mut probe_once: F,
) -> PluginResult
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, ProbeError>>,
{
    let mut gate = HealthGate::new(threshold);
    loop {
        let result = tokio::select! {
            _ = stop.cancelled() => return Ok(()),
            result = probe_once() => result,
        };
        let was_degraded = gate.is_degraded();
        match (gate.record(result.is_ok()), result) {
            (Some(HealthVerdict::Ready), _) => {
                tracing::info!("database health check recovered");
                health.ready();
            }
            (Some(HealthVerdict::NotReady), Err(error)) => {
                error.log("database health check failed; readiness degraded");
                health.not_ready_soft(error.summary());
            }
            (None, Err(error)) if was_degraded => {
                error.log_debug("database health check still failing");
            }
            (None, Err(error)) => error.log("database health check failed"),
            _ => {}
        }
        tokio::select! {
            _ = stop.cancelled() => return Ok(()),
            _ = sleep(interval) => {}
        }
    }
}

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod lifecycle_tests;
