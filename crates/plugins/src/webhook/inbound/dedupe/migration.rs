//! 入站 Webhook 去重表的跨方言 DDL 与 SeaORM 迁移定义。

use super::{WEBHOOK_INBOUND_DEDUPE_TABLE, validate_dedupe_table};
use crate::outbox::sql::MYSQL_OPTIONS;
use crate::seaorm::{SqlDialect, dialect};
use kxed_core::database::derived_index_name;
use sea_orm::{ConnectionTrait, DbErr};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 返回入站去重表的 SeaORM 建表与注释补齐迁移，可并入应用 `Migrator::migrations()`。
pub fn inbound_dedupe_migrations(table: Option<&str>) -> Vec<Box<dyn MigrationTrait>> {
    let table = table.unwrap_or(WEBHOOK_INBOUND_DEDUPE_TABLE).to_owned();
    let migration_name = format!("m20261216_000001_{table}");
    let comments_name = format!("m20261220_000009_{table}_comments");
    vec![
        Box::new(InboundDedupeMigration {
            table: table.clone(),
            migration_name,
        }),
        Box::new(InboundDedupeComments {
            table,
            migration_name: comments_name,
        }),
    ]
}

struct InboundDedupeComments {
    table: String,
    migration_name: String,
}

impl MigrationName for InboundDedupeComments {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for InboundDedupeComments {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        validate_dedupe_table(&self.table).map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        super::super::super::sql_comments::ensure_dedupe_comments(db, sql_dialect, &self.table)
            .await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

struct InboundDedupeMigration {
    table: String,
    migration_name: String,
}

impl MigrationName for InboundDedupeMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for InboundDedupeMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        validate_dedupe_table(&self.table).map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        for sql in create_dedupe_statements(sql_dialect, &self.table) {
            db.execute_unprepared(&sql).await?;
        }
        super::super::super::sql_comments::ensure_dedupe_comments(db, sql_dialect, &self.table)
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        validate_dedupe_table(&self.table).map_err(|err| DbErr::Custom(err.to_string()))?;
        manager
            .get_connection()
            .execute_unprepared(&format!("DROP TABLE IF EXISTS {}", self.table))
            .await?;
        Ok(())
    }
}

pub(super) fn create_dedupe_statements(sql_dialect: SqlDialect, table: &str) -> Vec<String> {
    let expires_idx = derived_index_name(table, "expires");
    if sql_dialect.is_mysql_family() {
        use crate::seaorm::sql::comments::{column_comment, table_comment};
        vec![format!(
            "CREATE TABLE IF NOT EXISTS {table} (\
                scope VARCHAR(128) NOT NULL{}, \
                event_id VARCHAR(191) NOT NULL{}, \
                received_at_ms BIGINT NOT NULL{}, \
                expires_at_ms BIGINT NOT NULL{}, \
                PRIMARY KEY (scope, event_id), \
                INDEX {expires_idx} (expires_at_ms){}\
            ){MYSQL_OPTIONS}{}",
            column_comment(sql_dialect, "去重范围，区分不同来源或接入点"),
            column_comment(sql_dialect, "外部事件 ID"),
            column_comment(sql_dialect, "首次接收时刻，Unix 毫秒 UTC"),
            column_comment(sql_dialect, "去重记录过期时刻，Unix 毫秒 UTC"),
            column_comment(sql_dialect, "按过期时刻清理入站去重记录"),
            table_comment(
                sql_dialect,
                super::super::super::sql_comments::DEDUPE_TABLE_COMMENT
            )
        )]
    } else {
        vec![
            format!(
                "CREATE TABLE IF NOT EXISTS {table} (\
                    scope TEXT NOT NULL, \
                    event_id TEXT NOT NULL, \
                    received_at_ms BIGINT NOT NULL, \
                    expires_at_ms BIGINT NOT NULL, \
                    PRIMARY KEY (scope, event_id)\
                )"
            ),
            format!("CREATE INDEX IF NOT EXISTS {expires_idx} ON {table} (expires_at_ms)"),
        ]
    }
}
