use super::{
    is_allowed, make_full_snapshot, make_manifest, make_role_policy, make_user, make_view_req,
};
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{
    EntityStore, MemoryEntityStore, StoredEdge, StoredEntity, now_utc_us,
};
use crate::auth::engine::store_sql::{AUTH_SYNC_STATE_TABLE, SqlEntityStore};
use crate::auth::engine::tests::support::build_record_registry;
use crate::auth::sync::{AuthSyncHub, AuthSyncSpoke, AuthzDeltaSnapshot};
use crate::mesh::plugin::test_mesh_loopback_pair;
use kxed_core::audit::Actor;
use kxed_core::auth::{Authorizer, EntityUid};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

async fn seed_hub_to_revision(
    store: &SqlEntityStore,
    user_id: &str,
    role_id: &str,
    policy_id: &str,
    target_revision: u64,
) {
    let admin = Actor::new("AdminUser", "root").unwrap();
    let user = make_user(user_id);
    let role = EntityUid::new("Role", role_id).unwrap();
    store
        .upsert_entity(user.clone(), &admin, "seed user")
        .await
        .unwrap();
    store
        .upsert_entity(StoredEntity::new(role.clone()), &admin, "seed role")
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(user.uid.clone(), role, &admin, "seed grant"),
            &admin,
            "seed grant",
        )
        .await
        .unwrap();
    store
        .put_policy(
            make_role_policy(policy_id, role_id, 0),
            &admin,
            "seed policy",
        )
        .await
        .unwrap();
    let mut filler = 0u64;
    while store.current_revision().await.unwrap() < target_revision {
        filler += 1;
        let pad = make_user(&format!("{user_id}-pad-{filler}"));
        store.upsert_entity(pad, &admin, "pad rev").await.unwrap();
    }
    assert_eq!(store.current_revision().await.unwrap(), target_revision);
}

