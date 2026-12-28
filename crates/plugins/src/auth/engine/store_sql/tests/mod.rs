mod edge_indexes;
mod revision;

use super::{AUTH_POLICIES_TABLE, AuthzTables, AuthzTablesError, SqlEntityStore};
use crate::auth::engine::store::{EntityStore, StoredEdge, StoredEntity, StoredPolicy};
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, Database, DatabaseBackend, Statement};

#[test]
fn authz_tables_validation_and_prefix() {
    let def = AuthzTables::default();
    assert_eq!(def.entities, "kxed_auth_entities");
    assert_eq!(def.edges, "kxed_auth_edges");
    assert_eq!(def.policies, "kxed_auth_policies");
    assert_eq!(def.sync_state_table(), "kxed_auth_sync_state");
    assert!(def.validate().is_ok());

    let a = AuthzTables::with_prefix("app").unwrap();
    let b = AuthzTables::with_prefix("app_").unwrap();
    assert_eq!(a, b);
    assert_eq!(a.entities, "app_auth_entities");
    assert_eq!(a.edges, "app_auth_edges");
    assert_eq!(a.policies, "app_auth_policies");
    assert_eq!(a.sync_state_table(), "app_auth_sync_state");

    assert_eq!(
        AuthzTables::with_prefix(""),
        Err(AuthzTablesError::EmptyPrefix)
    );
    assert!(matches!(
        AuthzTables::with_prefix("9bad"),
        Err(AuthzTablesError::InvalidIdentifier { .. })
    ));
    assert!(matches!(
        AuthzTables::new("same", "same", "other"),
        Err(AuthzTablesError::DuplicateTableName { name }) if name == "same"
    ));
}

#[tokio::test]
async fn custom_prefix_authz_tables_full_lifecycle() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = AuthzTables::with_prefix("crm").unwrap();
    let store = SqlEntityStore::new_with_tables(db.clone(), tables.clone()).unwrap();
    store.ensure_schema().await.unwrap();

    let actor = Actor::system();
    let user = EntityUid::new("User", "u1").unwrap();
    let role = EntityUid::new("Role", "admin").unwrap();
    store
        .upsert_entity(StoredEntity::new(user.clone()), &actor, "seed user")
        .await
        .unwrap();
    store
        .upsert_entity(StoredEntity::new(role.clone()), &actor, "seed role")
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge {
                child: user.clone(),
                parent: role.clone(),
                expires_at_us: None,
                granted_by_type: "system".to_owned(),
                granted_by_id: "0".to_owned(),
                reason: "grant admin".to_owned(),
            },
            &actor,
            "grant admin",
        )
        .await
        .unwrap();
    store
        .put_policy(
            StoredPolicy {
                id: "p1".to_owned(),
                source: "permit(principal, action, resource);".to_owned(),
                revision: 0,
                enabled: true,
            },
            &actor,
            "publish policy",
        )
        .await
        .unwrap();

    let closure = store
        .load_closure(std::slice::from_ref(&user), 0)
        .await
        .unwrap();
    assert_eq!(closure.len(), 2);
    assert_eq!(store.list_policies().await.unwrap().len(), 1);
    let delta = store.export_delta(0, 0).await.unwrap();
    assert!(delta.is_full);
    assert_eq!(delta.entities.len(), 2);
    assert_eq!(delta.edges.len(), 1);
    assert_eq!(delta.policies.len(), 1);

    let mirror_db = Database::connect("sqlite::memory:").await.unwrap();
    let mirror_tables = AuthzTables::with_prefix("crm_mirror").unwrap();
    let mirror = SqlEntityStore::new_with_tables(mirror_db, mirror_tables).unwrap();
    mirror.ensure_schema().await.unwrap();
    mirror.apply_delta(&delta).await.unwrap();
    assert_eq!(mirror.list_policies().await.unwrap().len(), 1);

    store
        .revoke_edge(&user, &role, &actor, "revoke")
        .await
        .unwrap();
    store.delete_entity(&user, &actor, "delete").await.unwrap();

    let rows = db
        .query_all_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
        ))
        .await
        .unwrap();
    let names: Vec<String> = rows
        .into_iter()
        .map(|r| r.try_get("", "name").unwrap())
        .collect();
    assert!(names.contains(&tables.entities), "{names:?}");
    assert!(names.contains(&tables.edges), "{names:?}");
    assert!(names.contains(&tables.policies), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("kxed_auth_")),
        "{names:?}"
    );
}

#[tokio::test]
async fn list_policies_propagates_column_decode_error() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_raw(Statement::from_string(
        DatabaseBackend::Sqlite,
        format!(
            "CREATE TABLE {AUTH_POLICIES_TABLE} (\
             policy_id TEXT, source TEXT, revision INTEGER, enabled BOOLEAN, deleted_at INTEGER)"
        ),
    ))
    .await
    .unwrap();
    db.execute_raw(Statement::from_string(
        DatabaseBackend::Sqlite,
        format!(
            "INSERT INTO {AUTH_POLICIES_TABLE} (policy_id, source, revision, enabled, deleted_at) \
             VALUES ('p1', NULL, 1, 1, NULL)"
        ),
    ))
    .await
    .unwrap();

    let store = SqlEntityStore::new(db);
    let err = store.list_policies().await.expect_err(
        "NULL source column must propagate decode error instead of returning empty policy",
    );
    assert!(matches!(err, AuthzError::Unavailable(_)), "{err:?}");
}

