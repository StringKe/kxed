#![cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]

use super::support::build_record_registry;
use crate::auth::engine::audit::MemoryAuthzAuditSink;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{EntityStore, StoredEdge, StoredEntity, StoredPolicy, now_utc_us};
use crate::auth::engine::store_sql::{AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE, SqlEntityStore};
use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, AuthContext, Authorizer, AuthzRequest, EntityUid};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[tokio::test]
async fn sql_entity_store_schema_nine_audit_columns_and_round_trip() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = Arc::new(MemoryAuthzAuditSink::new());
    let store = SqlEntityStore::new(db.clone()).with_audit_sink(sink.clone());
    store.ensure_schema().await.unwrap();

    // 验证 9 列审计字段存在
    for table in [AUTH_ENTITIES_TABLE, AUTH_EDGES_TABLE] {
        let rows = db
            .query_all_raw(Statement::from_string(
                DbBackend::Sqlite,
                format!("PRAGMA table_info({table})"),
            ))
            .await
            .unwrap();
        let cols: BTreeSet<String> = rows
            .into_iter()
            .map(|r| r.try_get::<String>("", "name").unwrap())
            .collect();
        for required_col in [
            "created_at",
            "created_by_id",
            "created_by_type",
            "updated_at",
            "updated_by_id",
            "updated_by_type",
            "deleted_at",
            "deleted_by_id",
            "deleted_by_type",
        ] {
            assert!(
                cols.contains(required_col),
                "table {table} missing {required_col}"
            );
        }
    }

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role = EntityUid::new("Role", "editor").unwrap();

    store
        .upsert_entity(
            StoredEntity::new(alice.clone()).with_attr("tenant_id", "t1"),
            &admin,
            "seed alice",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role.clone(), &admin, "grant editor"),
            &admin,
            "grant editor",
        )
        .await
        .unwrap();
    let rev = store
        .put_policy(
            StoredPolicy {
                id: "p1".to_owned(),
                source: r#"@id("p1") permit(principal, action, resource);"#.to_owned(),
                revision: 0,
                enabled: true,
            },
            &admin,
            "publish p1",
        )
        .await
        .unwrap();
    assert_eq!(rev, 3);

    let closure = store
        .load_closure(std::slice::from_ref(&alice), now_utc_us())
        .await
        .unwrap();
    let loaded = closure.iter().find(|e| e.uid == alice).unwrap();
    assert_eq!(
        loaded.attrs.get("tenant_id"),
        Some(&AttrValue::String("t1".to_owned()))
    );
    assert!(loaded.parents.contains(&role));
    assert_eq!(store.list_policies().await.unwrap().len(), 1);
    assert_eq!(sink.changes().len(), 3);
}

#[tokio::test]
async fn sql_entity_store_reverse_lookups_metadata_isolation_and_ttl_filtering() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = Arc::new(SqlEntityStore::new(db));
    store.ensure_schema().await.unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    let now = now_utc_us();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let bob = EntityUid::new("AdminUser", "bob").unwrap();
    let role_admin = EntityUid::new("Role", "super_admin").unwrap();
    let role_expired = EntityUid::new("Role", "expired_role").unwrap();

    store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr(
                    "allowed_visibilities",
                    AttrValue::Set(vec![AttrValue::String("public".to_owned())]),
                )
                .with_metadata_json(serde_json::json!({
                    "display_name": "Alice Chen",
                    "email": "alice@example.com",
                    "admin_url": "https://hub.example.com/u/alice",
                    "notes": "must never enter Cedar evaluation"
                })),
            &admin,
            "seed alice with metadata",
        )
        .await
        .unwrap();
    store
        .upsert_entity(
            StoredEntity::new(bob.clone())
                .with_attr("tenant_id", "t2")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            &admin,
            "seed bob",
        )
        .await
        .unwrap();

    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_admin.clone(), &admin, "grant"),
            &admin,
            "grant",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_expired.clone(), &admin, "expired")
                .with_expires_at_us(now - 10),
            &admin,
            "expired",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(bob.clone(), role_admin.clone(), &admin, "grant bob")
                .with_expires_at_us(now + 60_000_000),
            &admin,
            "grant bob",
        )
        .await
        .unwrap();

    let users = store.list_entities_by_type("AdminUser").await.unwrap();
    assert_eq!(users.len(), 2);
    assert_eq!(users[0].uid, alice);
    assert_eq!(users[0].metadata_value()["display_name"], "Alice Chen");
    assert_eq!(users[0].metadata_value()["email"], "alice@example.com");

    let alice_edges = store.list_edges_by_child(&alice, now).await.unwrap();
    assert_eq!(alice_edges.len(), 1);
    assert_eq!(alice_edges[0].parent, role_admin);

    let role_members = store.list_edges_by_parent(&role_admin, now).await.unwrap();
    assert_eq!(role_members.len(), 2);

    assert!(
        store
            .list_edges_by_parent(&role_expired, now)
            .await
            .unwrap()
            .is_empty()
    );

    // 验证 metadata_json 绝不进入 Cedar 实体属性，也不会触发 Strict Schema 未知属性错误
    let reg = build_record_registry();
    let policy_src = r#"
        @id("allow-admin-view")
        permit(
            principal is AdminUser in Role::"super_admin",
            action == Record::Action::"View",
            resource is Record
        ) when {
            principal.tenant_id == resource.tenant_id
        };
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store.clone()).unwrap();
    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(1));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));

    let req = AuthzRequest::new(alice.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs)
        .with_context(AuthContext::new().with_metadata("ui_hint", "should_not_leak"));
    let decision = authorizer.inspect(&req).await.unwrap();
    assert!(decision.is_allowed());
}

