//! Fly 操作审计日志页的 SeaORM / AuditLogStore 数据面：通过 [`AuditLogStore`] 读取审计日志，支持自定义 Store 与自定义 [`AuditTables`]。

use crate::seaorm::audit::history::{
    AuditLogEntry, AuditLogQuery, AuditLogStore, AuditTables, AuditTablesError, SqlAuditLogStore,
};
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_livecell::fly::ops::{AuditLogFilter, AuditLogRecord, AuditLogSource};
use kxed_livecell::fly::sdui::ComponentFuture;
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use std::sync::Arc;

/// 基于 [`AuditLogStore`] 的只读审计日志数据源（默认封装 [`SqlAuditLogStore`]）。
#[derive(Clone)]
pub struct SeaOrmAuditLog {
    store: Arc<dyn AuditLogStore>,
}

impl SeaOrmAuditLog {
    pub fn new(db: DatabaseConnection) -> Self {
        Self::with_tables(db, AuditTables::default())
    }

    /// 使用自定义 [`AuditTables`] 构造 SQL 审计日志数据源。
    pub fn with_tables(db: DatabaseConnection, tables: AuditTables) -> Self {
        Self::with_store(Arc::new(SqlAuditLogStore::new(db, tables)))
    }

    /// 按统一表前缀构造 SQL 审计日志数据源（如 `"app"` -> `app_audit_log`）。
    pub fn with_table_prefix(
        db: DatabaseConnection,
        prefix: &str,
    ) -> Result<Self, AuditTablesError> {
        Ok(Self::with_tables(db, AuditTables::with_prefix(prefix)?))
    }

    /// 注入自定义 [`AuditLogStore`] 实现。
    pub fn with_store(store: Arc<dyn AuditLogStore>) -> Self {
        Self { store }
    }

    pub(super) fn install_default(
        context: &kxed_core::plugin::PluginRun,
    ) -> kxed_core::plugin::PluginResult {
        if context
            .app_state()
            .get::<Arc<dyn AuditLogSource>>()
            .is_none()
        {
            if let Some(store) = context.app_state().get::<Arc<dyn AuditLogStore>>() {
                let src: Arc<dyn AuditLogSource> = Arc::new(Self::with_store((*store).clone()));
                context.provide(src)?;
                return Ok(());
            }
            if let Ok(conn) = context.require_state::<DatabaseConnection>() {
                let tables = context
                    .app_state()
                    .get::<AuditTables>()
                    .map(|tables| (*tables).clone())
                    .unwrap_or_default();
                let store: Arc<dyn AuditLogStore> =
                    Arc::new(SqlAuditLogStore::new((*conn).clone(), tables));
                if context
                    .app_state()
                    .get::<Arc<dyn AuditLogStore>>()
                    .is_none()
                {
                    context.provide(store.clone())?;
                }
                let src: Arc<dyn AuditLogSource> = Arc::new(Self::with_store(store));
                context.provide(src)?;
            }
        }
        Ok(())
    }
}

impl AuditLogSource for SeaOrmAuditLog {
    fn entries(
        &self,
        filter: &AuditLogFilter,
        before: Option<i64>,
        limit: usize,
    ) -> ComponentFuture<'_, Result<Vec<AuditLogRecord>, ResourceError>> {
        let query = AuditLogQuery {
            kind: filter.kind.clone(),
            exclude_kinds: filter.exclude_kinds.clone(),
            subject: filter.entity.clone(),
            subject_id: None,
            tenant_id: None,
            actor_id: filter.actor_id.clone(),
            before_id: before,
            limit: Some(limit as u64),
            order_by_created_at_desc: false,
        };
        Box::pin(async move {
            let rows = self
                .store
                .query(query)
                .await
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))?;
            Ok(rows.into_iter().map(convert).collect())
        })
    }

    fn entry(&self, id: i64) -> ComponentFuture<'_, Result<Option<AuditLogRecord>, ResourceError>> {
        Box::pin(async move {
            let found = self
                .store
                .find_by_id(id)
                .await
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))?;
            Ok(found.map(convert))
        })
    }
}