#[tokio::test]
#[ignore = "manual release microbenchmark for SqlEntityStore::load_closure"]
async fn bench_sql_store_load_closure() {
    use std::hint::black_box;
    use std::time::Instant;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = SqlEntityStore::new(db);
    store.ensure_schema().await.unwrap();
    let actor = Actor::system();

    // 构造 4 层 DAG：1 个 user -> 6 个 team -> 18 个 group -> 36 个 role（共 61 个节点）
    let user = EntityUid::new("User", "u0").unwrap();
    store
        .upsert_entity(StoredEntity::new(user.clone()), &actor, "seed")
        .await
        .unwrap();
    for t in 0..6 {
        let team = EntityUid::new("Team", format!("t{t}")).unwrap();
        store
            .upsert_entity(StoredEntity::new(team.clone()), &actor, "seed")
            .await
            .unwrap();
        store
            .grant_edge(
                StoredEdge {
                    child: user.clone(),
                    parent: team.clone(),
                    expires_at_us: None,
                    granted_by_type: "system".to_owned(),
                    granted_by_id: "0".to_owned(),
                    reason: "seed".to_owned(),
                },
                &actor,
                "seed",
            )
            .await
            .unwrap();
        for g in 0..3 {
            let gid = t * 3 + g;
            let group = EntityUid::new("Group", format!("g{gid}")).unwrap();
            store
                .upsert_entity(StoredEntity::new(group.clone()), &actor, "seed")
                .await
                .unwrap();
            store
                .grant_edge(
                    StoredEdge {
                        child: team.clone(),
                        parent: group.clone(),
                        expires_at_us: None,
                        granted_by_type: "system".to_owned(),
                        granted_by_id: "0".to_owned(),
                        reason: "seed".to_owned(),
                    },
                    &actor,
                    "seed",
                )
                .await
                .unwrap();
            for r in 0..2 {
                let rid = gid * 2 + r;
                let role = EntityUid::new("Role", format!("r{rid}")).unwrap();
                store
                    .upsert_entity(StoredEntity::new(role.clone()), &actor, "seed")
                    .await
                    .unwrap();
                store
                    .grant_edge(
                        StoredEdge {
                            child: group.clone(),
                            parent: role,
                            expires_at_us: None,
                            granted_by_type: "system".to_owned(),
                            granted_by_id: "0".to_owned(),
                            reason: "seed".to_owned(),
                        },
                        &actor,
                        "seed",
                    )
                    .await
                    .unwrap();
            }
        }
    }

    let roots = vec![user];
    let now_us = 1_700_000_000_000_000_i64;
    let first = store.load_closure(&roots, now_us).await.unwrap();
    assert_eq!(first.len(), 61);

    let iters = 100usize;
    let started = Instant::now();
    for _ in 0..iters {
        let out = store.load_closure(black_box(&roots), now_us).await.unwrap();
        black_box(out);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "SQL_LOAD_CLOSURE nodes={} iters={iters} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        first.len(),
        ms * 1_000.0 / iters as f64,
        iters as f64 / (ms / 1_000.0)
    );
}

#[tokio::test]
async fn apply_delta_full_empty_policies_clears_stale_policies_and_deleted_entity_cascades_edges() {
    use crate::auth::engine::store::StoreDelta;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = SqlEntityStore::new(db);
    store.ensure_schema().await.unwrap();

    let actor = Actor::new("AdminUser", "root").unwrap();
    let user = EntityUid::new("User", "u1").unwrap();
    let role = EntityUid::new("Role", "admin").unwrap();
    let full_v1 = StoreDelta {
        authority_id: None,
        revision: 1,
        is_full: true,
        entities: vec![
            StoredEntity::new(user.clone()),
            StoredEntity::new(role.clone()),
        ],
        edges: vec![StoredEdge::new(user.clone(), role.clone(), &actor, "seed")],
        policies: vec![StoredPolicy {
            id: "allow-all".to_owned(),
            source: "permit(principal, action, resource);".to_owned(),
            revision: 1,
            enabled: true,
        }],
        deleted_entities: Vec::new(),
        deleted_edges: Vec::new(),
        ..Default::default()
    };
    store.apply_delta(&full_v1).await.unwrap();
    assert_eq!(store.list_policies().await.unwrap().len(), 1);
    assert_eq!(
        store
            .load_closure(std::slice::from_ref(&user), 0)
            .await
            .unwrap()
            .len(),
        2
    );

    let inc_del_role = StoreDelta {
        authority_id: None,
        revision: 2,
        is_full: false,
        entities: Vec::new(),
        edges: Vec::new(),
        policies: Vec::new(),
        deleted_entities: vec![role.clone()],
        deleted_edges: Vec::new(),
        ..Default::default()
    };
    store.apply_delta(&inc_del_role).await.unwrap();
    let closure_after_del = store
        .load_closure(std::slice::from_ref(&user), 0)
        .await
        .unwrap();
    assert_eq!(closure_after_del.len(), 1);
    assert!(
        closure_after_del[0].parents.is_empty(),
        "deleting role via incremental delta must cascade-delete edges referencing it"
    );

    let full_empty_policies = StoreDelta {
        authority_id: None,
        revision: 3,
        is_full: true,
        entities: vec![StoredEntity::new(user.clone())],
        edges: Vec::new(),
        policies: Vec::new(),
        deleted_entities: Vec::new(),
        deleted_edges: Vec::new(),
        ..Default::default()
    };
    store.apply_delta(&full_empty_policies).await.unwrap();
    assert!(
        store.list_policies().await.unwrap().is_empty(),
        "full snapshot with empty policies must clear previously synced policies"
    );
}