#[tokio::test]
async fn mesh_same_revision_different_hub_instances_rebuilds_and_persists_authority_id() {
    let reg = build_record_registry();
    let tmp = tempfile::tempdir().unwrap();

    // Hub A：持久化 SQLite 库，验证重开同库 authority_id 保持不变。
    let hub_a_url = format!(
        "sqlite://{}?mode=rwc",
        tmp.path().join("hub_a.sqlite").display()
    );
    let hub_a_store = Arc::new(SqlEntityStore::new(
        Database::connect(&hub_a_url).await.unwrap(),
    ));
    hub_a_store.ensure_schema().await.unwrap();
    seed_hub_to_revision(&hub_a_store, "old-emp", "old-role", "p-old", 17).await;
    let hub_a_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_a_store.clone()).unwrap());
    let hub_a = Arc::new(AuthSyncHub::new(hub_a_authz));
    let auth_a_first = hub_a.authority_id().await.unwrap();

    let hub_a_reopened = SqlEntityStore::new(Database::connect(&hub_a_url).await.unwrap());
    hub_a_reopened.ensure_schema().await.unwrap();
    assert_eq!(
        hub_a_reopened.authority_id().await.unwrap().as_deref(),
        Some(auth_a_first.as_str()),
        "reopening the same Hub database must preserve authority_id"
    );

    // Hub B：独立重建库，恰好推进到同样的 revision = 17。
    let hub_b_url = format!(
        "sqlite://{}?mode=rwc",
        tmp.path().join("hub_b.sqlite").display()
    );
    let hub_b_store = Arc::new(SqlEntityStore::new(
        Database::connect(&hub_b_url).await.unwrap(),
    ));
    hub_b_store.ensure_schema().await.unwrap();
    seed_hub_to_revision(&hub_b_store, "new-emp", "new-role", "p-new", 17).await;
    let hub_b_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_b_store.clone()).unwrap());
    let hub_b = Arc::new(AuthSyncHub::new(hub_b_authz));
    let auth_b = hub_b.authority_id().await.unwrap();
    assert_ne!(auth_a_first, auth_b);

    // Spoke 使用持久化 SQL 镜像，先连 Hub A 同步到 (auth_a, 17)。
    let spoke_url = format!(
        "sqlite://{}?mode=rwc",
        tmp.path().join("spoke.sqlite").display()
    );
    let spoke_store = Arc::new(SqlEntityStore::new(
        Database::connect(&spoke_url).await.unwrap(),
    ));
    spoke_store.ensure_schema().await.unwrap();
    let spoke_authz = Arc::new(CedarAuthorizer::build(&reg, "", spoke_store.clone()).unwrap());
    let spoke = Arc::new(
        AuthSyncSpoke::new(make_manifest("gw-game"), spoke_authz.clone()).with_hub_peer("gw-hub"),
    );

    let ((hub_a_mesh, hub_a_reg), (spoke_mesh_a, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
    hub_a.attach_mesh(hub_a_mesh);
    AuthSyncHub::install_mesh_handlers(&hub_a, &hub_a_reg);
    spoke.attach_mesh(spoke_mesh_a);

    assert!(spoke.sync_once_via_mesh().await.unwrap());
    assert!(!spoke.sync_once_via_mesh().await.unwrap());
    let old_emp = EntityUid::new("AdminUser", "old-emp").unwrap();
    let new_emp = EntityUid::new("AdminUser", "new-emp").unwrap();
    assert!(
        spoke_authz
            .inspect(&make_view_req(&old_emp))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(!is_allowed(&spoke_authz, &make_view_req(&new_emp)).await);
    assert_eq!(
        spoke_store.authoritative_state().await.unwrap(),
        (Some(auth_a_first.clone()), 17)
    );

    // 将同一 Spoke 切换到 Hub B（相同 revision = 17，但 authority_id 不同）。
    let ((hub_b_mesh, hub_b_reg), (spoke_mesh_b, spoke_reg_b)) =
        test_mesh_loopback_pair("gw-hub", "gw-game");
    hub_b.attach_mesh(hub_b_mesh);
    AuthSyncHub::install_mesh_handlers(&hub_b, &hub_b_reg);
    spoke.attach_mesh(spoke_mesh_b);
    AuthSyncSpoke::install_mesh_handlers(&spoke, &spoke_reg_b);

    assert!(spoke.sync_once_via_mesh().await.unwrap());
    assert_eq!(
        spoke_store.authoritative_state().await.unwrap(),
        (Some(auth_b.clone()), 17)
    );
    assert_eq!(spoke_authz.authority_id().as_deref(), Some(auth_b.as_str()));
    assert!(
        spoke_authz
            .inspect(&make_view_req(&new_emp))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(!is_allowed(&spoke_authz, &make_view_req(&old_emp)).await);

    // 再切到低版本 Hub C（revision = 5），通过失效广播立即触发跨实例重建。
    let hub_c_store = Arc::new(SqlEntityStore::new(
        Database::connect("sqlite::memory:").await.unwrap(),
    ));
    hub_c_store.ensure_schema().await.unwrap();
    seed_hub_to_revision(&hub_c_store, "c-emp", "c-role", "p-c", 5).await;
    let hub_c_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_c_store).unwrap());
    let hub_c = Arc::new(AuthSyncHub::new(hub_c_authz));
    let auth_c = hub_c.authority_id().await.unwrap();
    let ((hub_c_mesh, hub_c_reg), (spoke_mesh_c, spoke_reg_c)) =
        test_mesh_loopback_pair("gw-hub", "gw-game");
    hub_c.attach_mesh(hub_c_mesh);
    AuthSyncHub::install_mesh_handlers(&hub_c, &hub_c_reg);
    spoke.attach_mesh(spoke_mesh_c);
    AuthSyncSpoke::install_mesh_handlers(&spoke, &spoke_reg_c);

    let inv = hub_c.build_invalidation(vec![], true).await.unwrap();
    assert_eq!(inv.authority_id.as_deref(), Some(auth_c.as_str()));
    assert_eq!(inv.revision, 5);
    let report = hub_c.broadcast_invalidation(&inv).await;
    assert_eq!(report.delivered_instances, 1);
    assert_eq!(report.delivered_peers, 1);
    assert!(report.is_all_delivered());

    let c_emp = EntityUid::new("AdminUser", "c-emp").unwrap();
    for _ in 0..40 {
        if is_allowed(&spoke_authz, &make_view_req(&c_emp)).await {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        spoke_authz
            .inspect(&make_view_req(&c_emp))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(!is_allowed(&spoke_authz, &make_view_req(&new_emp)).await);
    assert_eq!(
        spoke_store.authoritative_state().await.unwrap(),
        (Some(auth_c), 5)
    );
}

#[tokio::test]
async fn concurrent_reads_during_authority_rebuild_never_observe_empty_or_torn_snapshot() {
    let reg = build_record_registry();
    let tmp = tempfile::tempdir().unwrap();
    let db_url = format!(
        "sqlite://{}?mode=rwc",
        tmp.path().join("concurrent.sqlite").display()
    );
    let db = Database::connect(&db_url).await.unwrap();
    db.execute_raw(Statement::from_string(
        DbBackend::Sqlite,
        "PRAGMA journal_mode=WAL;".to_owned(),
    ))
    .await
    .unwrap();
    let store = Arc::new(SqlEntityStore::new(db));
    store.ensure_schema().await.unwrap();
    let authz = Arc::new(CedarAuthorizer::build(&reg, "", store.clone()).unwrap());
    let spoke = Arc::new(AuthSyncSpoke::new(make_manifest("gw-game"), authz.clone()));

    let shared_emp = EntityUid::new("AdminUser", "shared-emp").unwrap();
    let build_big_snap = |auth_id: &str, rev: u64, emp_id: &str, role_id: &str, pid: &str| {
        let admin = Actor::new("AdminUser", "root").unwrap();
        let mut snap = make_full_snapshot(Some(auth_id), rev, emp_id, role_id, pid);
        let shared = make_user("shared-emp");
        let role = EntityUid::new("Role", role_id).unwrap();
        snap.entities.push(shared.clone());
        snap.edges
            .push(StoredEdge::new(shared.uid, role, &admin, "shared grant"));
        for idx in 0..40 {
            snap.entities
                .push(make_user(&format!("{auth_id}-extra-{idx}")));
        }
        snap
    };

    let snap_a = build_big_snap("hub-a", 17, "emp-a", "role-a", "policy-a");
    let snap_b = build_big_snap("hub-b", 17, "emp-b", "role-b", "policy-b");
    spoke.apply_delta(&snap_a).await.unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let reader_authz = authz.clone();
    let reader_store = store.clone();
    let reader_stop = stop.clone();
    let req_shared = make_view_req(&shared_emp);

    let reader = tokio::spawn(async move {
        let mut checks = 0usize;
        while !reader_stop.load(Ordering::Relaxed) || checks < 60 {
            // 单次 inspect：若出现半空窗口或实体/策略世代撕裂，立刻变 Deny。
            let dec = reader_authz.inspect(&req_shared).await.unwrap();
            assert!(
                dec.is_allowed(),
                "empty or torn snapshot observed during authority rebuild: {dec:?}"
            );
            let users = reader_store
                .list_entities_by_type("AdminUser")
                .await
                .unwrap();
            assert_eq!(
                users.len(),
                42,
                "partial/empty entity table observed during rebuild"
            );
            let has_a = users.iter().any(|u| u.uid.id() == "emp-a");
            let has_b = users.iter().any(|u| u.uid.id() == "emp-b");
            assert!(
                has_a ^ has_b,
                "mixed or empty authority entities observed: has_a={has_a}, has_b={has_b}"
            );
            let policies = reader_store.list_policies().await.unwrap();
            assert_eq!(
                policies.len(),
                1,
                "partial/empty policy table observed during rebuild"
            );
            checks += 1;
            tokio::task::yield_now().await;
        }
    });

    for round in 0..16 {
        let target = if round % 2 == 0 { &snap_b } else { &snap_a };
        spoke.apply_delta(target).await.unwrap();
        tokio::task::yield_now().await;
    }
    stop.store(true, Ordering::Relaxed);
    reader.await.unwrap();
}

#[tokio::test]
async fn legacy_mirror_without_authority_id_records_first_seen_without_clearing() {
    let reg = build_record_registry();
    let tmp = tempfile::tempdir().unwrap();
    let db_url = format!(
        "sqlite://{}?mode=rwc",
        tmp.path().join("legacy.sqlite").display()
    );
    let db = Database::connect(&db_url).await.unwrap();

    // 1. 构造旧版无 authority_id 列的 kxed_auth_sync_state 表，并先用新表结构建其余三表。
    db.execute_raw(Statement::from_string(
        DbBackend::Sqlite,
        format!(
            "CREATE TABLE {AUTH_SYNC_STATE_TABLE} (\
             state_key VARCHAR(64) NOT NULL PRIMARY KEY, \
             authoritative_revision BIGINT NOT NULL DEFAULT 0, \
             updated_at BIGINT NOT NULL)"
        ),
    ))
    .await
    .unwrap();
    db.execute_raw(Statement::from_string(
        DbBackend::Sqlite,
        format!(
            "INSERT INTO {AUTH_SYNC_STATE_TABLE} (state_key, authoritative_revision, updated_at) \
             VALUES ('hub', 17, 1000)"
        ),
    ))
    .await
    .unwrap();

    let store = Arc::new(SqlEntityStore::new(db));
    store.ensure_schema().await.unwrap();
    assert_eq!(store.authoritative_state().await.unwrap(), (None, 17));

    // 写入存量旧镜像数据（不改变 sync_state 中的 authority_id = NULL, rev = 17）。
    let admin = Actor::new("AdminUser", "root").unwrap();
    let legacy_emp = EntityUid::new("AdminUser", "legacy-emp").unwrap();
    let legacy_role = EntityUid::new("Role", "legacy-role").unwrap();
    store
        .upsert_entity(make_user("legacy-emp"), &admin, "legacy seed")
        .await
        .unwrap();
    store
        .upsert_entity(
            StoredEntity::new(legacy_role.clone()),
            &admin,
            "legacy role",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(legacy_emp.clone(), legacy_role, &admin, "legacy grant"),
            &admin,
            "legacy grant",
        )
        .await
        .unwrap();
    let legacy_policy = make_role_policy("p-legacy", "legacy-role", 17);
    store
        .put_policy(legacy_policy.clone(), &admin, "legacy policy")
        .await
        .unwrap();

    let authz = Arc::new(CedarAuthorizer::build(&reg, "", store.clone()).unwrap());
    authz.reload_policies(&legacy_policy.source, 17).unwrap();
    let spoke = AuthSyncSpoke::new(make_manifest("gw-game"), authz.clone());
    assert!(
        authz
            .inspect(&make_view_req(&legacy_emp))
            .await
            .unwrap()
            .is_allowed()
    );

    // 2. 存量镜像首次见到 hub-legacy（同 rev=17，甚至空全量/空增量）：记录标识但不清空旧数据。
    let first_seen_noop = AuthzDeltaSnapshot {
        authority_id: Some("hub-legacy".to_owned()),
        revision: 17,
        is_full: true,
        ..AuthzDeltaSnapshot::default()
    };
    spoke.apply_delta(&first_seen_noop).await.unwrap();
    assert_eq!(
        store.authoritative_state().await.unwrap(),
        (Some("hub-legacy".to_owned()), 17)
    );
    assert_eq!(authz.authority_id().as_deref(), Some("hub-legacy"));
    assert!(
        authz
            .inspect(&make_view_req(&legacy_emp))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(
        !store
            .list_edges_by_child(&legacy_emp, now_utc_us())
            .await
            .unwrap()
            .is_empty()
    );

    // 3. 记住 hub-legacy 后，再切换到新实例 hub-fresh（同 rev=17）即触发安全重建。
    let fresh_snap =
        make_full_snapshot(Some("hub-fresh"), 17, "fresh-emp", "fresh-role", "p-fresh");
    spoke.apply_delta(&fresh_snap).await.unwrap();
    let fresh_emp = EntityUid::new("AdminUser", "fresh-emp").unwrap();
    assert_eq!(
        store.authoritative_state().await.unwrap(),
        (Some("hub-fresh".to_owned()), 17)
    );
    assert!(
        authz
            .inspect(&make_view_req(&fresh_emp))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(!is_allowed(&authz, &make_view_req(&legacy_emp)).await);

    // 4. MemoryEntityStore 同样验证存量无标识（authority_id = None）升级不清空。
    let mem_store = Arc::new(MemoryEntityStore::new());
    let mem_authz = Arc::new(CedarAuthorizer::build(&reg, "", mem_store.clone()).unwrap());
    let mem_spoke = AuthSyncSpoke::new(make_manifest("gw-mem"), mem_authz.clone());
    let legacy_mem_snap = make_full_snapshot(None, 17, "legacy-emp", "legacy-role", "p-legacy");
    mem_spoke.apply_delta(&legacy_mem_snap).await.unwrap();
    assert_eq!(mem_store.authoritative_state().await.unwrap(), (None, 17));
    mem_spoke.apply_delta(&first_seen_noop).await.unwrap();
    assert_eq!(
        mem_store.authoritative_state().await.unwrap(),
        (Some("hub-legacy".to_owned()), 17)
    );
    assert!(
        mem_authz
            .inspect(&make_view_req(&legacy_emp))
            .await
            .unwrap()
            .is_allowed()
    );
}
