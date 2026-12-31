use super::*;
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

fn sample_record(id: i64, entity: &str, subject_id: &str) -> AuditLogRecord {
    AuditLogRecord {
        id,
        kind: "authz_change".to_owned(),
        entity: entity.to_owned(),
        subject_id: subject_id.to_owned(),
        tenant_id: Some("default".to_owned()),
        action: "edge_granted".to_owned(),
        changes: Value::Null,
        actor_type: "user".to_owned(),
        actor_id: Some("23".to_owned()),
        created_at: "2026-12-09T16:26:05.142Z".to_owned(),
    }
}

/// 对比表换上登记过的键名（任意层级），原始记录保留原键名。
#[test]
fn registered_change_keys_are_shown_with_their_labels() {
    let mut record = sample_record(1, "Employee", "7");
    record.changes =
        serde_json::json!({"change_kind": "grant", "edge": {"actor_type": "user"}, "note": "x"});
    let presenter = AuditLogPresenter::new()
        .change_key_labels([("change_kind", "变更类型"), ("actor_type", "操作者类型")]);
    let view = view_with_names(
        &record,
        &ResolvedActors::default(),
        Some(&presenter),
        &HashMap::new(),
    );
    let fields: Vec<&str> = view
        .change_rows
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["field"].as_str())
        .collect();
    for field in ["变更类型", "edge.操作者类型", "note"] {
        assert!(fields.contains(&field), "{fields:?}");
    }
    let raw: Value = serde_json::from_str(&view.changes_pretty).unwrap();
    assert_eq!(raw, record.changes);
    assert_eq!(view.changes, record.changes);
}

#[tokio::test]
async fn presenter_resolves_entity_and_subject_labels_in_single_deduplicated_batch() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);
    let presenter = AuditLogPresenter::new()
        .entity_label("Employee", "员工")
        .entity_label("Group", "权限组")
        .action_label("edge_granted", "授权生效")
        .action_labels([("force_logout", "强制下线")])
        .with_subject_resolver(move |pairs| {
            let calls_ref = Arc::clone(&calls_ref);
            async move {
                calls_ref.fetch_add(1, Ordering::SeqCst);
                let mut out = HashMap::new();
                for (entity, subject_id) in pairs {
                    match (entity.as_str(), subject_id.as_str()) {
                        ("Employee", "Employee::\"5\"") => {
                            out.insert((entity, subject_id), "张三".to_owned());
                        }
                        ("Group", "Group::\"media_ops\"") => {
                            out.insert((entity, subject_id), "媒体运营组".to_owned());
                        }
                        _ => {}
                    }
                }
                out
            }
        });

    let rows = vec![
        sample_record(1, "Employee", "Employee::\"5\""),
        sample_record(2, "Employee", "Employee::\"5\""),
        sample_record(3, "Group", "Group::\"media_ops\""),
        sample_record(4, "Group", "Group::\"unknown\""),
    ];
    let subject_names = resolve_subject_names(Some(&presenter), &rows).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let v1 = view_with_names(
        &rows[0],
        &ResolvedActors::default(),
        Some(&presenter),
        &subject_names,
    );
    assert_eq!(v1.entity, "Employee");
    assert_eq!(v1.entity_label.as_deref(), Some("员工"));
    assert_eq!(v1.action, "edge_granted");
    assert_eq!(v1.action_label.as_deref(), Some("授权生效"));
    assert_eq!(v1.subject_id, "Employee::\"5\"");
    assert_eq!(v1.subject_label, "张三");

    let v3 = view_with_names(
        &rows[2],
        &ResolvedActors::default(),
        Some(&presenter),
        &subject_names,
    );
    assert_eq!(v3.entity_label.as_deref(), Some("权限组"));
    assert_eq!(v3.subject_label, "媒体运营组");

    let v4 = view_with_names(
        &rows[3],
        &ResolvedActors::default(),
        Some(&presenter),
        &subject_names,
    );
    assert_eq!(v4.subject_label, "Group::\"unknown\"");
}

