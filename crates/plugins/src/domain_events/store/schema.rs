use crate::outbox::sql::{create_index_statements, inline_indexes};
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::SqlDialect;

/// 事务 Outbox 表名。
pub const DOMAIN_OUTBOX_TABLE: &str = "kxed_domain_outbox";
/// 消费端幂等 Inbox 表名。
pub const DOMAIN_INBOX_TABLE: &str = "kxed_domain_inbox";
/// 消费端乱序版本裁决水位表名。
pub const DOMAIN_WATERMARK_TABLE: &str = "kxed_domain_watermark";

const OUTBOX_INDEXES: [(&str, &str); 3] = [
    (
        "kxed_domain_outbox_claim",
        "status, next_attempt_at_ms, lease_until_ms, id",
    ),
    ("kxed_domain_outbox_owner", "lease_owner"),
    (
        "kxed_domain_outbox_replay",
        "status, event_name, occurred_at_ms, id",
    ),
];

const INBOX_INDEXES: [(&str, &str); 1] = [(
    "kxed_domain_inbox_processed_idx",
    "consumer_group, processed_at_ms",
)];

const TABLES: [&str; 3] = [
    DOMAIN_OUTBOX_TABLE,
    DOMAIN_INBOX_TABLE,
    DOMAIN_WATERMARK_TABLE,
];

/// 返回领域事件插件的托管 SeaORM 迁移集合。
pub fn domain_events_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![
        Box::new(DomainEventsTables),
        Box::new(DomainOutboxTraceColumns),
    ]
}

struct DomainEventsTables;

impl MigrationName for DomainEventsTables {
    fn name(&self) -> &str {
        "m20261208_000001_kxed_domain_events_tables"
    }
}

#[async_trait]
impl MigrationTrait for DomainEventsTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        crate::seaorm::sql::execute_statements(db, &create_statements(dialect)).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in TABLES.into_iter().rev() {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

struct DomainOutboxTraceColumns;

impl MigrationName for DomainOutboxTraceColumns {
    fn name(&self) -> &str {
        "m20261209_000001_kxed_domain_outbox_trace_columns"
    }
}

#[async_trait]
impl MigrationTrait for DomainOutboxTraceColumns {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        ensure_trace_columns(db, dialect).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

/// MySQL 与 TiDB 不支持 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联。
pub(crate) fn create_statements(dialect: SqlDialect) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let (id, options) = crate::seaorm::sql::auto_increment_pk(dialect);
    let payload_col = if mysql {
        "payload_json MEDIUMTEXT NOT NULL"
    } else {
        "payload_json TEXT NOT NULL"
    };
    let outbox_unique = if mysql {
        ", UNIQUE KEY kxed_domain_outbox_event_id_uq (event_id)"
    } else {
        ", UNIQUE (event_id)"
    };
    let inbox_unique = if mysql {
        ", UNIQUE KEY kxed_domain_inbox_dedup_uq (consumer_group, source_service, event_id)"
    } else {
        ", UNIQUE (consumer_group, source_service, event_id)"
    };
    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {DOMAIN_OUTBOX_TABLE} (\
                {id}, \
                event_id VARCHAR(128) NOT NULL, \
                source_service VARCHAR(128) NOT NULL, \
                event_name VARCHAR(255) NOT NULL, \
                schema_version INT NOT NULL DEFAULT 1, \
                idempotency_key VARCHAR(128) NOT NULL, \
                partition_key VARCHAR(128) NOT NULL, \
                entity_key VARCHAR(255) NULL, \
                {payload_col}, \
                occurred_at_ms BIGINT NOT NULL, \
                source_updated_at_ms BIGINT NOT NULL, \
                status VARCHAR(32) NOT NULL DEFAULT 'pending', \
                attempts INT NOT NULL DEFAULT 0, \
                max_attempts INT NOT NULL DEFAULT 8, \
                next_attempt_at_ms BIGINT NOT NULL DEFAULT 0, \
                lease_owner VARCHAR(128) NULL, \
                lease_until_ms BIGINT NOT NULL DEFAULT 0, \
                last_error VARCHAR(512) NULL, \
                created_at_ms BIGINT NOT NULL, \
                sent_at_ms BIGINT NULL, \
                request_id VARCHAR(128) NULL, \
                traceparent VARCHAR(128) NULL\
                {outbox_unique}{}\
            ){options}",
            inline_indexes(dialect, &OUTBOX_INDEXES)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {DOMAIN_INBOX_TABLE} (\
                {id}, \
                consumer_group VARCHAR(128) NOT NULL, \
                source_service VARCHAR(128) NOT NULL, \
                event_id VARCHAR(128) NOT NULL, \
                event_name VARCHAR(255) NOT NULL, \
                status VARCHAR(32) NOT NULL, \
                processed_at_ms BIGINT NOT NULL\
                {inbox_unique}{}\
            ){options}",
            inline_indexes(dialect, &INBOX_INDEXES)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {DOMAIN_WATERMARK_TABLE} (\
                consumer_group VARCHAR(128) NOT NULL, \
                entity_key VARCHAR(255) NOT NULL, \
                schema_version INT NOT NULL, \
                source_updated_at_ms BIGINT NOT NULL, \
                updated_at_ms BIGINT NOT NULL, \
                PRIMARY KEY (consumer_group, entity_key)\
            ){options}"
        ),
    ];
    statements.extend(create_index_statements(
        dialect,
        DOMAIN_OUTBOX_TABLE,
        &OUTBOX_INDEXES,
    ));
    statements.extend(create_index_statements(
        dialect,
        DOMAIN_INBOX_TABLE,
        &INBOX_INDEXES,
    ));
    statements
}

