use super::SeaOrmAuditLog;
use crate::seaorm::audit::history::{
    AuditLogEntry, AuditLogQuery, AuditLogStore, AuditStoreFuture, AuditTables, LogLine,
    history_migrations_with, record_with,
};
use crate::seaorm::audit::{self, Actor, now, within_actor};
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
    assert!(
        !serde_json::to_value(&view).unwrap()["changes_pretty"]
            .as_str()
            .unwrap()
            .contains("plaintext")
    );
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
    assert!(
        subject_7
            .iter()
            .all(|(id, at)| id == "7" && at.starts_with("2026-01-01"))
    );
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

#[tokio::test]
async fn entries_sorted_supports_bidirectional_created_at_and_id_cursors() {
    use kxed_livecell::fly::ResourceErrorKind;
    use kxed_livecell::fly::ops::{AuditLogSort, AuditLogSortColumn};
    use kxed_livecell::fly::sdui::SortDirection;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let manager = SchemaManager::new(&db);
    for migration in Migrator::migrations() {
        migration.up(&manager).await.unwrap();
    }
    // 刻意制造 id 与 created_at 顺序不同、以及同秒不同 id；使用 SeaORM SQLite 写入同口径的 +00:00 RFC 3339 文本。
    for (id, subject_id, created_at) in [
        (10, "s1", "2026-02-01T10:00:00+00:00"),
        (20, "s2", "2026-02-01T10:00:00+00:00"),
        (30, "s3", "2026-02-01T09:00:00+00:00"),
        (40, "s4", "2026-02-01T11:00:00+00:00"),
    ] {
        db.execute_unprepared(&format!(
            "INSERT INTO kxed_audit_log (id, kind, subject, subject_id, tenant_id, action, changes, actor_type, actor_id, created_at) \
             VALUES ({id}, 'record', 'orders', '{subject_id}', '', 'update', '{{}}', 'user', 'alice', '{created_at}')"
        ))
        .await
        .unwrap();
    }
    let source = SeaOrmAuditLog::new(db);
    let filter = AuditLogFilter::default();

    // 1. created_at DESC（默认）：40(11:00) -> 20(10:00) -> 10(10:00) -> 30(09:00)
    let desc = AuditLogSort::new(AuditLogSortColumn::CreatedAt, SortDirection::Descending);
    let p1 = source
        .entries_sorted(&filter, Some(desc), None, 2)
        .await
        .unwrap();
    assert_eq!(p1.iter().map(|r| r.id).collect::<Vec<_>>(), [40, 20]);
    let c1 = format!("{}|{}", p1[1].created_at, p1[1].id);
    let p2 = source
        .entries_sorted(&filter, Some(desc), Some(&c1), 2)
        .await
        .unwrap();
    assert_eq!(p2.iter().map(|r| r.id).collect::<Vec<_>>(), [10, 30]);

    // 2. created_at ASC：30(09:00) -> 10(10:00) -> 20(10:00) -> 40(11:00)
    let asc = AuditLogSort::new(AuditLogSortColumn::CreatedAt, SortDirection::Ascending);
    let a1 = source
        .entries_sorted(&filter, Some(asc), None, 2)
        .await
        .unwrap();
    assert_eq!(a1.iter().map(|r| r.id).collect::<Vec<_>>(), [30, 10]);
    let ca1 = format!("{}|{}", a1[1].created_at, a1[1].id);
    let a2 = source
        .entries_sorted(&filter, Some(asc), Some(&ca1), 2)
        .await
        .unwrap();
    assert_eq!(a2.iter().map(|r| r.id).collect::<Vec<_>>(), [20, 40]);

    // 3. id ASC / DESC 与旧纯数字游标兼容、非法游标返回 Invalid。
    let id_asc = AuditLogSort::new(AuditLogSortColumn::Id, SortDirection::Ascending);
    let ia1 = source
        .entries_sorted(&filter, Some(id_asc), None, 2)
        .await
        .unwrap();
    assert_eq!(ia1.iter().map(|r| r.id).collect::<Vec<_>>(), [10, 20]);
    let ia2 = source
        .entries_sorted(&filter, Some(id_asc), Some("20"), 2)
        .await
        .unwrap();
    assert_eq!(ia2.iter().map(|r| r.id).collect::<Vec<_>>(), [30, 40]);

    let legacy = source
        .entries_sorted(&filter, Some(desc), Some("30"), 10)
        .await
        .unwrap();
    assert_eq!(legacy.iter().map(|r| r.id).collect::<Vec<_>>(), [20, 10]);

    let bad = source
        .entries_sorted(&filter, Some(desc), Some("not-a-cursor"), 10)
        .await
        .unwrap_err();
    assert_eq!(bad.kind(), ResourceErrorKind::Invalid);
}

