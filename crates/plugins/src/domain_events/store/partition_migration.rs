use super::schema::specs;
use crate::domain_events::tables::DomainEventTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::sql::indexes::{self, Index};

/// 存量 Outbox 大表的在线同键顺序索引补齐迁移：TiDB 上 `ALTER TABLE ... ADD INDEX` 原生在线执行不锁表，可幂等续跑。
/// 服务启动期自动迁移不会对存量已有表建此索引，须通过显式 `migrate up` 命令执行。
pub(crate) struct DomainEventsPartitionIndexMigration {
    migration_name: String,
    tables: DomainEventTables,
}

impl DomainEventsPartitionIndexMigration {
    pub(crate) fn new(tables: DomainEventTables) -> Self {
        let migration_name = if tables == DomainEventTables::default() {
            "m20261227_000001_kxed_domain_events_partition_index".to_owned()
        } else {
            format!("m20261227_000001_{}_partition_index", tables.outbox)
        };
        Self {
            migration_name,
            tables,
        }
    }
}

impl MigrationName for DomainEventsPartitionIndexMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

pub(crate) fn format_index_columns(columns: &[Option<String>]) -> String {
    if columns.is_empty() {
        return "<incompatible or unique index>".to_owned();
    }
    columns
        .iter()
        .map(|col| col.as_deref().unwrap_or("<prefix/expr>"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) async fn verify_partition_index_definition(
    db: &impl ConnectionTrait,
    partition: &Index<'_>,
) -> Result<(), String> {
    let actual = indexes::key_columns(db, partition)
        .await
        .map_err(|err| err.to_string())?;
    if indexes::matches_columns(db, &actual, partition.columns) {
        return Ok(());
    }
    let exists_by_name = indexes::present(db, std::slice::from_ref(partition))
        .await
        .map_err(|err| err.to_string())?;
    if exists_by_name || !actual.is_empty() {
        let found = format_index_columns(&actual);
        return Err(format!(
            "invalid ordering index `{}` on `{}`: found ({found}), expected ({}); do not auto-drop, inspect and repair the index manually",
            partition.name, partition.table, partition.columns
        ));
    }
    Err(format!(
        "missing required ordering index `{}` on `{}` (expected columns: ({})); run explicit `migrate up` before starting the new relay",
        partition.name, partition.table, partition.columns
    ))
}

#[async_trait]
impl MigrationTrait for DomainEventsPartitionIndexMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let [_, _, _, _, partition, _] = specs(&self.tables);
        if indexes::definition_matches(db, &partition).await? {
            return Ok(());
        }
        if indexes::present(db, std::slice::from_ref(&partition)).await? {
            let actual = indexes::key_columns(db, &partition).await?;
            let found = format_index_columns(&actual);
            return Err(DbErr::Custom(format!(
                "invalid ordering index `{}` on `{}`: found ({found}), expected ({}); do not auto-drop, inspect and repair the index manually",
                partition.name, partition.table, partition.columns
            )));
        }
        if crate::seaorm::is_startup_auto_migrate() {
            return Err(DbErr::Custom(format!(
                "missing required ordering index `{}` on `{}` (expected columns: ({})); startup auto-migration will not build this index on an existing table, run explicit `migrate up` before starting the service",
                partition.name, partition.table, partition.columns
            )));
        }
        indexes::ensure(db, std::slice::from_ref(&partition)).await?;
        verify_partition_index_definition(db, &partition)
            .await
            .map_err(DbErr::Custom)
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let [_, _, _, _, partition, _] = specs(&self.tables);
        if !indexes::definition_matches(db, &partition).await? {
            return Ok(());
        }
        if db.get_database_backend() == DbBackend::MySql {
            db.execute_unprepared(&format!(
                "ALTER TABLE `{}` DROP INDEX `{}`",
                partition.table, partition.name
            ))
            .await?;
            return Ok(());
        }
        let (tx, schema) = indexes::begin_change(db, partition.table).await?;
        if indexes::definition_matches(&tx, &partition).await? {
            tx.execute_unprepared(&format!("DROP INDEX {schema}.{}", partition.name))
                .await?;
        }
        tx.commit().await
    }
}
