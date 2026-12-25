use crate::auth::engine::audit::MemoryAuthzAuditSink;
use crate::auth::engine::store::{
    EntityStore, MemoryEntityStore, StoredEdge, StoredEntity, now_utc_us,
};
use kxed_core::audit::{Actor, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use std::sync::Arc;

#[tokio::test]
async fn entity_store_ttl_self_mutation_guard_and_change_audit() {
    let sink = Arc::new(MemoryAuthzAuditSink::new());
    let store = MemoryEntityStore::new().with_audit_sink(sink.clone());

    let admin_actor = Actor::new("AdminUser", "root").unwrap();
    let self_actor = Actor::new("AdminUser", "alice").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role_editor = EntityUid::new("Role", "editor").unwrap();
    let role_temp = EntityUid::new("Role", "temp_reviewer").unwrap();

    // 1. 禁止主体修改自身角色/授权边
    let self_edge = StoredEdge::new(
        alice.clone(),
        role_editor.clone(),
        &self_actor,
        "self grant",
    );
    let err = store
        .grant_edge(self_edge, &self_actor, "self grant")
        .await
        .expect_err("self role mutation must be forbidden");
    assert!(matches!(err, AuthzError::Forbidden { .. }));

    // 2. 管理员授予永久边与已过期边
    let now = now_utc_us();
    let active_edge = StoredEdge::new(
        alice.clone(),
        role_editor.clone(),
        &admin_actor,
        "onboarding",
    );
    let expired_edge = StoredEdge::new(
        alice.clone(),
        role_temp.clone(),
        &admin_actor,
        "temp access",
    )
    .with_expires_at_us(now - 1_000);

    store
        .grant_edge(active_edge, &admin_actor, "onboarding")
        .await
        .unwrap();
    store
        .grant_edge(expired_edge, &admin_actor, "temp access")
        .await
        .unwrap();

    let closure = store
        .load_closure(std::slice::from_ref(&alice), now)
        .await
        .unwrap();
    let alice_entity = closure.iter().find(|e| e.uid == alice).unwrap();
    assert!(alice_entity.parents.contains(&role_editor));
    assert!(
        !alice_entity.parents.contains(&role_temp),
        "expired edge must be filtered out"
    );

    // 3. 审计记录包含两次 EdgeGranted
    let changes = sink.changes();
    assert_eq!(changes.len(), 2);
    assert!(
        changes
            .iter()
            .all(|c| c.change_kind == AuthzChangeKind::EdgeGranted)
    );
}

#[tokio::test]
async fn memory_entity_store_reverse_lookups_and_ttl_filtering() {
    let store = MemoryEntityStore::new();
    let admin = Actor::new("AdminUser", "root").unwrap();
    let now = now_utc_us();

    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let bob = EntityUid::new("AdminUser", "bob").unwrap();
    let group_a = EntityUid::new("Group", "finance").unwrap();
    let role_admin = EntityUid::new("Role", "super_admin").unwrap();
    let role_temp = EntityUid::new("Role", "temp_auditor").unwrap();

    store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_metadata_field("display_name", "Alice"),
            &admin,
            "seed alice",
        )
        .await
        .unwrap();
    store
        .upsert_entity(
            StoredEntity::new(bob.clone()).with_attr("tenant_id", "t1"),
            &admin,
            "seed bob",
        )
        .await
        .unwrap();
    store
        .upsert_entity(StoredEntity::new(group_a.clone()), &admin, "seed group")
        .await
        .unwrap();

    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_admin.clone(), &admin, "permanent"),
            &admin,
            "permanent",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_temp.clone(), &admin, "expired")
                .with_expires_at_us(now - 1_000),
            &admin,
            "expired",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(bob.clone(), role_admin.clone(), &admin, "future")
                .with_expires_at_us(now + 60_000_000),
            &admin,
            "future",
        )
        .await
        .unwrap();

    let users = store.list_entities_by_type("AdminUser").await.unwrap();
    assert_eq!(users.len(), 2);
    assert_eq!(users[0].uid, alice);
    assert_eq!(users[0].metadata_value()["display_name"], "Alice");
    assert_eq!(users[1].uid, bob);

    let alice_edges = store.list_edges_by_child(&alice, now).await.unwrap();
    assert_eq!(alice_edges.len(), 1);
    assert_eq!(alice_edges[0].parent, role_admin);

    let role_members = store.list_edges_by_parent(&role_admin, now).await.unwrap();
    assert_eq!(role_members.len(), 2);
    assert_eq!(role_members[0].child, alice);
    assert_eq!(role_members[1].child, bob);

    // 过期边不会出现在 list_edges_by_parent 中
    assert!(
        store
            .list_edges_by_parent(&role_temp, now)
            .await
            .unwrap()
            .is_empty()
    );
}
