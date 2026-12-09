//! Fly 操作审计日志页的 SeaORM 数据面：直接读取框架已有 `kxed_audit_log` 表，不另建重复审计表。

use crate::seaorm::audit::history::row;
use crate::seaorm::sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
};
use kxed_livecell::fly::ops::{AuditLogFilter, AuditLogRecord, AuditLogSource};
use kxed_livecell::fly::sdui::ComponentFuture;
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use serde_json::Value;

/// 直接查询 `kxed_audit_log` 表的只读数据源。
#[derive(Clone)]
pub struct SeaOrmAuditLog {
    db: DatabaseConnection,
}

impl SeaOrmAuditLog {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    pub(super) fn install_default(
        context: &kxed_core::plugin::PluginRun,
    ) -> kxed_core::plugin::PluginResult {
        if context
            .app_state()
            .get::<std::sync::Arc<dyn AuditLogSource>>()
            .is_none()
        {
            if let Ok(conn) = context.require_state::<DatabaseConnection>() {
                let src: std::sync::Arc<dyn AuditLogSource> =
                    std::sync::Arc::new(Self::new((*conn).clone()));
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
        let filter = filter.clone();
        Box::pin(async move {
            let mut query = row::Entity::find();
            if let Some(kind) = filter.kind.as_deref().filter(|value| !value.is_empty()) {
                query = query.filter(row::Column::Kind.eq(kind));
            } else if !filter.exclude_kinds.is_empty() {
                query = query.filter(row::Column::Kind.is_not_in(filter.exclude_kinds.clone()));
            }
            if let Some(entity) = filter.entity.as_deref().filter(|value| !value.is_empty()) {
                query = query.filter(row::Column::Subject.eq(entity));
            }
            if let Some(actor_id) = filter.actor_id.as_deref().filter(|value| !value.is_empty()) {
                query = query.filter(row::Column::ActorId.eq(actor_id));
            }
            if let Some(cursor) = before {
                query = query.filter(row::Column::Id.lt(cursor));
            }
            let rows = query
                .order_by_desc(row::Column::Id)
                .limit(limit as u64)
                .all(&self.db)
                .await
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))?;
            Ok(rows.into_iter().map(convert).collect())
        })
    }

    fn entry(&self, id: i64) -> ComponentFuture<'_, Result<Option<AuditLogRecord>, ResourceError>> {
        Box::pin(async move {
            let found = row::Entity::find_by_id(id)
                .one(&self.db)
                .await
                .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))?;
            Ok(found.map(convert))
        })
    }
}

fn convert(model: row::Model) -> AuditLogRecord {
    let changes = serde_json::from_str(&model.changes).unwrap_or(Value::String(model.changes));
    let present = |value: String| Some(value).filter(|value| !value.is_empty());
    let created_at = model
        .created_at
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| model.created_at.to_string());
    AuditLogRecord {
        id: model.id,
        kind: model.kind,
        entity: model.subject,
        subject_id: model.subject_id,
        tenant_id: present(model.tenant_id),
        action: model.action,
        changes,
        actor_type: model.actor_type,
        actor_id: present(model.actor_id),
        created_at,
    }
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::SeaOrmAuditLog;
    use crate::seaorm::audit::{self, within_actor, Actor};
    use crate::seaorm::sea_orm::Database;
    use crate::seaorm::sea_orm_migration::{MigratorTrait, SchemaManager};
    use kxed_livecell::fly::ops::{AuditLogFilter, AuditLogSource};
    use serde_json::json;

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
}