#[tokio::test]
async fn presenter_resolves_actors_entity_actions_request_id_and_extra_columns() {
    use kxed_livecell::fly::ops::AuditLogExtraColumn;
    use kxed_livecell::sdui::Color;

    let actor_calls = Arc::new(AtomicUsize::new(0));
    let actor_calls_ref = Arc::clone(&actor_calls);
    let presenter = AuditLogPresenter::new()
        .action_label("publish", "通用发布")
        .action_label_for("gamestore_banners", "publish", "Banner 上线")
        .with_action_label_resolver(|entity, action| {
            (entity == "gamestore_sites" && action == "go_live").then(|| "站点上线".to_owned())
        })
        .with_actor_resolver(move |pairs| {
            let actor_calls_ref = Arc::clone(&actor_calls_ref);
            async move {
                actor_calls_ref.fetch_add(1, Ordering::SeqCst);
                let mut out = HashMap::new();
                for (actor_type, actor_id) in pairs {
                    if actor_type == "employee" && actor_id == "42" {
                        out.insert((actor_type, actor_id), "王小明".to_owned());
                    }
                }
                out
            }
        })
        .with_extra_column(
            AuditLogExtraColumn::badge("result", "结果")
                .labels([("succeeded", "成功"), ("failed", "失败")])
                .colors([("succeeded", Color::Success), ("failed", Color::Danger)]),
        )
        .with_extra_column(AuditLogExtraColumn::text("reason", "失败原因"));

    let mut r1 = sample_record(1, "gamestore_banners", "b-1");
    r1.action = "publish".to_owned();
    r1.actor_type = "employee".to_owned();
    r1.actor_id = Some("42".to_owned());
    r1.changes =
        serde_json::json!({"request_id": "req-99", "result": "failed", "reason": "图尺寸不符"});

    let mut r2 = sample_record(2, "gamestore_sites", "s-1");
    r2.action = "go_live".to_owned();
    r2.actor_type = "employee".to_owned();
    r2.actor_id = Some("42".to_owned());
    r2.changes = serde_json::json!({"request_id": 1001, "result": "succeeded"});

    let ctx = AppCtx::new(kxed_core::plugin::AppState::default());
    let rows = vec![r1, r2];
    let resolved = resolve_actor_names(&ctx, Some(&presenter), &rows).await;
    assert_eq!(actor_calls.load(Ordering::SeqCst), 1);

    let v1 = view_with_names(&rows[0], &resolved, Some(&presenter), &HashMap::new());
    assert_eq!(v1.actor, "employee:42");
    assert_eq!(v1.actor_label, "王小明");
    assert_eq!(v1.action_label.as_deref(), Some("Banner 上线"));
    assert_eq!(v1.request_id.as_deref(), Some("req-99"));
    assert_eq!(v1.extras.get("result").map(String::as_str), Some("failed"));
    assert_eq!(
        v1.extras.get("reason").map(String::as_str),
        Some("图尺寸不符")
    );

    let v2 = view_with_names(&rows[1], &resolved, Some(&presenter), &HashMap::new());
    assert_eq!(v2.action_label.as_deref(), Some("站点上线"));
    assert_eq!(v2.request_id.as_deref(), Some("1001"));
    assert_eq!(
        v2.extras.get("result").map(String::as_str),
        Some("succeeded")
    );
    assert!(!v2.extras.contains_key("reason"));
}

#[test]
fn date_filters_become_utc_day_bounds_and_reject_other_shapes() {
    let input = |date: &str| ListInput {
        filters: [(
            "created_at_to".to_owned(),
            FilterValue::Text(date.to_owned()),
        )]
        .into(),
        ..ListInput::default()
    };
    // 不在页面上下文里时 viewer 时区回退 UTC：上界是次日零点。
    assert_eq!(
        day_bound(&input("2026-01-01"), "created_at_to", |range| range
            .end_iso())
        .unwrap(),
        Some("2026-01-02T00:00:00Z".to_owned())
    );
    assert_eq!(
        day_bound(&ListInput::default(), "created_at_to", |range| range
            .end_iso())
        .unwrap(),
        None
    );
    assert!(
        day_bound(&input("2026-13-40"), "created_at_to", |range| range
            .end_iso())
        .is_err()
    );
}

#[test]
fn effective_per_page_defaults_to_25_and_clamps_to_bounds() {
    assert_eq!(effective_per_page(None), 25);
    assert_eq!(effective_per_page(Some(0)), 1);
    assert_eq!(effective_per_page(Some(10)), 10);
    assert_eq!(effective_per_page(Some(100)), 100);
    assert_eq!(effective_per_page(Some(500)), 100);
}

