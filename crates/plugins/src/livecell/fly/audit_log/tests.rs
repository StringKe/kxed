use super::SeaOrmAuditLog;
use crate::seaorm::audit::history::{
    history_migrations_with, record_with, AuditLogEntry, AuditLogQuery, AuditLogStore,
    AuditStoreFuture, AuditTables, LogLine,
};
use crate::seaorm::audit::{self, now, within_actor, Actor};
use crate::seaorm::sea_orm::{ConnectionTrait, Database, DbErr};
use crate::seaorm::sea_orm_migration::{MigratorTrait, SchemaManager};
use kxed_livecell::fly::ops::{AuditActorMatch, AuditLogFilter, AuditLogSource};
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

    // 对象取任一；操作者按「类型:id」同时约束类型与 id，裸 id 只约束 id
    let count = |entities: &[&str], actor: &str| {
        let filter = AuditLogFilter {
            kind: Some("record".to_owned()),
            entities: entities.iter().map(|entity| (*entity).to_owned()).collect(),
            actors: AuditActorMatch::candidates(actor),
            ..AuditLogFilter::default()
        };
        let source = &source;
        async move { source.entries(&filter, None, 10).await.unwrap().len() }
    };
    assert_eq!(count(&["users", "orders"], "").await, 2);
    assert_eq!(count(&["users", "orders"], "web:alice").await, 1);
    assert_eq!(count(&["users", "orders"], "alice").await, 1);
    assert_eq!(count(&["users", "orders"], "api:alice").await, 0);
    assert_eq!(count(&[], "web:bob").await, 1);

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
    let users = AuditLogFilter {
        entities: vec!["users".to_owned()],
        ..AuditLogFilter::default()
    };
    let users = source.entries(&users, None, 10).await.unwrap();
    let found = source.entry(users[0].id).await.unwrap().unwrap();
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
async fn filters_by_subject_id_and_half_open_created_at_range() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let manager = SchemaManager::new(&db);
    for migration in Migrator::migrations() {
        migration.up(&manager).await.unwrap();
    }
    // SQLite 存 RFC 3339 文本：整秒边界和带毫秒的行混排，验证文本比较下的半开区间。
    for (subject_id, created_at) in [
        ("7", "2026-01-01T00:00:00+00:00"),
        ("7", "2026-01-01T23:59:59.999+00:00"),
        ("7", "2026-01-02T00:00:00+00:00"),
        ("8", "2026-01-01T12:00:00.5+00:00"),
    ] {
        db.execute_unprepared(&format!(
            "INSERT INTO kxed_audit_log (kind, subject, subject_id, tenant_id, action, changes, actor_type, actor_id, created_at) \
             VALUES ('record', 'orders', '{subject_id}', '', 'update', '{{}}', 'user', 'alice', '{created_at}')"
        ))
        .await
        .unwrap();
    }
    let source = SeaOrmAuditLog::new(db);
    let day = |subject_id: Option<&str>| AuditLogFilter {
        subject_id: subject_id.map(str::to_owned),
        created_from: Some("2026-01-01T00:00:00Z".to_owned()),
        created_to: Some("2026-01-02T00:00:00Z".to_owned()),
        ..AuditLogFilter::default()
    };
    let times = |rows: Vec<kxed_livecell::fly::ops::AuditLogRecord>| {
        rows.into_iter()
            .map(|row| (row.subject_id, row.created_at))
            .collect::<Vec<_>>()
    };
    let subject_7 = times(source.entries(&day(Some("7")), None, 10).await.unwrap());
    assert_eq!(subject_7.len(), 2, "{subject_7:?}");
    assert!(subject_7
        .iter()
        .all(|(id, at)| id == "7" && at.starts_with("2026-01-01")));
    assert_eq!(source.entries(&day(None), None, 10).await.unwrap().len(), 3);

    let bad = AuditLogFilter {
        created_from: Some("2026-01-01".to_owned()),
        ..AuditLogFilter::default()
    };
    assert!(source.entries(&bad, None, 10).await.is_err());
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

    fn find_by_id(&self, id: i64) -> AuditStoreFuture<'_, Result<Option<AuditLogEntry>, DbErr>> {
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
