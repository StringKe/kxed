pub use crate::domain_events::tables::{
    DomainEventTables, DOMAIN_INBOX_TABLE, DOMAIN_OUTBOX_TABLE, DOMAIN_WATERMARK_TABLE,
};
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::SqlDialect;

/// 返回领域事件插件使用默认表名的托管 SeaORM 迁移集合。
pub fn domain_events_migrations() -> Vec<Box<dyn MigrationTrait>> {
    domain_events_migrations_with_tables(DomainEventTables::default())
}

/// 返回领域事件插件使用自定义表名配置的托管 SeaORM 迁移集合。
pub fn domain_events_migrations_with_tables(
    tables: DomainEventTables,
) -> Vec<Box<dyn MigrationTrait>> {
    let migration_name = if tables == DomainEventTables::default() {
        "m20261208_000001_kxed_domain_events_tables".to_owned()
    } else {
        format!("m20261208_000001_{}", tables.outbox)
    };
    let history_migration =
        crate::domain_events::store::history_migration::DomainEventsHistoryIndexMigration::new(
            tables.clone(),
        );
    vec![
        Box::new(DomainEventsTablesMigration {
            migration_name,
            tables,
        }),
        Box::new(history_migration),
    ]
}

struct DomainEventsTablesMigration {
    migration_name: String,
    tables: DomainEventTables,
}

impl MigrationName for DomainEventsTablesMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for DomainEventsTablesMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        create(db, dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        for table in [
            self.tables.watermark.as_str(),
            self.tables.inbox.as_str(),
            self.tables.outbox.as_str(),
        ] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

pub(super) fn specs(tables: &DomainEventTables) -> [Index<'_>; 5] {
    let [claim, owner, replay, history] = tables
        .outbox_indexes()
        .map(|(name, cols)| Index::new(&tables.outbox, name, cols));
    let [(name, cols)] = tables.inbox_indexes();
    [
        claim,
        owner,
        replay,
        history,
        Index::new(&tables.inbox, name, cols),
    ]
}

pub(super) async fn create(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &DomainEventTables,
) -> Result<(), DbErr> {
    crate::seaorm::sql::execute_statements(db, &create_statements(dialect, tables)).await?;
    indexes::repair(db, &specs(tables)).await
}

pub(super) async fn ensure_missing(
    db: &impl ConnectionTrait,
    indexes: &[Index<'_>],
) -> Result<(), DbErr> {
    if indexes::present(db, indexes).await? {
        return Ok(());
    }
    for index in indexes {
        let only = std::slice::from_ref(index);
        if !indexes::present(db, only).await? {
            indexes::ensure(db, only).await?;
        }
    }
    Ok(())
}

/// MySQL 与 TiDB 不支持 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联。
pub(crate) fn create_statements(dialect: SqlDialect, tables: &DomainEventTables) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let (id, options) = crate::seaorm::sql::snowflake_pk(dialect);
    let payload_col = if mysql {
        "payload_json MEDIUMTEXT NOT NULL"
    } else {
        "payload_json TEXT NOT NULL"
    };
    let outbox_uq_name = tables.outbox_event_id_unique();
    let outbox_unique = if mysql {
        format!(", UNIQUE KEY {outbox_uq_name} (event_id)")
    } else {
        ", UNIQUE (event_id)".to_owned()
    };
    let inbox_uq_name = tables.inbox_dedup_unique();
    let inbox_unique = if mysql {
        format!(", UNIQUE KEY {inbox_uq_name} (consumer_group, source_service, event_id)")
    } else {
        ", UNIQUE (consumer_group, source_service, event_id)".to_owned()
    };
    let indexes = specs(tables);
    let inline = |table: &str| -> String {
        indexes
            .iter()
            .filter(|index| mysql && index.table == table)
            .map(Index::inline)
            .collect()
    };
    let outbox = &tables.outbox;
    let inbox = &tables.inbox;
    let watermark = &tables.watermark;

    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {outbox} (\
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
            inline(outbox)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {inbox} (\
                {id}, \
                consumer_group VARCHAR(128) NOT NULL, \
                source_service VARCHAR(128) NOT NULL, \
                event_id VARCHAR(128) NOT NULL, \
                event_name VARCHAR(255) NOT NULL, \
                status VARCHAR(32) NOT NULL, \
                processed_at_ms BIGINT NOT NULL\
                {inbox_unique}{}\
            ){options}",
            inline(inbox)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {watermark} (\
                consumer_group VARCHAR(128) NOT NULL, \
                entity_key VARCHAR(255) NOT NULL, \
                schema_version INT NOT NULL, \
                source_updated_at_ms BIGINT NOT NULL, \
                updated_at_ms BIGINT NOT NULL, \
                PRIMARY KEY (consumer_group, entity_key)\
            ){options}"
        ),
    ];
    if !mysql {
        statements.extend(indexes.iter().map(Index::separate));
    }
    statements
}

