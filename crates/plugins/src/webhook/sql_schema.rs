//! Webhook Outbox 建表、索引与 SeaORM 迁移定义（兼容 SQLite、PostgreSQL、MySQL 与 TiDB）。
// migrations-manual: outbox 是共享基础设施底座（非独立 Plugin），应用可按需通过 `webhook_outbox_migrations()` 并入 `Migrator` 或调用 `SqlWebhookOutboxStore::migrate()`。

use super::sql_comments::{
    ensure_outbox_comments, OUTBOX_DUE_INDEX_COMMENT, OUTBOX_OWNER_INDEX_COMMENT,
    OUTBOX_TABLE_COMMENT,
};
use super::tables::WebhookTables;
use crate::outbox::sql::MYSQL_OPTIONS;
use crate::seaorm::sql::comments::{column_comment, table_comment};
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::{dialect, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 幂等建表与索引，适用于 SQLite、PostgreSQL、MySQL 与 TiDB。
pub(super) async fn migrate_table(
    database: &DatabaseConnection,
    tables: &WebhookTables,
) -> Result<(), DbErr> {
    tables
        .validate()
        .map_err(|err| DbErr::Custom(err.to_string()))?;
    let probe = format!(
        "SELECT id, url, event_type, payload, headers_masked, status, attempts, \
         next_attempt_at_ms, lease_owner, lease_until_ms, last_status_code, last_error, \
         attempt_history, created_at_ms, updated_at_ms, request_id, traceparent, partition_key \
         FROM {} WHERE 1 = 0",
        tables.outbox
    );
    let sql_dialect = dialect(database).await?;
    if indexes::current(database, &[probe], &specs(tables)).await? {
        return ensure_outbox_comments(database, sql_dialect, tables).await;
    }
    execute_create(database, sql_dialect, tables).await?;
    ensure_partition_key_column(database, sql_dialect, tables).await?;
    ensure_outbox_comments(database, sql_dialect, tables).await
}

/// 返回默认表（`kxed_webhook_outbox`）的 SeaORM 建表与注释补齐迁移，可并入应用 `Migrator::migrations()`。
pub fn webhook_outbox_migrations() -> Vec<Box<dyn MigrationTrait>> {
    webhook_outbox_migrations_with_tables(WebhookTables::default())
}

/// 返回自定义表名 [`WebhookTables`] 的 SeaORM 建表与注释补齐迁移。
pub fn webhook_outbox_migrations_with_tables(
    tables: WebhookTables,
) -> Vec<Box<dyn MigrationTrait>> {
    let migration_name = format!("m20261206_000001_{}", tables.outbox);
    let comments_name = format!("m20261220_000008_{}_comments", tables.outbox);
    vec![
        Box::new(WebhookOutboxTable {
            tables: tables.clone(),
            migration_name,
        }),
        Box::new(WebhookOutboxComments {
            tables,
            migration_name: comments_name,
        }),
    ]
}

struct WebhookOutboxComments {
    tables: WebhookTables,
    migration_name: String,
}

impl MigrationName for WebhookOutboxComments {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for WebhookOutboxComments {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        ensure_outbox_comments(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

struct WebhookOutboxTable {
    tables: WebhookTables,
    migration_name: String,
}

impl MigrationName for WebhookOutboxTable {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for WebhookOutboxTable {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        execute_create(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        manager
            .get_connection()
            .execute_unprepared(&format!("DROP TABLE IF EXISTS {}", self.tables.outbox))
            .await?;
        Ok(())
    }
}

fn specs(tables: &WebhookTables) -> [Index<'_>; 2] {
    [
        Index::new(
            &tables.outbox,
            tables.due_index(),
            "status, next_attempt_at_ms, created_at_ms, lease_until_ms",
        )
        .with_comment(OUTBOX_DUE_INDEX_COMMENT),
        Index::new(&tables.outbox, tables.owner_index(), "lease_owner")
            .with_comment(OUTBOX_OWNER_INDEX_COMMENT),
    ]
}

pub(crate) fn create_statements(sql_dialect: SqlDialect, tables: &WebhookTables) -> Vec<String> {
    let table = &tables.outbox;
    let indexes = specs(tables);
    let mysql = sql_dialect.is_mysql_family();
    let c = |text| column_comment(sql_dialect, text);
    let create = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {table} (\
                id VARCHAR(128) NOT NULL PRIMARY KEY{}, \
                url VARCHAR(2048) NOT NULL{}, \
                event_type VARCHAR(255) NOT NULL{}, \
                payload MEDIUMBLOB NOT NULL{}, \
                headers_masked TEXT NOT NULL{}, \
                status VARCHAR(32) NOT NULL{}, \
                attempts INT NOT NULL DEFAULT 0{}, \
                next_attempt_at_ms BIGINT NOT NULL{}, \
                lease_owner VARCHAR(128) NULL{}, \
                lease_until_ms BIGINT NULL{}, \
                last_status_code INT NULL{}, \
                last_error TEXT NULL{}, \
                attempt_history MEDIUMTEXT NOT NULL{}, \
                created_at_ms BIGINT NOT NULL{}, \
                updated_at_ms BIGINT NOT NULL{}, \
                request_id VARCHAR(128) NULL{}, \
                traceparent VARCHAR(128) NULL{}, \
                partition_key VARCHAR(128) NULL{}{}\
            ){MYSQL_OPTIONS}{}",
            c("投递记录 ID，主键"),
            c("目标回调地址"),
            c("事件类型"),
            c("请求体原始字节"),
            c("脱敏后的请求头 JSON"),
            c("投递状态 pending/delivered/dead_letter"),
            c("已尝试投递次数"),
            c("下次可尝试投递时刻，Unix 毫秒 UTC"),
            c("当前领取投递的实例标识"),
            c("领取租约到期时刻，Unix 毫秒 UTC"),
            c("最近一次响应 HTTP 状态码"),
            c("最近一次投递错误"),
            c("投递尝试历史 JSON"),
            c("创建时刻，Unix 毫秒 UTC"),
            c("最近更新时刻，Unix 毫秒 UTC"),
            c("关联请求 ID，用于排查"),
            c("W3C Trace Context 链路标识"),
            c("分区键，按业务分区保序投递"),
            indexes.iter().map(Index::inline).collect::<String>(),
            table_comment(sql_dialect, OUTBOX_TABLE_COMMENT)
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {table} (\
                id TEXT NOT NULL PRIMARY KEY, \
                url TEXT NOT NULL, \
                event_type TEXT NOT NULL, \
                payload BLOB NOT NULL, \
                headers_masked TEXT NOT NULL, \
                status TEXT NOT NULL, \
                attempts INTEGER NOT NULL DEFAULT 0, \
                next_attempt_at_ms BIGINT NOT NULL, \
                lease_owner TEXT NULL, \
                lease_until_ms BIGINT NULL, \
                last_status_code INTEGER NULL, \
                last_error TEXT NULL, \
                attempt_history TEXT NOT NULL, \
                created_at_ms BIGINT NOT NULL, \
                updated_at_ms BIGINT NOT NULL, \
                request_id TEXT NULL, \
                traceparent TEXT NULL, \
                partition_key TEXT NULL\
            )"
        )
    };
    let create = if sql_dialect == SqlDialect::Postgres {
        create.replace("payload BLOB NOT NULL", "payload BYTEA NOT NULL")
    } else {
        create
    };
    let mut statements = vec![create];
    if !mysql {
        statements.extend(indexes.iter().map(Index::separate));
    }
    statements
}

async fn execute_create(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &WebhookTables,
) -> Result<(), DbErr> {
    crate::seaorm::sql::execute_statements(connection, &create_statements(sql_dialect, tables))
        .await?;
    indexes::repair(connection, &specs(tables)).await?;
    ensure_outbox_comments(connection, sql_dialect, tables).await
}

async fn ensure_partition_key_column(
    database: &DatabaseConnection,
    sql_dialect: SqlDialect,
    tables: &WebhookTables,
) -> Result<(), DbErr> {
    let check = format!("SELECT partition_key FROM {} WHERE 1 = 0", tables.outbox);
    if database.execute_unprepared(&check).await.is_ok() {
        return Ok(());
    }
    let col_type = if sql_dialect.is_mysql_family() {
        "VARCHAR(128) NULL"
    } else {
        "TEXT NULL"
    };
    let alter = format!(
        "ALTER TABLE {} ADD COLUMN partition_key {col_type}",
        tables.outbox
    );
    if let Err(err) = database.execute_unprepared(&alter).await {
        if database.execute_unprepared(&check).await.is_err() {
            return Err(err);
        }
    }
    Ok(())
}
