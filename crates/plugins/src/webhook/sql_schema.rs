//! `kxed_webhook_outbox` 建表、索引与 SeaORM 迁移定义（兼容 SQLite、PostgreSQL、MySQL 与 TiDB）。
// migrations-manual: outbox 是共享基础设施底座（非独立 Plugin），应用可按需通过 `webhook_outbox_migrations()` 并入 `Migrator` 或调用 `SqlWebhookOutboxStore::migrate()`。

use crate::outbox::sql::{create_index_statements, inline_indexes, MYSQL_OPTIONS};
use crate::seaorm::{dialect, schema_current, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// Webhook Outbox 持久化表名。
pub const WEBHOOK_OUTBOX_TABLE: &str = "kxed_webhook_outbox";
const OUTBOX_DUE_INDEX: &str = "kxed_webhook_outbox_due";
const OUTBOX_OWNER_INDEX: &str = "kxed_webhook_outbox_owner";
const INDEXES: [(&str, &str); 2] = [
    (OUTBOX_DUE_INDEX, "status, next_attempt_at_ms, lease_until_ms"),
    (OUTBOX_OWNER_INDEX, "lease_owner"),
];

/// 幂等建表、补齐租约列与索引，适用于 SQLite、PostgreSQL、MySQL 与 TiDB。
pub(super) async fn migrate_table(database: &DatabaseConnection) -> Result<(), DbErr> {
    let probes = [
        "SELECT id, url, event_type, payload, headers_masked, status, attempts, \
         next_attempt_at_ms, lease_owner, lease_until_ms, last_status_code, last_error, \
         attempt_history, created_at_ms, updated_at_ms, request_id, traceparent \
         FROM kxed_webhook_outbox WHERE 1 = 0",
    ];
    let sql_dialect = dialect(database).await?;
    if schema_current(database, &probes, &[OUTBOX_DUE_INDEX, OUTBOX_OWNER_INDEX]).await? {
        return Ok(());
    }
    execute_create(database, sql_dialect).await?;
    ensure_trace_columns(database, sql_dialect.is_mysql_family()).await
}

/// 返回 Webhook Outbox 表的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()`。
pub fn webhook_outbox_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![
        Box::new(WebhookOutboxTable),
        Box::new(WebhookOutboxTraceColumns),
    ]
}

struct WebhookOutboxTable;

impl MigrationName for WebhookOutboxTable {
    fn name(&self) -> &str {
        "m20261206_000001_kxed_webhook_outbox"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for WebhookOutboxTable {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        execute_create(db, sql_dialect).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(&format!("DROP TABLE IF EXISTS {WEBHOOK_OUTBOX_TABLE}"))
            .await?;
        Ok(())
    }
}

struct WebhookOutboxTraceColumns;

impl MigrationName for WebhookOutboxTraceColumns {
    fn name(&self) -> &str {
        "m20261209_000001_kxed_webhook_outbox_trace_columns"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for WebhookOutboxTraceColumns {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        ensure_trace_columns(db, sql_dialect.is_mysql_family()).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

async fn execute_create(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
) -> Result<(), DbErr> {
    let mysql = sql_dialect.is_mysql_family();
    let create = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {WEBHOOK_OUTBOX_TABLE} (\
                id VARCHAR(128) NOT NULL PRIMARY KEY, \
                url VARCHAR(2048) NOT NULL, \
                event_type VARCHAR(255) NOT NULL, \
                payload MEDIUMBLOB NOT NULL, \
                headers_masked TEXT NOT NULL, \
                status VARCHAR(32) NOT NULL, \
                attempts INT NOT NULL DEFAULT 0, \
                next_attempt_at_ms BIGINT NOT NULL, \
                lease_owner VARCHAR(128) NULL, \
                lease_until_ms BIGINT NULL, \
                last_status_code INT NULL, \
                last_error TEXT NULL, \
                attempt_history MEDIUMTEXT NOT NULL, \
                created_at_ms BIGINT NOT NULL, \
                updated_at_ms BIGINT NOT NULL, \
                request_id VARCHAR(128) NULL, \
                traceparent VARCHAR(128) NULL{}\
            ){MYSQL_OPTIONS}",
            inline_indexes(sql_dialect, &INDEXES)
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {WEBHOOK_OUTBOX_TABLE} (\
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
                traceparent TEXT NULL\
            )"
        )
    };
    let create = if sql_dialect == SqlDialect::Postgres {
        create.replace("payload BLOB NOT NULL", "payload BYTEA NOT NULL")
    } else {
        create
    };
    connection.execute_unprepared(&create).await?;
    ensure_lease_columns(connection, mysql).await?;
    if !mysql {
        for ddl in create_index_statements(sql_dialect, WEBHOOK_OUTBOX_TABLE, &INDEXES) {
            connection.execute_unprepared(&ddl).await?;
        }
    } else {
        ensure_mysql_index(
            connection,
            OUTBOX_OWNER_INDEX,
            &format!("CREATE INDEX {OUTBOX_OWNER_INDEX} ON {WEBHOOK_OUTBOX_TABLE} (lease_owner)"),
        )
        .await?;
    }
    Ok(())
}

async fn ensure_lease_columns(connection: &impl ConnectionTrait, mysql: bool) -> Result<(), DbErr> {
    if connection
        .execute_unprepared(&format!(
            "SELECT lease_owner FROM {WEBHOOK_OUTBOX_TABLE} WHERE 1 = 0"
        ))
        .await
        .is_err()
    {
        let col_type = if mysql { "VARCHAR(128)" } else { "TEXT" };
        connection
            .execute_unprepared(&format!(
                "ALTER TABLE {WEBHOOK_OUTBOX_TABLE} ADD COLUMN lease_owner {col_type} NULL"
            ))
            .await?;
    }
    if connection
        .execute_unprepared(&format!(
            "SELECT lease_until_ms FROM {WEBHOOK_OUTBOX_TABLE} WHERE 1 = 0"
        ))
        .await
        .is_err()
    {
        connection
            .execute_unprepared(&format!(
                "ALTER TABLE {WEBHOOK_OUTBOX_TABLE} ADD COLUMN lease_until_ms BIGINT NULL"
            ))
            .await?;
    }
    Ok(())
}

async fn ensure_trace_columns(
    connection: &impl ConnectionTrait,
    mysql: bool,
) -> Result<(), DbErr> {
    let trace_col_type = if mysql { "VARCHAR(128)" } else { "TEXT" };
    for col in ["request_id", "traceparent"] {
        if connection
            .execute_unprepared(&format!(
                "SELECT {col} FROM {WEBHOOK_OUTBOX_TABLE} WHERE 1 = 0"
            ))
            .await
            .is_err()
        {
            connection
                .execute_unprepared(&format!(
                    "ALTER TABLE {WEBHOOK_OUTBOX_TABLE} ADD COLUMN {col} {trace_col_type} NULL"
                ))
                .await?;
        }
    }
    Ok(())
}

async fn ensure_mysql_index(
    connection: &impl ConnectionTrait,
    index_name: &str,
    ddl: &str,
) -> Result<(), DbErr> {
    let check_sql = format!(
        "SELECT 1 FROM information_schema.statistics \
         WHERE table_schema = DATABASE() AND table_name = '{WEBHOOK_OUTBOX_TABLE}' \
           AND index_name = '{index_name}' LIMIT 1"
    );
    let backend = connection.get_database_backend();
    let exists = connection
        .query_one_raw(sea_orm::Statement::from_string(backend, check_sql))
        .await?
        .is_some();
    if !exists {
        connection.execute_unprepared(ddl).await?;
    }
    Ok(())
}
