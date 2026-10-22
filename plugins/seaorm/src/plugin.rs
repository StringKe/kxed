use crate::audit::check_entities;
use crate::dialect::dialect;
use crate::health::probe;
use crate::identity::require_same_database;
use crate::memory::{self, Keepalive};
use crate::named::Named;
use crate::{DatabaseCapability, DatabaseConfig};
use kxed_core::audit::AuditConfig;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    HealthGate, HealthVerdict, Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use kxed_core::ExposeSecret as _;
use sea_orm::{Database, DatabaseConnection};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::{sleep, timeout};

const CLOSE_FRACTION: f32 = 0.1;
const CLOSE_FLOOR: Duration = Duration::from_millis(250);

/// 关池要等在途的归还检查让出名额，它们最迟在 `release` 后被硬关闭；泄漏的连接只让关池等到这个上界，
/// 剩余期限留给其后 plugin 的 shutdown。
pub fn close_budget(ctx: &PluginStop, release: Duration) -> Duration {
    ctx.slice(CLOSE_FRACTION, CLOSE_FLOOR)
        .max(release + CLOSE_FLOOR)
        .min(ctx.remaining())
}

#[derive(Default)]
pub struct SeaOrmPlugin {
    supplied: Option<DatabaseConnection>,
    from_connection: bool,
    connection: Option<Arc<DatabaseConnection>>,
    probe: Option<DatabaseConnection>,
    keepalive: Option<Keepalive>,
    named: Named,
    #[cfg(feature = "migration")]
    migration: Option<(crate::MigrationLock, crate::migration::MigrationOps)>,
    pub(crate) seeders: Vec<crate::seed::Registered>,
}

impl SeaOrmPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 服务进程在发布 `DatabaseConnection` 之前按 `lock` 串行执行 `M` 的待执行迁移，迁移失败即启动失败；
    /// 命令进程不自动迁移，应用自己的启动档命令要用到新表时先运行 `migrate up`，或先启动一次服务。
    /// 两种进程都发布 [`crate::SeaOrmMigrations`]；接在 [`Self::from_connection`] 之后同样生效。
    #[cfg(feature = "migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "migration")))]
    pub fn migrate<M: sea_orm_migration::MigratorTrait + 'static>(
        mut self,
        lock: crate::MigrationLock,
    ) -> Self {
        self.migration = Some((lock, crate::migration::MigrationOps::of::<M>()));
        self
    }

    /// service 要拿着连接才能构造、所以在注册 plugin 之前连库时，把应用已经建好的池交给它：`start` 不再连库，
    /// 其余 lifecycle（方言检测、提供 state、复查池探测与 `require_writable`、停机关池）与 `new()` 相同。
    /// 探测连接与 SQLite 内存库判定按 `database.url` 执行，所以池必须连着同一台服务器上的同一个库：ready 时比对两边的服务器与库名（SQLite 为主库文件），不一致以配置错误启动失败。
    pub fn from_connection(connection: DatabaseConnection) -> Self {
        Self {
            supplied: Some(connection),
            from_connection: true,
            ..Self::default()
        }
    }

    /// 迁移与 seeder 都拿着已发布的连接：服务进程与命令进程都发布，命令据此执行。
    fn provide_registered(
        &self,
        ctx: &PluginRun,
        connection: Arc<DatabaseConnection>,
    ) -> PluginResult<Arc<DatabaseConnection>> {
        #[cfg(feature = "migration")]
        if let Some((lock, ops)) = self.migration.clone() {
            ctx.provide(crate::SeaOrmMigrations::new(connection.clone(), lock, ops))?;
        }
        let seeders = crate::Seeders::new(connection.clone(), self.seeders.clone());
        ctx.provide(seeders)?;
        Ok(connection)
    }

    /// start 失败时关掉已建的具名池与主池，关闭失败并入 `PluginError::Rollback`，`primary` 保留启动失败本身。
    async fn abandon(
        &mut self,
        connection: &DatabaseConnection,
        budget: Duration,
        primary: PluginError,
    ) -> PluginError {
        self.keepalive = None;
        self.connection = None;
        let deadline = Instant::now() + budget;
        let left = || deadline.saturating_duration_since(Instant::now());
        let primary = match self.named.close(left).await {
            Ok(()) => primary,
            Err(error) => PluginError::Rollback {
                primary: Box::new(primary),
                errors: vec![error],
            },
        };
        abandon_start(connection, left(), primary).await
    }
}

