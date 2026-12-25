//! 具名连接的迁移与 Seeder：`SeaOrmPlugin::migrate_of`、`seed_of` 登记，随具名池一起发布，命令用 `--connection <name>` 选中。

#[cfg(feature = "seaorm-migration")]
use super::cause;
use super::named::{Named, NamedConnections};
use crate::seaorm::seed::{Registered, Seeder, Seeders};
use crate::seaorm::{DATABASE_CONNECTION_MISSING, DatabaseConfig, SeaOrmPlugin};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::collections::BTreeMap;
use std::sync::Arc;

#[cfg(feature = "seaorm-migration")]
use crate::seaorm::migration::MigrationOps;
#[cfg(feature = "seaorm-migration")]
use crate::seaorm::{MigrationLock, SeaOrmMigrations};

/// 每个具名连接登记的迁移，`start` 时发布，服务进程与命令进程都有；`migrate` 命令按 `--connection` 取用。
#[cfg(feature = "seaorm-migration")]
pub struct NamedMigrations(BTreeMap<String, Arc<SeaOrmMigrations>>);

#[cfg(feature = "seaorm-migration")]
impl NamedMigrations {
    pub fn get(&self, name: &str) -> Option<Arc<SeaOrmMigrations>> {
        self.0.get(name).cloned()
    }
}

/// 每个具名连接登记的 seeder，`start` 时发布；`db seed --connection <name>` 执行的就是其中的 [`Seeders::run`]。
pub struct NamedSeeders(BTreeMap<String, Arc<Seeders>>);

impl NamedSeeders {
    pub fn get(&self, name: &str) -> Option<Arc<Seeders>> {
        self.0.get(name).cloned()
    }
}

/// plugin 登记的具名连接迁移与 seeder，键是 `database.connections` 里的名字。
#[derive(Default)]
pub(crate) struct NamedOps {
    #[cfg(feature = "seaorm-migration")]
    migrations: BTreeMap<String, (MigrationLock, MigrationOps)>,
    seeders: BTreeMap<String, Vec<Registered>>,
}

impl SeaOrmPlugin {
    /// 与 [`Self::migrate`] 相同，作用于 `database.connections.<name>` 的库：服务进程在发布连接之前按 `lock` 串行迁移，命令用 `migrate <action> --connection <name>`。锁名只在那个库里生效，可以与主连接的相同。名字没有配置时 `start` 失败。
    #[cfg(feature = "seaorm-migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
    pub fn migrate_of<M: sea_orm_migration::MigratorTrait + 'static>(
        mut self,
        name: impl Into<String>,
        lock: MigrationLock,
    ) -> Self {
        let ops = MigrationOps::of::<M>();
        self.named_ops.migrations.insert(name.into(), (lock, ops));
        self
    }

    /// 与 [`Self::seed`] 相同，作用于 `database.connections.<name>` 的库：[`crate::seaorm::Seed::db`] 的事务开在这个连接上，命令用 `db seed --connection <name>`，同一个名字可以多次调用，按登记顺序执行。名字没有配置时 `start` 失败。
    pub fn seed_of<S: Seeder>(mut self, name: impl Into<String>) -> Self {
        let seeders = self.named_ops.seeders.entry(name.into()).or_default();
        seeders.push(Registered::of::<S>());
        self
    }
}

impl NamedOps {
    /// 登记了迁移或 seeder 的名字必须在配置里：写错的名字在启动时失败，不留到第一次执行命令。
    pub(crate) fn validate(&self, config: &DatabaseConfig) -> PluginResult {
        #[cfg(feature = "seaorm-migration")]
        let migrating = self.migrations.keys();
        #[cfg(not(feature = "seaorm-migration"))]
        let migrating = std::iter::empty::<&String>();
        for name in migrating.chain(self.seeders.keys()) {
            if !config.connections.contains_key(name) {
                return Err(PluginError::message(format!(
                    "named database `{name}` has migrations or seeders registered but is not configured under database.connections"
                )));
            }
        }
        Ok(())
    }

