//! 公开审计日志存储抽象 [`AuditLogStore`] 与默认 SeaORM 实现 [`SqlAuditLogStore`]。

use super::read::{find_by_id_on, query_on, AuditLogEntry, AuditLogQuery};
use super::tables::{AuditTables, AuditTablesError};
use super::write::{probe_table, write_log_to, write_logs_to, LogLine};
use sea_orm::{DatabaseConnection, DbErr};
use std::future::Future;
use std::pin::Pin;

/// [`AuditLogStore`] 异步方法返回的装箱 Future。
pub type AuditStoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 审计日志存储契约：覆盖写入一行 [`LogLine`]、按条件查询与按主键 `id` 查询。
pub trait AuditLogStore: Send + Sync {
    /// 写入一行审计日志。
    fn write(&self, line: LogLine<'_>) -> AuditStoreFuture<'_, Result<(), DbErr>>;

    /// 批量写入多行审计日志；默认实现逐条委托给 [`Self::write`]，SQL 实现覆盖为单条多行 `INSERT`。
    fn write_batch<'a>(
        &'a self,
        lines: &'a [LogLine<'a>],
    ) -> AuditStoreFuture<'a, Result<(), DbErr>> {
        Box::pin(async move {
            for line in lines {
                self.write(LogLine {
                    kind: line.kind,
                    subject: line.subject,
                    subject_id: line.subject_id,
                    tenant_id: line.tenant_id,
                    action: line.action,
                    changes: line.changes.clone(),
                    actor: line.actor,
                })
                .await?;
            }
            Ok(())
        })
    }

    /// 按条件查询审计日志。
    fn query(
        &self,
        query: AuditLogQuery,
    ) -> AuditStoreFuture<'_, Result<Vec<AuditLogEntry>, DbErr>>;

    /// 按主键 `id` 查询单条审计日志。
    fn find_by_id(&self, id: i64) -> AuditStoreFuture<'_, Result<Option<AuditLogEntry>, DbErr>>;

    /// 启动阶段探测底层存储可用性；自定义非 SQL 实现可沿用默认无操作实现。
    fn probe(&self) -> AuditStoreFuture<'_, Result<(), DbErr>> {
        Box::pin(async { Ok(()) })
    }
}

/// 基于 SeaORM 连接与可配 [`AuditTables`] 的默认 [`AuditLogStore`] 实现。
#[derive(Clone, Debug)]
pub struct SqlAuditLogStore {
    db: DatabaseConnection,
    tables: AuditTables,
}

impl SqlAuditLogStore {
    pub fn new(db: DatabaseConnection, tables: AuditTables) -> Self {
        Self { db, tables }
    }

    #[allow(dead_code)]
    pub fn with_default_tables(db: DatabaseConnection) -> Self {
        Self::new(db, AuditTables::default())
    }

    #[allow(dead_code)]
    pub fn with_table_prefix(
        db: DatabaseConnection,
        prefix: &str,
    ) -> Result<Self, AuditTablesError> {
        Ok(Self::new(db, AuditTables::with_prefix(prefix)?))
    }

    #[allow(dead_code)]
    pub fn tables(&self) -> &AuditTables {
        &self.tables
    }

    #[allow(dead_code)]
    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }
}

