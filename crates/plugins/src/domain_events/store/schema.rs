pub(super) use super::comments::ensure_comments;
use super::comments::{self, DomainEventsCommentsMigration, create_statements};
pub use crate::domain_events::tables::{
    DOMAIN_INBOX_TABLE, DOMAIN_OUTBOX_TABLE, DOMAIN_WATERMARK_TABLE, DomainEventTables,
};
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::sql::indexes::{self, Index};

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
    let partition_migration =
        crate::domain_events::store::partition_migration::DomainEventsPartitionIndexMigration::new(
            tables.clone(),
        );
    let comments_migration = DomainEventsCommentsMigration::new(tables.clone());
    vec![
        Box::new(DomainEventsTablesMigration {
            migration_name,
            tables,
        }),
        Box::new(history_migration),
        Box::new(partition_migration),
        Box::new(comments_migration),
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

pub(super) fn specs(tables: &DomainEventTables) -> [Index<'_>; 6] {
    let index_comments = [
        "按状态与到期时刻扫描可投递事件",
        "按租约持有者查询该实例正在处理的事件",
        "按事件名与发生时刻重放尚未处理完的事件",
        "按事件名与发生时刻查询历史事件",
        "按状态与顺序键定位同键最早未完成事件",
    ];
    let [claim, owner, replay, history, partition] = tables
        .outbox_indexes()
        .map(|(name, cols)| Index::new(&tables.outbox, name, cols));
    let [(name, cols)] = tables.inbox_indexes();
    [
        claim.with_comment(index_comments[0]),
        owner.with_comment(index_comments[1]),
        replay.with_comment(index_comments[2]),
        history.with_comment(index_comments[3]),
        partition.with_comment(index_comments[4]),
        Index::new(&tables.inbox, name, cols).with_comment("按消费组与处理时刻清理过期幂等记录"),
    ]
}

pub(super) async fn create(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &DomainEventTables,
) -> Result<(), DbErr> {
    crate::seaorm::sql::execute_statements(db, &create_statements(dialect, tables)).await?;
    indexes::repair(db, &specs(tables)).await?;
    comments::ensure_comments(db, dialect, tables).await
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
    use super::comments::create_statements;
    use super::{DomainEventTables, domain_events_migrations};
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
            assert!(stmts[0].contains("COMMENT = '领域事件事务 Outbox"));
            assert!(stmts[0].contains("COMMENT '事件唯一编号"));
            assert!(stmts[1].contains("COMMENT '按消费组与处理时刻清理过期幂等记录'"));
            assert!(!stmts.iter().any(|s| s.contains("CREATE INDEX")));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let stmts = create_statements(dialect, &defaults);
            assert_eq!(stmts.len(), 9, "{dialect:?}");
            assert!(!stmts.iter().any(|s| s.contains("COMMENT")));
            assert!(
                stmts[3..]
                    .iter()
                    .all(|s| s.starts_with("CREATE INDEX IF NOT EXISTS"))
            );
        }
        assert_eq!(domain_events_migrations().len(), 4);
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