pub(crate) fn probes(tables: &DomainEventTables) -> [String; 3] {
    [
        format!(
            "SELECT id, event_id, source_service, event_name, schema_version, idempotency_key, \
             partition_key, entity_key, payload_json, occurred_at_ms, source_updated_at_ms, \
             status, attempts, max_attempts, next_attempt_at_ms, lease_owner, lease_until_ms, \
             last_error, created_at_ms, sent_at_ms, request_id, traceparent FROM {} WHERE 1 = 0",
            tables.outbox
        ),
        format!(
            "SELECT id, consumer_group, source_service, event_id, event_name, status, \
             processed_at_ms FROM {} WHERE 1 = 0",
            tables.inbox
        ),
        format!(
            "SELECT consumer_group, entity_key, schema_version, source_updated_at_ms, \
             updated_at_ms FROM {} WHERE 1 = 0",
            tables.watermark
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::{create_statements, domain_events_migrations, DomainEventTables};
    use crate::seaorm::SqlDialect;

    #[test]
    fn mysql_inlines_indexes_while_other_dialects_emit_separate_statements() {
        let defaults = DomainEventTables::default();
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let stmts = create_statements(dialect, &defaults);
            assert_eq!(stmts.len(), 3, "{dialect:?}");
            assert!(stmts[0].contains("INDEX kxed_domain_outbox_claim"));
            assert!(stmts[0].contains("UNIQUE KEY kxed_domain_outbox_event_id_uq"));
            assert!(stmts[1].contains("UNIQUE KEY kxed_domain_inbox_dedup_uq"));
            assert!(!stmts.iter().any(|s| s.contains("CREATE INDEX")));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let stmts = create_statements(dialect, &defaults);
            assert_eq!(stmts.len(), 8, "{dialect:?}");
            assert!(stmts[3..]
                .iter()
                .all(|s| s.starts_with("CREATE INDEX IF NOT EXISTS")));
        }
        assert_eq!(domain_events_migrations().len(), 2);
    }

    #[test]
    fn custom_prefix_generates_prefixed_ddl_and_indexes() {
        let tables = DomainEventTables::with_prefix("acme").unwrap();
        let stmts = create_statements(SqlDialect::Sqlite, &tables);
        assert!(stmts[0].contains("CREATE TABLE IF NOT EXISTS acme_domain_outbox"));
        assert!(stmts[0].contains("request_id VARCHAR(128) NULL"));
        assert!(stmts[0].contains("traceparent VARCHAR(128) NULL"));
        assert!(stmts[1].contains("CREATE TABLE IF NOT EXISTS acme_domain_inbox"));
        assert!(stmts[2].contains("CREATE TABLE IF NOT EXISTS acme_domain_watermark"));
        assert!(stmts[3].contains("idx_acme_domain_outbox_claim ON acme_domain_outbox"));
        assert!(!stmts.iter().any(|s| s.contains("kxed_domain_")));
    }
}
