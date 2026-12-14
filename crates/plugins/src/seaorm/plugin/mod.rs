mod lifecycle;

use crate::seaorm::connection::cause;
use crate::seaorm::connection::named::Named;
use crate::seaorm::connection::named_ops::NamedOps;
use crate::seaorm::pool::health::pool_counts;
use crate::seaorm::pool::memory::Keepalive;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, PluginStop};
use sea_orm::DatabaseConnection;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::timeout;

const CLOSE_FRACTION: f32 = 0.1;
const CLOSE_FLOOR: Duration = Duration::from_millis(250);
/// 停机关池最多等待 2s，避免挂起的归还检查或未归还连接拖满整个停机窗口。
const SHUTDOWN_CLOSE_CAP: Duration = Duration::from_secs(2);
/// 为排在 SeaOrmPlugin 之后的关停 hook（如 RedisPlugin）预留预算，避免关库吃光剩余期限。
const SHUTDOWN_TAIL_RESERVE: Duration = Duration::from_secs(1);

/// 计算停机关池的等待预算：覆盖在途归还检查（上限 2s+floor），并为后续插件保留收尾余量。
pub fn close_budget(ctx: &PluginStop, release: Duration) -> Duration {
    let remaining = ctx.remaining();
    let reserve = SHUTDOWN_TAIL_RESERVE.min(remaining / 4);
    let available = remaining.saturating_sub(reserve);
    ctx.slice(CLOSE_FRACTION, CLOSE_FLOOR)
        .max(release + CLOSE_FLOOR)
        .min(SHUTDOWN_CLOSE_CAP + CLOSE_FLOOR)
        .min(available)
}

/// SeaORM 数据库插件：管理主库与具名连接池、启动迁移、数据播种、健康探活及停机关池。
#[derive(Default)]
pub struct SeaOrmPlugin {
    pub(super) supplied: Option<DatabaseConnection>,
    pub(super) from_connection: bool,
    pub(super) connection: Option<Arc<DatabaseConnection>>,
    pub(super) probe: Option<DatabaseConnection>,
    pub(super) keepalive: Option<Keepalive>,
    pub(super) named: Named,
    pub(crate) named_ops: NamedOps,
    #[cfg(feature = "seaorm-migration")]
    pub(super) migration: Option<MigrationRegistration>,
    pub(crate) seeders: Vec<crate::seaorm::seed::Registered>,
}

#[cfg(feature = "seaorm-migration")]
#[derive(Clone)]
pub(super) struct MigrationRegistration {
    pub(super) lock: crate::seaorm::MigrationLock,
    pub(super) app: Option<crate::seaorm::migration::AppMigrationsFn>,
    pub(super) table_name: Option<fn() -> sea_orm::DynIden>,
    pub(super) include_plugins: bool,
}

#[cfg(feature = "seaorm-migration")]
impl MigrationRegistration {
    pub(super) fn resolve(
        &self,
        probe: &kxed_core::plugin::ProcessLocalProbe,
    ) -> crate::seaorm::migration::MigrationOps {
        let combined = crate::seaorm::migration::CombinedMigrator::from_probe(
            probe,
            self.app,
            self.table_name,
            self.include_plugins,
        );
        crate::seaorm::migration::MigrationOps::combined(combined)
    }
}

