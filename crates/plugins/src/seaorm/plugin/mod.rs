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

/// 计算停机关池的等待预算：覆盖在途归还检查的硬关闭期限 `release`，将其余停机期限留给后续插件。
pub fn close_budget(ctx: &PluginStop, release: Duration) -> Duration {
    ctx.slice(CLOSE_FRACTION, CLOSE_FLOOR)
        .max(release + CLOSE_FLOOR)
        .min(ctx.remaining())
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
    pub(super) migration: Option<(
        crate::seaorm::MigrationLock,
        crate::seaorm::migration::MigrationOps,
    )>,
    pub(crate) seeders: Vec<crate::seaorm::seed::Registered>,
}

impl SeaOrmPlugin {
    /// 创建按 `database.*` 配置建池的数据库插件。
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记主连接启动迁移：服务进程在发布 [`DatabaseConnection`] 前按 `lock` 串行执行 `M` 的待执行迁移，命令进程仅发布 [`crate::seaorm::SeaOrmMigrations`] 供 `migrate` 命令使用。
    #[cfg(feature = "seaorm-migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
    pub fn migrate<M: sea_orm_migration::MigratorTrait + 'static>(
        mut self,
        lock: crate::seaorm::MigrationLock,
    ) -> Self {
        self.migration = Some((lock, crate::seaorm::migration::MigrationOps::of::<M>()));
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
    ) -> PluginResult<Arc<DatabaseConnection>> {
        #[cfg(feature = "seaorm-migration")]
        if let Some((lock, ops)) = self.migration.clone() {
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
