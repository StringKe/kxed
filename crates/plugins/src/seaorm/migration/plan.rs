//! 插件数据库迁移声明与自动聚合：各官方 SQL 插件在 `Plugin::declare` 中按实际配置发布 [`PluginMigrations`]，
//! `SeaOrmPlugin::start` 从 `ProcessLocalProbe::published` 收集后按优先级稳定排序、按迁移名去重并与应用 `Migrator` 合并。

use super::registry::{
    is_missing_table_error, query_all_models, query_filtered_models, record_plugin_migrations,
};
use super::traced::TracedMigration;
use kxed_core::plugin::ProcessLocalProbe;
use sea_orm::sea_query::IntoIden;
use sea_orm::{ConnectionTrait, DbErr, DynIden};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{seaql_migrations, MigrationTrait, MigratorTraitSelf};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

/// 审计日志表优先级（最先建表，供 `FeaturesPlugin`、`SettingsPlugin`、`FlyAccountPlugin` 等依赖）。
pub const PRIORITY_AUDIT: u16 = 10;
/// 账户体系表优先级。
pub const PRIORITY_ACCOUNTS: u16 = 20;
/// 普通官方插件表优先级。
pub const PRIORITY_PLUGIN: u16 = 50;

type MigrationFactory = Arc<dyn Fn() -> Vec<Box<dyn MigrationTrait>> + Send + Sync>;

/// 插件在 `Plugin::declare` 中发布的数据库迁移声明。
#[derive(Clone)]
pub struct PluginMigrations {
    pub owner: &'static str,
    pub priority: u16,
    build: MigrationFactory,
}

impl PluginMigrations {
    /// 构造一份插件迁移声明；`priority` 越小越早执行。
    pub fn new(
        owner: &'static str,
        priority: u16,
        build: impl Fn() -> Vec<Box<dyn MigrationTrait>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            owner,
            priority,
            build: Arc::new(build),
        }
    }

    /// 发布 `kxed_audit_log` 审计日志表迁移（`PRIORITY_AUDIT`）。
    pub fn audit(owner: &'static str) -> Self {
        Self::new(
            owner,
            PRIORITY_AUDIT,
            crate::seaorm::audit::history_migrations,
        )
    }

    /// 展开本次声明包含的迁移列表。
    pub fn build(&self) -> Vec<Box<dyn MigrationTrait>> {
        (self.build)()
    }
}

pub(crate) type AppMigrationsFn = fn() -> Vec<Box<dyn MigrationTrait>>;

/// 运行期聚合迁移器：将已注册插件声明的迁移与应用 `Migrator` 合并，按 `(priority, owner)` 稳定排序并按 `MigrationName::name` 去重。
#[derive(Clone)]
pub(crate) struct CombinedMigrator {
    sources: Arc<[PluginMigrations]>,
    plugin_names: Arc<BTreeSet<String>>,
    include_plugins: bool,
    app: Option<AppMigrationsFn>,
    table_name: fn() -> DynIden,
}

fn default_migration_table() -> DynIden {
    seaql_migrations::Entity.into_iden()
}

impl CombinedMigrator {
    pub(crate) fn from_probe(
        probe: &ProcessLocalProbe,
        app: Option<AppMigrationsFn>,
        table_name: Option<fn() -> DynIden>,
        include_plugins: bool,
    ) -> Self {
        let mut all_sources: Vec<PluginMigrations> =
            probe.published::<PluginMigrations>().cloned().collect();
        all_sources.sort_by(|a, b| (a.priority, a.owner).cmp(&(b.priority, b.owner)));
        let plugin_names: BTreeSet<String> = all_sources
            .iter()
            .flat_map(|source| source.build().into_iter().map(|m| m.name().to_owned()))
            .collect();
        let table_fn = table_name.unwrap_or(default_migration_table);
        let resolved_table = table_fn().to_string();
        if !plugin_names.is_empty() {
            record_plugin_migrations(&resolved_table, plugin_names.iter().cloned());
        }
        let sources = if include_plugins {
            Arc::from(all_sources)
        } else {
            Arc::from(Vec::new())
        };
        Self {
            sources,
            plugin_names: Arc::new(plugin_names),
            include_plugins,
            app,
            table_name: table_fn,
        }
    }

    /// 返回当前已注册插件托管的有序迁移名列表。
    pub(crate) fn plugin_migration_names(&self) -> Vec<String> {
        self.plugin_names.iter().cloned().collect()
    }