fn convert(entry: AuditLogEntry) -> AuditLogRecord {
    let created_at = entry
        .created_at
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| entry.created_at.to_string());
    AuditLogRecord {
        id: entry.id,
        kind: entry.kind,
        entity: entry.subject,
        subject_id: entry.subject_id,
        tenant_id: entry.tenant_id,
        action: entry.action,
        changes: entry.changes,
        actor_type: entry.actor_type,
        actor_id: entry.actor_id,
        created_at,
    }
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::SeaOrmAuditLog;
    use crate::seaorm::audit::history::{
        history_migrations_with, record_with, AuditLogEntry, AuditLogQuery, AuditLogStore,
        AuditStoreFuture, AuditTables, LogLine,
    };
    use crate::seaorm::audit::{self, now, within_actor, Actor};
    use crate::seaorm::sea_orm::{Database, DbErr};
    use crate::seaorm::sea_orm_migration::{MigratorTrait, SchemaManager};
    use kxed_livecell::fly::ops::{AuditLogFilter, AuditLogSource};
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    struct Migrator;

    #[async_trait::async_trait]
    impl MigratorTrait for Migrator {
        fn migrations() -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
            audit::history_migrations()
        }
    }

    #[tokio::test]
    async fn queries_filters_paginates_and_preserves_redacted_changes_from_kxed_audit_log() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let manager = SchemaManager::new(&db);
        for migration in Migrator::migrations() {
            migration.up(&manager).await.unwrap();
        }

        let alice = Actor::new("web", "alice").unwrap();
        let bob = Actor::new("web", "bob").unwrap();

        within_actor(alice.clone(), async {
            audit::record(&db, "kxed_features", "enable", json!({"feature": "beta"}))
                .await
                .unwrap();
            audit::record(
                &db,
                "users",
                "update",
                json!({
                    "before": {"name": "old"},
                    "after": {"name": "new"},
                    "redacted": ["password_hash", "totp_secret"]
                }),
            )
            .await
            .unwrap();
        })
        .await;
        within_actor(bob, async {
            audit::record(&db, "orders", "cancel", json!({"order_id": 99}))
                .await
                .unwrap();
        })
        .await;

        let source = SeaOrmAuditLog::new(db);

        // 游标分页：共 3 条，每页 2 条，按 id 降序
        let page1 = source
            .entries(&AuditLogFilter::default(), None, 2)
            .await
            .unwrap();
        assert_eq!(page1.len(), 2);
        assert_eq!(page1[0].entity, "orders");
        assert_eq!(page1[1].entity, "users");
        assert!(page1[0].id > page1[1].id);

        let page2 = source
            .entries(&AuditLogFilter::default(), Some(page1[1].id), 2)
            .await
            .unwrap();
        assert_eq!(page2.len(), 1);
        assert_eq!(page2[0].entity, "kxed_features");

        // 按 kind / entity / actor_id 筛选
        let filtered = source
            .entries(
                &AuditLogFilter {
                    kind: Some("record".to_owned()),
                    entity: Some("users".to_owned()),
                    actor_id: Some("alice".to_owned()),
                    ..AuditLogFilter::default()
                },
                None,
                10,
            )
            .await
            .unwrap();
        assert_eq!(filtered.len(), 1);

        // 按 exclude_kinds 排除指定类型（模拟默认隐藏 authz_decision）
        let excluded = source
            .entries(
                &AuditLogFilter {
                    exclude_kinds: vec!["record".to_owned()],
                    ..AuditLogFilter::default()
                },
                None,
                10,
            )
            .await
            .unwrap();
        assert!(
            excluded.iter().all(|row| row.kind != "record"),
            "exclude_kinds must filter out excluded kinds"
        );
        let found = source.entry(filtered[0].id).await.unwrap().unwrap();
        let view = crate::livecell::procedures::ops::audit_log::view(&found);
        assert_eq!(
            serde_json::to_value(&view).unwrap()["redacted_summary"],
            json!("password_hash, totp_secret")
        );
        assert!(!serde_json::to_value(&view).unwrap()["changes_pretty"]
            .as_str()
            .unwrap()
            .contains("plaintext"));
    }

    #[tokio::test]
    async fn seaorm_audit_log_reads_from_custom_table_prefix() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let tables = AuditTables::with_prefix("corp").unwrap();
        let manager = SchemaManager::new(&db);
        for migration in history_migrations_with(tables.clone()) {
            migration.up(&manager).await.unwrap();
        }
        let actor = Actor::new("web", "ops").unwrap();
        within_actor(actor, async {
            record_with(&db, &tables, "billing", "adjust", json!({"delta": 5}))
                .await
                .unwrap();
        })
        .await;

        let source = SeaOrmAuditLog::with_table_prefix(db, "corp").unwrap();
        let entries = source
            .entries(&AuditLogFilter::default(), None, 10)
            .await
            .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entity, "billing");
        assert_eq!(entries[0].changes, json!({"delta": 5}));
        assert!(source.entry(entries[0].id).await.unwrap().is_some());
    }

    #[derive(Default)]
    struct StubStore(Mutex<Vec<AuditLogEntry>>);

    impl AuditLogStore for StubStore {
        fn write(&self, line: LogLine<'_>) -> AuditStoreFuture<'_, Result<(), DbErr>> {
            let mut guard = self.0.lock().unwrap();
            let id = (guard.len() as i64) + 1;
            guard.push(AuditLogEntry {
                id,
                kind: line.kind.to_owned(),
                subject: line.subject.to_owned(),
                subject_id: line.subject_id.to_owned(),
                tenant_id: None,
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
            _query: AuditLogQuery,
        ) -> AuditStoreFuture<'_, Result<Vec<AuditLogEntry>, DbErr>> {
            let rows = self.0.lock().unwrap().clone();
            Box::pin(async move { Ok(rows) })
        }

        fn find_by_id(
            &self,
            id: i64,
        ) -> AuditStoreFuture<'_, Result<Option<AuditLogEntry>, DbErr>> {
            let found = self
                .0
                .lock()
                .unwrap()
                .iter()
                .find(|entry| entry.id == id)
                .cloned();
            Box::pin(async move { Ok(found) })
        }
    }

    #[tokio::test]
    async fn seaorm_audit_log_wraps_custom_audit_log_store() {
        let store = Arc::new(StubStore::default());
        let actor = Actor::new("web", "alice").unwrap();
        store
            .write(LogLine {
                kind: "record",
                subject: "custom",
                subject_id: "1",
                tenant_id: "",
                action: "ping",
                changes: json!({"ok": true}),
                actor: &actor,
            })
            .await
            .unwrap();

        let source = SeaOrmAuditLog::with_store(store);
        let rows = source
            .entries(&AuditLogFilter::default(), None, 10)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].entity, "custom");
        assert_eq!(source.entry(1).await.unwrap().unwrap().action, "ping");
    }
}