#[tokio::test]
async fn edges_child_deleted_index_created_idempotently_and_used_by_load_closure() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    // 1. 模拟存量库已有未建索引的 kxed_auth_edges 表
    let legacy_ddl = SqlEntityStore::edges_table_ddl(
        DbBackend::Sqlite,
        AUTH_EDGES_TABLE,
        "kxed_auth_edges_child_deleted",
    );
    db.execute_raw(Statement::from_string(DbBackend::Sqlite, legacy_ddl))
        .await
        .unwrap();

    // 2. 存量库重复执行 ensure_schema 幂等补齐 (child_type, child_id, deleted_at) 索引
    let store = SqlEntityStore::new(db.clone());
    store.ensure_schema().await.unwrap();
    store.ensure_schema().await.unwrap();

    let expected_idx = store.tables().edges_child_index();
    assert_eq!(expected_idx, "kxed_auth_edges_child_deleted");

    let idx_rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            format!("PRAGMA index_info('{expected_idx}')"),
        ))
        .await
        .unwrap();
    let cols: Vec<String> = idx_rows
        .into_iter()
        .map(|row| row.try_get::<String>("", "name").unwrap())
        .collect();
    assert_eq!(
        cols,
        vec![
            "child_type".to_owned(),
            "child_id".to_owned(),
            "deleted_at".to_owned()
        ]
    );

    // 3. 验证 MySQL/TiDB 建表 DDL 内联联合索引
    let mysql_ddl =
        SqlEntityStore::edges_table_ddl(DbBackend::MySql, AUTH_EDGES_TABLE, &expected_idx);
    assert!(
        mysql_ddl.contains(&format!(
            "INDEX {expected_idx} (child_type, child_id, deleted_at)"
        )),
        "MySQL/TiDB DDL must inline edges child index: {mysql_ddl}"
    );

    // 4. 验证 load_closure 单根与多根 OR 查询在 SQLite 下均命中新索引而非全表扫描
    let single_plan_rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            format!(
                "EXPLAIN QUERY PLAN SELECT child_type, child_id, parent_type, parent_id \
                 FROM {AUTH_EDGES_TABLE} \
                 WHERE deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > 100) \
                 AND ((child_type = 'User' AND child_id = 'u1'))"
            ),
        ))
        .await
        .unwrap();
    let single_plan: Vec<String> = single_plan_rows
        .into_iter()
        .map(|row| row.try_get::<String>("", "detail").unwrap())
        .collect();
    let single_joined = single_plan.join(" | ");
    assert!(
        single_joined.contains(&expected_idx) && !single_joined.contains("SCAN "),
        "single-root load_closure query must use {expected_idx}: {single_joined}"
    );

    let multi_plan_rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            format!(
                "EXPLAIN QUERY PLAN SELECT child_type, child_id, parent_type, parent_id \
                 FROM {AUTH_EDGES_TABLE} \
                 WHERE deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > 100) \
                 AND ((child_type = 'User' AND child_id = 'u1') OR (child_type = 'Group' AND child_id = 'g1'))"
            ),
        ))
        .await
        .unwrap();
    let multi_plan: Vec<String> = multi_plan_rows
        .into_iter()
        .map(|row| row.try_get::<String>("", "detail").unwrap())
        .collect();
    let multi_joined = multi_plan.join(" | ");
    assert!(
        multi_joined.contains(&expected_idx) && !multi_joined.contains("SCAN "),
        "multi-root load_closure query must use {expected_idx}: {multi_joined}"
    );
}
