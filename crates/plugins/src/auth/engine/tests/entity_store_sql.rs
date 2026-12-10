#![cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]

use super::support::build_record_registry;
use crate::auth::engine::audit::MemoryAuthzAuditSink;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{now_utc_us, EntityStore, StoredEdge, StoredEntity, StoredPolicy};
use crate::auth::engine::store_sql::{SqlEntityStore, AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE};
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

    assert!(store
        .list_edges_by_parent(&role_expired, now)
        .await
        .unwrap()
        .is_empty());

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