pub(crate) fn probes() -> [String; 3] {
    [
        format!(
            "SELECT id, event_id, source_service, event_name, schema_version, idempotency_key, \
             partition_key, entity_key, payload_json, occurred_at_ms, source_updated_at_ms, \
             status, attempts, max_attempts, next_attempt_at_ms, lease_owner, lease_until_ms, \
             last_error, created_at_ms, sent_at_ms, request_id, traceparent FROM {DOMAIN_OUTBOX_TABLE} WHERE 1 = 0"
        ),
        format!(
            "SELECT id, consumer_group, source_service, event_id, event_name, status, \
             processed_at_ms FROM {DOMAIN_INBOX_TABLE} WHERE 1 = 0"
        ),
        format!(
            "SELECT consumer_group, entity_key, schema_version, source_updated_at_ms, \
             updated_at_ms FROM {DOMAIN_WATERMARK_TABLE} WHERE 1 = 0"
        ),
    ]
}

pub(crate) async fn ensure_trace_columns(
    connection: &impl ConnectionTrait,
    dialect: SqlDialect,
) -> Result<(), DbErr> {
    let col_type = if dialect.is_mysql_family() {
        "VARCHAR(128)"
    } else {
        "TEXT"
    };
    for col in ["request_id", "traceparent"] {
        if connection
            .execute_unprepared(&format!(
                "SELECT {col} FROM {DOMAIN_OUTBOX_TABLE} WHERE 1 = 0"
            ))
            .await
            .is_err()
        {
            connection
                .execute_unprepared(&format!(
                    "ALTER TABLE {DOMAIN_OUTBOX_TABLE} ADD COLUMN {col} {col_type} NULL"
                ))
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::create_statements;
    use crate::seaorm::SqlDialect;

    #[test]
    fn mysql_inlines_indexes_while_other_dialects_emit_separate_statements() {
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let stmts = create_statements(dialect);
            assert_eq!(stmts.len(), 3, "{dialect:?}");
            assert!(stmts[0].contains("INDEX kxed_domain_outbox_claim"));
            assert!(stmts[0].contains("UNIQUE KEY kxed_domain_outbox_event_id_uq"));
            assert!(stmts[1].contains("UNIQUE KEY kxed_domain_inbox_dedup_uq"));
            assert!(!stmts.iter().any(|s| s.contains("CREATE INDEX")));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let stmts = create_statements(dialect);
            assert_eq!(stmts.len(), 7, "{dialect:?}");
            assert!(stmts[3..]
                .iter()
                .all(|s| s.starts_with("CREATE INDEX IF NOT EXISTS")));
        }
    }
}