    /// 返回聚合去重后的有序迁移列表（供测试与静态核验使用）。
    pub(crate) fn resolved_migrations(&self) -> Vec<Box<dyn MigrationTrait>> {
        let mut seen = HashSet::new();
        let mut out: Vec<Box<dyn MigrationTrait>> = Vec::new();
        for source in self.sources.iter() {
            for migration in source.build() {
                if seen.insert(migration.name().to_owned()) {
                    out.push(Box::new(TracedMigration(migration)));
                }
            }
        }
        if let Some(app_fn) = self.app {
            for migration in app_fn() {
                if seen.insert(migration.name().to_owned()) {
                    out.push(Box::new(TracedMigration(migration)));
                }
            }
        }
        out
    }

    pub(crate) async fn status_read_only<C: ConnectionTrait>(
        &self,
        db: &C,
    ) -> Result<Vec<super::MigrationState>, DbErr> {
        if self.include_plugins {
            return Ok(self
                .get_migration_with_status_read_only(db)
                .await?
                .into_iter()
                .map(|migration| super::MigrationState {
                    name: migration.name().to_owned(),
                    applied: migration.status() == sea_orm_migration::MigrationStatus::Applied,
                })
                .collect());
        }
        let ordered: Vec<String> = self
            .resolved_migrations()
            .into_iter()
            .map(|m| m.name().to_owned())
            .collect();
        let applied = match self.filtered_models(db).await {
            Ok(models) => models
                .into_iter()
                .map(|m| m.version)
                .collect::<HashSet<String>>(),
            Err(error) if is_missing_table_error(&error) => HashSet::new(),
            Err(error) => return Err(error),
        };
        Ok(ordered
            .into_iter()
            .map(|name| {
                let is_applied = applied.contains(&name);
                super::MigrationState {
                    name,
                    applied: is_applied,
                }
            })
            .collect())
    }

    pub(crate) async fn filtered_models<C: ConnectionTrait>(
        &self,
        db: &C,
    ) -> Result<Vec<seaql_migrations::Model>, DbErr> {
        let keep_names: HashSet<String> = self
            .resolved_migrations()
            .into_iter()
            .map(|m| m.name().to_owned())
            .collect();
        query_filtered_models(db, (self.table_name)(), &keep_names, &self.plugin_names).await
    }
}

#[async_trait]
impl MigratorTraitSelf for CombinedMigrator {
    fn migrations(&self) -> Vec<Box<dyn MigrationTrait>> {
        self.resolved_migrations()
    }

    fn migration_table_name(&self) -> DynIden {
        (self.table_name)()
    }

    async fn get_migration_models<C>(&self, db: &C) -> Result<Vec<seaql_migrations::Model>, DbErr>
    where
        C: ConnectionTrait,
    {
        self.install(db).await?;
        if self.include_plugins {
            return query_all_models(db, self.migration_table_name()).await;
        }
        self.filtered_models(db).await
    }
}

#[cfg(test)]
mod tests {
    use super::{
        default_migration_table, CombinedMigrator, PluginMigrations, PRIORITY_ACCOUNTS,
        PRIORITY_AUDIT, PRIORITY_PLUGIN,
    };
    use sea_orm::DbErr;
    use sea_orm_migration::async_trait::async_trait;
    use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTraitSelf, SchemaManager};
    use std::sync::Arc;

    struct NamedMigration(&'static str);

    impl MigrationName for NamedMigration {
        fn name(&self) -> &str {
            self.0
        }
    }

    #[async_trait]
    impl MigrationTrait for NamedMigration {
        async fn up(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
            Ok(())
        }
    }

    fn app_migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(NamedMigration("m1_audit")),
            Box::new(NamedMigration("m9_app_orders")),
        ]
    }

    #[test]
    fn combined_migrator_orders_by_priority_and_deduplicates_first_wins() {
        let mut sources = vec![
            PluginMigrations::new("features", PRIORITY_PLUGIN, || {
                vec![Box::new(NamedMigration("m2_features"))]
            }),
            PluginMigrations::new("accounts", PRIORITY_ACCOUNTS, || {
                vec![Box::new(NamedMigration("m1_accounts"))]
            }),
            PluginMigrations::new("audit_a", PRIORITY_AUDIT, || {
                vec![Box::new(NamedMigration("m1_audit"))]
            }),
            PluginMigrations::new("audit_b", PRIORITY_AUDIT, || {
                vec![Box::new(NamedMigration("m1_audit"))]
            }),
        ];
        sources.sort_by(|a, b| (a.priority, a.owner).cmp(&(b.priority, b.owner)));
        let migrator = CombinedMigrator {
            sources: Arc::from(sources),
            plugin_names: Arc::new(std::collections::BTreeSet::new()),
            include_plugins: true,
            app: Some(app_migrations),
            table_name: default_migration_table,
        };
        let names: Vec<String> = migrator
            .migrations()
            .into_iter()
            .map(|m| m.name().to_owned())
            .collect();
        assert_eq!(
            names,
            vec!["m1_audit", "m1_accounts", "m2_features", "m9_app_orders"]
        );
    }
}