impl SeaOrmPlugin {
    /// 创建按 `database.*` 配置建池的数据库插件。
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记主连接启动迁移：自动聚合已注册官方插件声明的 [`crate::seaorm::PluginMigrations`]（按优先级排序去重）与应用 `M` 的迁移；
    /// 服务进程在发布 [`DatabaseConnection`] 前按 `lock` 串行执行，命令进程发布 [`crate::seaorm::SeaOrmMigrations`] 供 `migrate` 命令使用。
    #[cfg(feature = "seaorm-migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
    pub fn migrate<M: sea_orm_migration::MigratorTrait + 'static>(
        mut self,
        lock: crate::seaorm::MigrationLock,
    ) -> Self {
        let include_plugins = self
            .migration
            .as_ref()
            .is_none_or(|reg| reg.include_plugins);
        self.migration = Some(MigrationRegistration {
            lock,
            app: Some(M::migrations),
            table_name: Some(M::migration_table_name),
            include_plugins,
        });
        self
    }

    /// 仅按已注册插件声明自动执行迁移，无需应用手写空 `Migrator`。
    #[cfg(feature = "seaorm-migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
    pub fn with_auto_migrate(mut self, lock: crate::seaorm::MigrationLock) -> Self {
        self.migration = Some(MigrationRegistration {
            lock,
            app: None,
            table_name: None,
            include_plugins: true,
        });
        self
    }

    /// 禁用插件迁移自动聚合（逃生舱：仅执行 `migrate::<M>` 显式传入的迁移列表）。
    #[cfg(feature = "seaorm-migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
    pub fn without_plugin_migrations(mut self) -> Self {
        if let Some(reg) = &mut self.migration {
            reg.include_plugins = false;
        }
        self
    }

    /// 交由插件托管应用预先建立的连接池：`start` 跳过建连，并在 `ready` 阶段核验该池与 `database.url` 指向同一服务器上的同一数据库。
    pub fn from_connection(connection: DatabaseConnection) -> Self {
        Self {
            supplied: Some(connection),
            from_connection: true,
            ..Self::default()
        }
    }

    pub(super) fn provide_registered(
        &self,
        ctx: &PluginRun,
        connection: Arc<DatabaseConnection>,
        #[cfg(feature = "seaorm-migration")] resolved_ops: Option<(
            crate::seaorm::MigrationLock,
            crate::seaorm::migration::MigrationOps,
        )>,
    ) -> PluginResult<Arc<DatabaseConnection>> {
        #[cfg(feature = "seaorm-migration")]
        if let Some((lock, ops)) = resolved_ops {
            ctx.provide(crate::seaorm::SeaOrmMigrations::new(
                connection.clone(),
                lock,
                ops,
            ))?;
        }
        let seeders = crate::seaorm::Seeders::new(connection.clone(), self.seeders.clone());
        ctx.provide(seeders)?;
        Ok(connection)
    }

    /// 启动失败时关闭已建立的具名池与主池，关闭错误并入 `PluginError::Rollback`，保留 `primary` 作为主因。
    pub(super) async fn abandon(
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

pub(crate) async fn abandon_start(
    connection: &DatabaseConnection,
    duration: Duration,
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

/// 正常停机阶段的关池：超时说明仍有未归还连接或慢归还检查，记 WARN 并继续停机，避免正常重启报 ERROR 与退出码 1。
pub(crate) async fn close_connection_for_shutdown(
    connection: &DatabaseConnection,
    pool: &'static str,
    duration: Duration,
) -> PluginResult {
    match timeout(duration, connection.close_by_ref()).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => {
            cause::warn("database close failed", &error);
            Err(database_error("database close failed"))
        }
        Err(_) => {
            let (size, idle, _) = pool_counts(connection).unwrap_or_default();
            let in_use = size.saturating_sub(idle);
            tracing::warn!(
                reason = "timeout",
                pool,
                in_use,
                "database close timed out; continuing shutdown"
            );
            Ok(())
        }
    }
}

pub(crate) async fn close_connection(
    connection: &DatabaseConnection,
    pool: &'static str,
    duration: Duration,
) -> PluginResult {
    timeout(duration, connection.close_by_ref())
        .await
        .map_err(|_| {
            let (size, idle, _) = pool_counts(connection).unwrap_or_default();
            let in_use = size.saturating_sub(idle);
            tracing::warn!(reason = "timeout", pool, in_use, "database close timed out");
            database_error("database close timed out")
        })?
        .map_err(|error| {
            cause::warn("database close failed", &error);
            database_error("database close failed")
        })
}

pub(crate) fn database_error(message: impl Into<String>) -> PluginError {
    PluginError::message(message)
}
