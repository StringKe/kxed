use crate::domain_events::tables::DomainEventTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr, Statement};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::SqlDialect;

/// 存量 Outbox 大表的在线历史索引补齐迁移：TiDB 上 `ALTER TABLE ... ADD INDEX` 原生在线异步执行不锁表。
pub(crate) struct DomainEventsHistoryIndexMigration {
    migration_name: String,
    tables: DomainEventTables,
}

impl DomainEventsHistoryIndexMigration {
    pub(crate) fn new(tables: DomainEventTables) -> Self {
        let migration_name = if tables == DomainEventTables::default() {
            "m20261216_000001_kxed_domain_events_history_index".to_owned()
        } else {
            format!("m20261216_000001_{}_history_index", tables.outbox)
        };
        Self {
            migration_name,
            tables,
        }
    }
}

impl MigrationName for DomainEventsHistoryIndexMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for DomainEventsHistoryIndexMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        ensure_history_indexes(db, dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        let history_index = self.tables.outbox_history_index();
        if dialect.is_mysql_family() {
            if mysql_index_exists(db, &self.tables.outbox, &history_index).await? {
                db.execute_unprepared(&format!(
                    "ALTER TABLE `{}` DROP INDEX `{history_index}`",
                    self.tables.outbox
                ))
                .await?;
            }
            return Ok(());
        }
        db.execute_unprepared(&format!("DROP INDEX IF EXISTS {history_index}"))
            .await
            .map(drop)
    }
}

/// 幂等确保 Outbox 的 replay 与 history 复合索引就绪（MySQL/TiDB 先查 `information_schema.statistics` 再在线建索引，不锁表）。
pub(crate) async fn ensure_history_indexes<C: ConnectionTrait>(
    db: &C,
    dialect: SqlDialect,
    tables: &DomainEventTables,
) -> Result<(), DbErr> {
    let replay_index = tables.outbox_replay_index();
    let history_index = tables.outbox_history_index();
    let targets = [
        (
            replay_index.as_str(),
            "status, event_name, occurred_at_ms, id",
        ),
        (history_index.as_str(), "event_name, occurred_at_ms, id"),
    ];
    for (index_name, cols) in targets {
        if dialect.is_mysql_family() {
            if !mysql_index_exists(db, &tables.outbox, index_name).await? {
                db.execute_unprepared(&format!(
                    "ALTER TABLE `{}` ADD INDEX `{index_name}` ({cols})",
                    tables.outbox
                ))
                .await?;
            }
        } else {
            db.execute_unprepared(&format!(
                "CREATE INDEX IF NOT EXISTS {index_name} ON {} ({cols})",
                tables.outbox
            ))
            .await?;
        }
    }
    Ok(())
}

async fn mysql_index_exists<C: ConnectionTrait>(
    db: &C,
    table: &str,
    index: &str,
) -> Result<bool, DbErr> {
    let stmt = Statement::from_sql_and_values(
        db.get_database_backend(),
        "SELECT COUNT(*) AS cnt FROM information_schema.statistics \
         WHERE table_schema = DATABASE() AND table_name = ? AND index_name = ?",
        vec![table.into(), index.into()],
    );
    let Some(row) = db.query_one_raw(stmt).await? else {
        return Ok(false);
    };
    let count: i64 = row.try_get("", "cnt")?;
    Ok(count > 0)
}