#[tokio::test]
async fn record_with_subject_and_payload_filters_query_sqlite_accurately() {
    use crate::seaorm::audit::history::query_on;
    use crate::seaorm::audit::{
        AuditLogQuery, AuditPayloadFilter, AuditTables, record_with_subject,
    };

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let manager = SchemaManager::new(&db);
    for migration in Migrator::migrations() {
        migration.up(&manager).await.unwrap();
    }
    let actor = Actor::new("employee", "42").unwrap();
    within_actor(actor, async {
        record_with_subject(
            &db,
            "gamestore_sites",
            "site-100",
            "go_live",
            json!({"request_id": "req-1", "result": "succeeded", "site_id": 100}),
        )
        .await
        .unwrap();
        record_with_subject(
            &db,
            "gamestore_sites",
            "site-100",
            "update",
            json!({"request_id": "req-2", "result": "failed", "site_id": "100", "reason": "域名未验证"}),
        )
        .await
        .unwrap();
        record_with_subject(
            &db,
            "gamestore_media",
            "img-9",
            "upload",
            json!({"request_id": "req-3", "result": "succeeded"}),
        )
        .await
        .unwrap();
        record_with_subject(
            &db,
            "gamestore_rules",
            "rule-1",
            "refresh",
            json!({"request_id": "req-4", "result": "succeeded", "meta": {"env": "prod"}}),
        )
        .await
        .unwrap();
        // 超长 subject_id 必须在写入前拒绝
        let too_long = "x".repeat(256);
        assert!(record_with_subject(&db, "gamestore_sites", &too_long, "update", json!({}))
            .await
            .is_err());
    })
    .await;

    let tables = AuditTables::default();
    // 1. 按 exclude_subjects + payload_filters(result=succeeded, site_id IN [100] 或缺失) 下推
    let recent = query_on(
        &db,
        &tables,
        &AuditLogQuery {
            exclude_subjects: vec!["gamestore_media".to_owned()],
            payload_filters: vec![
                AuditPayloadFilter::eq("result", "succeeded"),
                AuditPayloadFilter::in_or_missing("site_id", ["100"]),
            ],
            order_by_created_at_desc: true,
            ..AuditLogQuery::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(recent.len(), 2);
    assert!(
        recent
            .iter()
            .any(|r| r.subject == "gamestore_sites" && r.subject_id == "site-100")
    );
    assert!(
        recent
            .iter()
            .any(|r| r.subject == "gamestore_rules" && r.subject_id == "rule-1")
    );

    // 2. 嵌套点分路径 + SeaOrmAuditLog request_id 筛选
    let nested = query_on(
        &db,
        &tables,
        &AuditLogQuery {
            payload_filters: vec![AuditPayloadFilter::eq("meta.env", "prod")],
            ..AuditLogQuery::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].subject_id, "rule-1");

    let source = SeaOrmAuditLog::new(db.clone());
    let by_req = source
        .entries(
            &AuditLogFilter {
                request_id: Some("req-2".to_owned()),
                ..AuditLogFilter::default()
            },
            None,
            10,
        )
        .await
        .unwrap();
    assert_eq!(by_req.len(), 1);
    assert_eq!(by_req[0].subject_id, "site-100");
    assert_eq!(by_req[0].action, "update");

    // 3. 非法 JSON 路径必须拒绝以防注入
    let injected = query_on(
        &db,
        &tables,
        &AuditLogQuery {
            payload_filters: vec![AuditPayloadFilter::eq("site_id') OR 1=1--", "1")],
            ..AuditLogQuery::default()
        },
    )
    .await;
    assert!(injected.is_err());
}
