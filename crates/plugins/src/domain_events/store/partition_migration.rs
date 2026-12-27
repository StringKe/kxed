use super::schema::{ensure_missing, specs};
use crate::domain_events::tables::DomainEventTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::sql::indexes;

/// 存量 Outbox 大表的在线同键顺序索引补齐迁移：TiDB 上 `ALTER TABLE ... ADD INDEX` 原生在线执行不锁表，可幂等续跑。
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

#[async_trait]
impl MigrationTrait for DomainEventsPartitionIndexMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let [_, _, _, _, partition, _] = specs(&self.tables);
        ensure_missing(manager.get_connection(), &[partition]).await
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