    /// 是否登记了任意具名连接的自动迁移。
    #[cfg(feature = "seaorm-migration")]
    pub(crate) fn has_migrations(&self) -> bool {
        !self.migrations.is_empty()
    }

    /// 服务进程启动时在发布 state 之前逐个迁移具名库，任一失败即启动失败。
    #[cfg(feature = "seaorm-migration")]
    pub(crate) async fn migrate(&self, named: &Named) -> PluginResult {
        for (name, (lock, ops)) in &self.migrations {
            let connection = named.shared(name)?;
            if let Err(error) = ops.run_up(&connection, lock.clone(), None).await {
                cause::warn("named database migration failed", &error);
                return Err(PluginError::message(format!(
                    "named database `{name}` migration failed: {error}"
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn provide(&self, ctx: &PluginRun, named: &Named) -> PluginResult {
        #[cfg(feature = "seaorm-migration")]
        if !self.migrations.is_empty() {
            let mut migrations = BTreeMap::new();
            for (name, (lock, ops)) in &self.migrations {
                let connection = named.shared(name)?;
                let registered = SeaOrmMigrations::new(connection, lock.clone(), ops.clone());
                migrations.insert(name.clone(), Arc::new(registered));
            }
            ctx.provide(NamedMigrations(migrations))?;
        }
        if !self.seeders.is_empty() {
            let mut seeders = BTreeMap::new();
            for (name, registered) in &self.seeders {
                let connection = named.shared(name)?;
                let registered = Seeders::new(connection, registered.clone());
                seeders.insert(name.clone(), Arc::new(registered));
            }
            ctx.provide(NamedSeeders(seeders))?;
        }
        Ok(())
    }
}

/// 命令的 `--connection` 要指向已配置的具名连接，并且库不能只在进程内；名字拼错是调用方能改的事，所以是 422。
fn require_shared(ctx: &AppCtx, name: &str) -> Result<(), AppErr> {
    let named = ctx.require_state::<NamedConnections>()?;
    if !named.contains(name) {
        let known = named.names().collect::<Vec<_>>().join(", ");
        return Err(AppErr::unprocessable(format!(
            "database connection `{name}` is not configured under database.connections; configured: {known}"
        ))
        .with_code(DATABASE_CONNECTION_MISSING));
    }
    if named.is_process_local(name) {
        return Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "database connection `{name}` is process-local (an in-memory SQLite database); a command process cannot see the serving process's data"
            ),
        ));
    }
    Ok(())
}

#[cfg(feature = "seaorm-migration")]
pub(crate) fn migrations_of(ctx: &AppCtx, name: &str) -> Result<Arc<SeaOrmMigrations>, AppErr> {
    require_shared(ctx, name)?;
    ctx.state::<NamedMigrations>()
        .and_then(|migrations| migrations.get(name))
        .ok_or_else(|| {
            AppErr::unprocessable(format!(
                "database connection `{name}` has no migrator; register it with SeaOrmPlugin::new().migrate_of::<Migrator>(\"{name}\", MigrationLock::new(..))"
            ))
            .with_code(crate::seaorm::commands::NO_MIGRATOR_CODE)
        })
}

pub(crate) fn seeders_of(ctx: &AppCtx, name: &str) -> Result<Arc<Seeders>, AppErr> {
    require_shared(ctx, name)?;
    ctx.state::<NamedSeeders>()
        .and_then(|seeders| seeders.get(name))
        .ok_or_else(|| {
            AppErr::unprocessable(format!(
                "database connection `{name}` has no seeder; register one with SeaOrmPlugin::new().seed_of::<DemoSeeder>(\"{name}\")"
            ))
            .with_code(crate::seaorm::seed::NOT_REGISTERED_CODE)
        })
}
