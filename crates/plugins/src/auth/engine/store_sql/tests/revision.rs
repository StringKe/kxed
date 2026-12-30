use super::{AuthzTables, SqlEntityStore};
use crate::auth::engine::store::{EntityStore, StoreDelta, StoredEdge, StoredEntity, StoredPolicy};
use crate::auth::engine::store_contract::check_concurrent_revisions;
use kxed_core::audit::Actor;
use kxed_core::auth::EntityUid;
use kxed_core::testing::STORAGE_SETTLE;
use parking_lot::Mutex;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, Statement};
use std::sync::Arc;

#[tokio::test]
async fn current_revision_queries_all_six_tables_in_single_union_statement() {
    let mut db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = AuthzTables::default();
    let store = SqlEntityStore::new_with_tables(db.clone(), tables.clone()).unwrap();
    store.ensure_schema().await.unwrap();

    let recorded_sql = Arc::new(Mutex::new(Vec::<String>::new()));
    let capture = Arc::clone(&recorded_sql);
    db.set_metric_callback(move |info| {
        capture.lock().push(info.statement.sql.clone());
    });
    let metered_store = SqlEntityStore::new_with_tables(db.clone(), tables.clone()).unwrap();

    // 空表返回 0，且仅发 1 条 UNION ALL 查询
    recorded_sql.lock().clear();
    assert_eq!(metered_store.current_revision().await.unwrap(), 0);
    {
        let sqls = recorded_sql.lock();
        assert_eq!(sqls.len(), 1, "current_revision 应只发 1 条 SQL: {sqls:?}");
        assert!(
            sqls[0].contains("UNION ALL"),
            "应合并为单条 UNION ALL 语句: {}",
            sqls[0]
        );
    }

    let actor = Actor::system();
    let user = EntityUid::new("User", "u1").unwrap();
    let role = EntityUid::new("Role", "admin").unwrap();
    metered_store
        .upsert_entity(StoredEntity::new(user.clone()), &actor, "seed user")
        .await
        .unwrap();
    let r1 = metered_store.current_revision().await.unwrap();
    assert!(r1 > 0);

    metered_store
        .grant_edge(
            StoredEdge {
                child: user,
                parent: role,
                expires_at_us: None,
                granted_by_type: "system".to_owned(),
                granted_by_id: "0".to_owned(),
                reason: "grant".to_owned(),
            },
            &actor,
            "grant edge",
        )
        .await
        .unwrap();
    let r2 = metered_store.current_revision().await.unwrap();
    assert!(r2 > r1);

    let r3 = metered_store
        .put_policy(
            StoredPolicy {
                id: "p-rev".to_owned(),
                source: "permit(principal, action, resource);".to_owned(),
                revision: 0,
                enabled: true,
            },
            &actor,
            "put policy",
        )
        .await
        .unwrap();
    assert!(r3 > r2);
    assert_eq!(metered_store.current_revision().await.unwrap(), r3);

    // 直接写入 manifests / policy_templates / template_links 的更高 revision，确认全部 6 张表均纳入全局最大值
    let backend = db.get_database_backend();
    let manifests = tables.manifests_table();
    let templates = tables.policy_templates_table();
    let links = tables.template_links_table();
    db.execute_raw(Statement::from_string(
        backend,
        format!(
            "INSERT INTO {manifests} (app_slug, build_version, digest, manifest_json, revision, updated_at) \
             VALUES ('app-a', '1.0.0', 'sha256:0', '{{}}', 100, 1)"
        ),
    ))
    .await
    .unwrap();
    assert_eq!(metered_store.current_revision().await.unwrap(), 100);

    db.execute_raw(Statement::from_string(
        backend,
        format!(
            "INSERT INTO {templates} (template_id, app_slug, source, revision, enabled, created_at, updated_at) \
             VALUES ('tpl-1', 'app-a', 'permit(principal, action, resource);', 200, 1, 1, 1)"
        ),
    ))
    .await
    .unwrap();
    assert_eq!(metered_store.current_revision().await.unwrap(), 200);

    db.execute_raw(Statement::from_string(
        backend,
        format!(
            "INSERT INTO {links} (link_id, template_id, granted_by_type, granted_by_id, reason, revision, created_at, updated_at) \
             VALUES ('lnk-1', 'tpl-1', 'system', '0', 'seed', 300, 1, 1)"
        ),
    ))
    .await
    .unwrap();

    recorded_sql.lock().clear();
    assert_eq!(metered_store.current_revision().await.unwrap(), 300);
    assert_eq!(recorded_sql.lock().len(), 1);

    // 不经计数写入的行也要被越过，存量库升级后第一次写入走的就是这条路径
    metered_store
        .upsert_entity(
            StoredEntity::new(EntityUid::new("User", "u2").unwrap()),
            &actor,
            "after raw rows",
        )
        .await
        .unwrap();
    assert_eq!(metered_store.current_revision().await.unwrap(), 301);
}

#[tokio::test]
async fn concurrent_writers_never_share_a_revision() {
    let root = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        root.path().join("authz.sqlite").display()
    );
    let mut options = ConnectOptions::new(url);
    // SQLite 连接池默认只有 1 条连接，写事务会串行，测不到并发取号。
    options.max_connections(8);
    options.map_sqlx_sqlite_opts(|sqlite| sqlite.busy_timeout(STORAGE_SETTLE));
    let db = Database::connect(options).await.unwrap();
    db.execute_unprepared("PRAGMA journal_mode = WAL")
        .await
        .unwrap();
    let store = SqlEntityStore::new(db);
    store.ensure_schema().await.unwrap();
    check_concurrent_revisions(Arc::new(store)).await;
}

#[tokio::test]
async fn local_revision_never_reuses_numbers_after_a_lower_full_snapshot() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = SqlEntityStore::new(db);
    store.ensure_schema().await.unwrap();
    let actor = Actor::system();
    let policy = |id: &str| StoredPolicy {
        id: id.to_owned(),
        source: "permit(principal, action, resource);".to_owned(),
        revision: 0,
        enabled: true,
    };
    let mut before = 0;
    for id in ["p1", "p2", "p3"] {
        before = store.put_policy(policy(id), &actor, "local").await.unwrap();
    }
    store
        .apply_delta(&StoreDelta {
            revision: 1,
            is_full: true,
            policies: vec![policy("hub")],
            ..StoreDelta::default()
        })
        .await
        .unwrap();
    assert_eq!(store.authoritative_revision().await.unwrap(), 1);
    let after = store
        .put_policy(policy("p4"), &actor, "local")
        .await
        .unwrap();
    assert!(after > before, "before={before}, after={after}");
    assert_eq!(store.authoritative_revision().await.unwrap(), 1);
}