impl Plugin for SeaOrmPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<DatabaseCapability>();
    }

    /// 预检对没有任何取值的 section 不做校验，`database.url` 整段漏配要在这里读一次才与 start 同结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<DatabaseConfig>()?;
        check_entities(probe.config::<AuditConfig>()?.actor_id_kind())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<DatabaseConfig>()?;
        let started = Instant::now();
        let startup_timeout = config.startup_timeout;
        // 超时失败时 startup 预算已经用完，关闭新 pool 至少还有一次归还检查的期限。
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
                crate::relative::refuse_missing_relative_file(url.expose_secret(), &working_dir)?;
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
                    crate::cause::warn("database connection failed", &error);
                    database_error("database connection failed")
                })?,
        };
        // 先登记：start 在后面任一 await 处被取消时，回滚调用的 shutdown 仍能关闭这个连接池。
        self.connection = Some(Arc::new(connection.clone()));
        let process_local = config.is_process_local();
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
                        crate::cause::warn("database dialect detection failed", &error);
                        database_error("database dialect detection failed")
                    }
                    _ => {
                        tracing::warn!(reason = "timeout", "database startup timed out");
                        database_error("database startup timed out")
                    }
                };
                return Err(self.abandon(&connection, rollback(), error).await);
            }
        };
        #[cfg(feature = "migration")]
        if let Some((lock, ops)) = self.migration.clone() {
            if !CommandProcess::is_active(&ctx.app_state()) {
                if let Err(error) = (ops.up)(&connection, lock, None).await {
                    crate::cause::warn("database migration failed", &error);
                    let error = PluginError::message(format!("database migration failed: {error}"));
                    return Err(self.abandon(&connection, rollback(), error).await);
                }
            }
        }
        if let Err(error) = self.named.open(&config, started + startup_timeout).await {
            return Err(self.abandon(&connection, rollback(), error).await);
        }
        let provided = ctx
            .provide(DatabaseCapability {
                dialect: detected,
                process_local,
            })
            .and_then(|_| ctx.provide(self.named.state()))
            .and_then(|_| crate::replica::install(&ctx, &config))
            .and_then(|_| ctx.provide(connection.clone()))
            .and_then(|connection| self.provide_registered(&ctx, connection));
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
                crate::cause::warn("database probe pool setup failed", &error);
                database_error("database probe pool setup failed")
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
        let mut gate = HealthGate::new(config.health_check_failure_threshold);
        ctx.spawn("database-health", async move {
            loop {
                // WHY: 先探测再等待，恢复不必先耗掉一个完整 health_check_interval
                let result = tokio::select! {
                    _ = stop.cancelled() => return Ok(()),
                    result = probe(&connection, &fallback, probe_timeout, writable) => result,
                };
                let was_degraded = gate.is_degraded();
                match (gate.record(result.is_ok()), result) {
                    (Some(HealthVerdict::Ready), _) => {
                        tracing::info!("database health check recovered");
                        health.ready();
                    }
                    (Some(HealthVerdict::NotReady), Err(error)) => {
                        error.log("database health check failed; readiness degraded");
                        health.not_ready_soft("database health check failed");
                    }
                    (None, Err(error)) if was_degraded => {
                        error.log_debug("database health check still failing");
                    }
                    (None, Err(error)) => error.log("database health check failed"),
                    _ => {}
                }
                tokio::select! {
                    _ = stop.cancelled() => return Ok(()),
                    _ = named.probe(probe_timeout) => {}
                }
                tokio::select! {
                    _ = stop.cancelled() => return Ok(()),
                    _ = sleep(interval) => {}
                }
            }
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
        let named = self.named.close(left).await;
        let probe = match self.probe.take() {
            Some(probe) => close_connection(&probe, "probe", left()).await,
            None => Ok(()),
        };
        let Some(connection) = self.connection.take() else {
            return probe.and(named);
        };
        let closed = close_connection(&connection, "business", left()).await;
        self.keepalive = None;
        closed.and(probe).and(named)
    }
}

pub(crate) async fn abandon_start(
    connection: &DatabaseConnection,
    duration: std::time::Duration,
    primary: PluginError,
) -> PluginError {
    match close_connection(connection, "business", duration).await {
        Ok(()) => primary,
        Err(error) => PluginError::Rollback {
            primary: Box::new(primary),
            errors: vec![error],
        },
    }
}

pub(crate) async fn close_connection(
    connection: &DatabaseConnection,
    pool: &'static str,
    duration: std::time::Duration,
) -> PluginResult {
    timeout(duration, connection.close_by_ref())
        .await
        .map_err(|_| {
            // 关闭要等借出的连接还回来；借出数说明是谁还占着池。
            let (size, idle, _) = crate::health::pool_counts(connection).unwrap_or_default();
            let in_use = size.saturating_sub(idle);
            tracing::warn!(reason = "timeout", pool, in_use, "database close timed out");
            database_error("database close timed out")
        })?
        .map_err(|error| {
            crate::cause::warn("database close failed", &error);
            database_error("database close failed")
        })
}

pub(crate) fn database_error(message: &'static str) -> kxed_core::plugin::PluginError {
    kxed_core::plugin::PluginError::message(message)
}