#[test]
fn source_returns_error_when_nothing_is_registered() {
    let ctx = AppCtx::new(kxed_core::plugin::AppState::default());
    let err = source(&ctx)
        .err()
        .expect("missing audit log source must fail");
    assert_eq!(
        err.internal_cause(),
        Some("the audit log source is not registered")
    );
}

#[test]
fn parse_sort_defaults_to_created_at_desc_and_rejects_unknown_columns() {
    use kxed_runtime::procedure::SortDirection;

    assert_eq!(parse_sort(&[]).unwrap(), AuditLogSort::default());
    assert_eq!(
        parse_sort(&[SortKey {
            column: "created_at".to_owned(),
            direction: SortDirection::Ascending,
        }])
        .unwrap(),
        AuditLogSort::new(AuditLogSortColumn::CreatedAt, SortDirection::Ascending)
    );
    assert_eq!(
        parse_sort(&[SortKey {
            column: "id".to_owned(),
            direction: SortDirection::Ascending,
        }])
        .unwrap(),
        AuditLogSort::new(AuditLogSortColumn::Id, SortDirection::Ascending)
    );
    let err = parse_sort(&[SortKey {
        column: "action".to_owned(),
        direction: SortDirection::Ascending,
    }])
    .unwrap_err();
    assert!(err.to_string().contains("action"), "{err}");
}

#[cfg(all(feature = "livecell-fly-seaorm", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn source_falls_back_to_audit_log_store_and_database_connection() {
    use crate::seaorm::audit::history::{
        AuditLogStore, AuditTables, SqlAuditLogStore, history_migrations_with, record_with,
    };
    use crate::seaorm::audit::{self, Actor, within_actor};
    use crate::seaorm::sea_orm::Database;
    use crate::seaorm::sea_orm_migration::SchemaManager;
    use kxed_livecell::fly::ops::AuditLogFilter;
    use serde_json::json;

    // 仅注入 AuditLogStore（无显式 AuditLogSource）时自动回退包装。
    let db_store = Database::connect("sqlite::memory:").await.unwrap();
    let manager = SchemaManager::new(&db_store);
    for migration in audit::history_migrations() {
        migration.up(&manager).await.unwrap();
    }
    within_actor(Actor::new("user", "1").unwrap(), async {
        audit::record(&db_store, "tickets", "open", json!({"id": 11}))
            .await
            .unwrap();
    })
    .await;
    let store: Arc<dyn AuditLogStore> =
        Arc::new(SqlAuditLogStore::with_default_tables(db_store.clone()));
    let state_store = kxed_core::plugin::AppState::default();
    state_store.insert("test::audit_store", store).unwrap();
    let from_store = source(&AppCtx::new(state_store)).unwrap();
    let rows = from_store
        .entries(&AuditLogFilter::default(), None, 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entity, "tickets");

    // 仅注入 DatabaseConnection（默认表名）时自动回退。
    let state_db = kxed_core::plugin::AppState::default();
    state_db.insert("test::db", db_store).unwrap();
    let from_db = source(&AppCtx::new(state_db)).unwrap();
    let rows = from_db
        .entries(&AuditLogFilter::default(), None, 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, "open");

    // DatabaseConnection 配合自定义 AuditTables 时按自定义表名查询。
    let db_custom = Database::connect("sqlite::memory:").await.unwrap();
    let tables = AuditTables::with_prefix("spoke").unwrap();
    let custom_manager = SchemaManager::new(&db_custom);
    for migration in history_migrations_with(tables.clone()) {
        migration.up(&custom_manager).await.unwrap();
    }
    within_actor(Actor::new("user", "9").unwrap(), async {
        record_with(&db_custom, &tables, "payouts", "settle", json!({"n": 2}))
            .await
            .unwrap();
    })
    .await;
    let state_custom = kxed_core::plugin::AppState::default();
    state_custom.insert("test::db_custom", db_custom).unwrap();
    state_custom.insert("test::audit_tables", tables).unwrap();
    let from_custom = source(&AppCtx::new(state_custom)).unwrap();
    let rows = from_custom
        .entries(&AuditLogFilter::default(), None, 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entity, "payouts");
    assert_eq!(rows[0].action, "settle");
}