impl AuditLogStore for SqlAuditLogStore {
    fn write(&self, line: LogLine<'_>) -> AuditStoreFuture<'_, Result<(), DbErr>> {
        let kind = line.kind.to_owned();
        let subject = line.subject.to_owned();
        let subject_id = line.subject_id.to_owned();
        let tenant_id = line.tenant_id.to_owned();
        let action = line.action.to_owned();
        let changes = line.changes;
        let actor = line.actor.clone();
        Box::pin(async move {
            let owned = LogLine {
                kind: &kind,
                subject: &subject,
                subject_id: &subject_id,
                tenant_id: &tenant_id,
                action: &action,
                changes,
                actor: &actor,
            };
            write_log_to(&self.db, &self.tables, owned).await
        })
    }

    fn write_batch<'a>(
        &'a self,
        lines: &'a [LogLine<'a>],
    ) -> AuditStoreFuture<'a, Result<(), DbErr>> {
        Box::pin(async move { write_logs_to(&self.db, &self.tables, lines).await })
    }

    fn query(
        &self,
        query: AuditLogQuery,
    ) -> AuditStoreFuture<'_, Result<Vec<AuditLogEntry>, DbErr>> {
        Box::pin(async move { query_on(&self.db, &self.tables, &query).await })
    }

    fn find_by_id(&self, id: i64) -> AuditStoreFuture<'_, Result<Option<AuditLogEntry>, DbErr>> {
        Box::pin(async move { find_by_id_on(&self.db, &self.tables, id).await })
    }

    fn probe(&self) -> AuditStoreFuture<'_, Result<(), DbErr>> {
        Box::pin(async move { probe_table(&self.db, &self.tables).await })
    }
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::*;
    use crate::seaorm::audit::history::{append_only, table, KIND_RECORD};
    use crate::seaorm::audit::now;
    use kxed_core::audit::{Actor, SqlDialect};
    use sea_orm::{ConnectionTrait, Database};
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn sql_audit_log_store_supports_custom_table_prefix_and_append_only_triggers() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let tables = AuditTables::with_prefix("acme").unwrap();
        assert_eq!(tables.audit_log, "acme_audit_log");

        let store = SqlAuditLogStore::new(db.clone(), tables.clone());
        assert!(store.probe().await.is_err());

        table::create_with(&db, SqlDialect::Sqlite, &tables)
            .await
            .unwrap();
        append_only::create_with(&db, SqlDialect::Sqlite, &tables)
            .await
            .unwrap();
        store.probe().await.unwrap();

        let alice = Actor::new("web", "alice").unwrap();
        store
            .write(LogLine {
                kind: KIND_RECORD,
                subject: "orders",
                subject_id: "ord_1",
                tenant_id: "t1",
                action: "cancel",
                changes: json!({"reason": "timeout"}),
                actor: &alice,
            })
            .await
            .unwrap();

        let entries = store
            .query(AuditLogQuery {
                kind: Some(KIND_RECORD.to_owned()),
                subjects: vec!["orders".to_owned()],
                actors: vec![crate::seaorm::audit::AuditLogActor {
                    actor_type: None,
                    actor_id: "alice".to_owned(),
                }],
                ..AuditLogQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].subject_id, "ord_1");
        assert_eq!(entries[0].tenant_id.as_deref(), Some("t1"));
        assert_eq!(entries[0].changes, json!({"reason": "timeout"}));

        let by_id = store.find_by_id(entries[0].id).await.unwrap().unwrap();
        assert_eq!(by_id.id, entries[0].id);

        // 自定义表上的只追加触发器同样阻止 UPDATE 与 DELETE
        let update_err = db
            .execute_unprepared("UPDATE acme_audit_log SET action = 'tampered'")
            .await;
        assert!(update_err.is_err());
        let delete_err = db.execute_unprepared("DELETE FROM acme_audit_log").await;
        assert!(delete_err.is_err());
    }

    #[derive(Default)]
    struct MemoryAuditLogStore {
        entries: Mutex<Vec<AuditLogEntry>>,
    }

    impl AuditLogStore for MemoryAuditLogStore {
        fn write(&self, line: LogLine<'_>) -> AuditStoreFuture<'_, Result<(), DbErr>> {
            let mut guard = self.entries.lock().unwrap();
            let id = (guard.len() as i64) + 1;
            guard.push(AuditLogEntry {
                id,
                kind: line.kind.to_owned(),
                subject: line.subject.to_owned(),
                subject_id: line.subject_id.to_owned(),
                tenant_id: Some(line.tenant_id.to_owned()).filter(|s| !s.is_empty()),
                action: line.action.to_owned(),
                changes: line.changes,
                actor_type: line.actor.actor_type().to_owned(),
                actor_id: line.actor.id().map(str::to_owned),
                created_at: now(),
            });
            Box::pin(async { Ok(()) })
        }

        fn query(
            &self,
            query: AuditLogQuery,
        ) -> AuditStoreFuture<'_, Result<Vec<AuditLogEntry>, DbErr>> {
            let mut rows: Vec<AuditLogEntry> = self
                .entries
                .lock()
                .unwrap()
                .iter()
                .filter(|entry| {
                    query.kind.as_deref().is_none_or(|kind| entry.kind == kind)
                        && (query.subjects.is_empty() || query.subjects.contains(&entry.subject))
                })
                .cloned()
                .collect();
            rows.sort_by_key(|entry| std::cmp::Reverse(entry.id));
            Box::pin(async move { Ok(rows) })
        }

        fn find_by_id(
            &self,
            id: i64,
        ) -> AuditStoreFuture<'_, Result<Option<AuditLogEntry>, DbErr>> {
            let found = self
                .entries
                .lock()
                .unwrap()
                .iter()
                .find(|entry| entry.id == id)
                .cloned();
            Box::pin(async move { Ok(found) })
        }
    }

    #[tokio::test]
    async fn custom_audit_log_store_trait_object_works_without_sql() {
        let store: Arc<dyn AuditLogStore> = Arc::new(MemoryAuditLogStore::default());
        store.probe().await.unwrap();
        let actor = Actor::new("api", "bot-1").unwrap();
        store
            .write(LogLine {
                kind: KIND_RECORD,
                subject: "jobs",
                subject_id: "j-42",
                tenant_id: "",
                action: "retry",
                changes: json!({"attempt": 2}),
                actor: &actor,
            })
            .await
            .unwrap();
        let found = store
            .query(AuditLogQuery {
                subjects: vec!["jobs".to_owned()],
                ..AuditLogQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].action, "retry");
        assert_eq!(store.find_by_id(found[0].id).await.unwrap().unwrap().id, 1);
    }
}
