#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    feature = "auth-sync"
))]
mod concurrent_and_legacy;
#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    feature = "auth-sync"
))]
mod manifest_reregister;

use super::support::build_record_registry;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{
    EntityStore, MemoryEntityStore, StoredEdge, StoredEntity, StoredPolicy, now_utc_us,
};
use crate::auth::sync::{AppAuthzManifest, AuthSyncSpoke, AuthzDeltaSnapshot};
use kxed_core::audit::Actor;
use kxed_core::auth::{
    ActionSchema, AttrValue, Authorizer, AuthzError, AuthzRequest, EntityTypeSchema, EntityUid,
    SchemaFragment, SchemaRegistry,
};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) fn make_manifest(slug: &str) -> AppAuthzManifest {
    AppAuthzManifest {
        app_slug: slug.to_owned(),
        build_version: "1.0.0".to_owned(),
        schema_fragment: SchemaFragment::new(None),
        action_ids: vec!["Record::View".to_owned()],
        display_name: None,
        admin_url: None,
        role_templates: Vec::new(),
    }
}

pub(super) fn make_view_req(principal: &EntityUid) -> AuthzRequest {
    let mut attrs = BTreeMap::new();
    attrs.insert("id".to_owned(), AttrValue::Int(1));
    attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    attrs.insert("owner_id".to_owned(), AttrValue::String("owner".to_owned()));
    attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    attrs.insert("amount".to_owned(), AttrValue::Int(10));
    attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    AuthzRequest::new(principal.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), attrs)
}

pub(super) fn make_user(id: &str) -> StoredEntity {
    StoredEntity::new(EntityUid::new("AdminUser", id).unwrap())
        .with_attr("tenant_id", "t1")
        .with_attr("allowed_visibilities", AttrValue::Set(vec![]))
}

pub(super) fn make_role_policy(policy_id: &str, role_id: &str, revision: u64) -> StoredPolicy {
    StoredPolicy {
        id: policy_id.to_owned(),
        source: format!(
            r#"
            @id("{policy_id}")
            permit(
                principal in Role::"{role_id}",
                action == Record::Action::"View",
                resource is Record
            );
            "#
        ),
        revision,
        enabled: true,
    }
}

pub(super) async fn is_allowed(authz: &CedarAuthorizer, req: &AuthzRequest) -> bool {
    matches!(authz.inspect(req).await, Ok(dec) if dec.is_allowed())
}

pub(super) fn make_full_snapshot(
    authority_id: Option<&str>,
    revision: u64,
    user_id: &str,
    role_id: &str,
    policy_id: &str,
) -> AuthzDeltaSnapshot {
    let admin = Actor::new("AdminUser", "root").unwrap();
    let user = make_user(user_id);
    let role = EntityUid::new("Role", role_id).unwrap();
    AuthzDeltaSnapshot {
        authority_id: authority_id.map(str::to_owned),
        revision,
        is_full: true,
        entities: vec![user.clone(), StoredEntity::new(role.clone())],
        edges: vec![StoredEdge::new(user.uid, role, &admin, "seed grant")],
        policies: vec![make_role_policy(policy_id, role_id, revision)],
        deleted_entities: Vec::new(),
        deleted_edges: Vec::new(),
        ..Default::default()
    }
}

#[tokio::test]
async fn apply_delta_full_with_empty_policies_clears_memory_store_and_authorizer() {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("User")).unwrap();
    reg.register_entity(EntityTypeSchema::new("Doc")).unwrap();
    reg.register_action(ActionSchema {
        id: "Doc::Action::\"Read\"".to_owned(),
        namespace: "Doc".to_owned(),
        name: "Read".to_owned(),
        principal_types: vec!["User".to_owned()],
        resource_types: vec!["Doc".to_owned()],
        read: true,
        write: false,
        sensitive: false,
    })
    .unwrap();

    let store = Arc::new(MemoryEntityStore::new());
    let policy_src =
        r#"@id("allow-read") permit(principal, action == Doc::Action::"Read", resource);"#;
    let authz = Arc::new(CedarAuthorizer::build(&reg, "", store.clone()).unwrap());
    let spoke = AuthSyncSpoke::new(make_manifest("app-a"), Arc::clone(&authz));

    let user = EntityUid::new("User", "u1").unwrap();
    let doc = EntityUid::new("Doc", "d1").unwrap();
    let full_v1 = AuthzDeltaSnapshot {
        authority_id: Some("hub-a".to_owned()),
        revision: 1,
        is_full: true,
        entities: vec![
            StoredEntity::new(user.clone()),
            StoredEntity::new(doc.clone()),
        ],
        edges: Vec::new(),
        policies: vec![StoredPolicy {
            id: "allow-read".to_owned(),
            source: policy_src.to_owned(),
            revision: 1,
            enabled: true,
        }],
        deleted_entities: Vec::new(),
        deleted_edges: Vec::new(),
        ..Default::default()
    };
    spoke.apply_delta(&full_v1).await.unwrap();

    let req = AuthzRequest::new(user.clone(), "Doc::Action::\"Read\"")
        .with_resource(doc.clone(), BTreeMap::new());
    assert!(authz.inspect(&req).await.unwrap().allowed);

    let full_v2_empty_policies = AuthzDeltaSnapshot {
        authority_id: Some("hub-a".to_owned()),
        revision: 2,
        is_full: true,
        entities: vec![StoredEntity::new(user), StoredEntity::new(doc)],
        edges: Vec::new(),
        policies: Vec::new(),
        deleted_entities: Vec::new(),
        deleted_edges: Vec::new(),
        ..Default::default()
    };
    spoke.apply_delta(&full_v2_empty_policies).await.unwrap();

    assert!(store.list_policies().await.unwrap().is_empty());
    assert!(!authz.inspect(&req).await.unwrap().allowed);
    assert_eq!(authz.revision(), 2);
}

async fn verify_authority_switch_and_same_authority_reject(store: Arc<dyn EntityStore>) {
    let reg = build_record_registry();
    let authz = Arc::new(CedarAuthorizer::build(&reg, "", store.clone()).unwrap());
    let spoke = AuthSyncSpoke::new(make_manifest("gw-game"), authz.clone());

    let old_emp = EntityUid::new("AdminUser", "old-emp").unwrap();
    let new_emp = EntityUid::new("AdminUser", "new-emp").unwrap();
    let low_emp = EntityUid::new("AdminUser", "low-emp").unwrap();

    // 1. 安装旧 Hub 实例 A 的 rev=17 快照。
    let snap_a_17 = make_full_snapshot(Some("hub-old"), 17, "old-emp", "old-role", "p-old");
    spoke.apply_delta(&snap_a_17).await.unwrap();
    assert_eq!(
        store.authoritative_state().await.unwrap(),
        (Some("hub-old".to_owned()), 17)
    );
    assert_eq!(authz.authority_id().as_deref(), Some("hub-old"));
    assert_eq!(authz.revision(), 17);
    assert!(
        authz
            .inspect(&make_view_req(&old_emp))
            .await
            .unwrap()
            .is_allowed()
    );

    // 2. 同实例低 revision (10) 与同 revision (17) 均被拒绝，不回退、不清空。
    let snap_a_10 = make_full_snapshot(Some("hub-old"), 10, "low-emp", "low-role", "p-low");
    spoke.apply_delta(&snap_a_10).await.unwrap();
    let snap_a_17_again =
        make_full_snapshot(Some("hub-old"), 17, "low-emp", "low-role", "p-low-17");
    spoke.apply_delta(&snap_a_17_again).await.unwrap();
    assert_eq!(
        store.authoritative_state().await.unwrap(),
        (Some("hub-old".to_owned()), 17)
    );
    assert_eq!(authz.revision(), 17);
    assert!(
        authz
            .inspect(&make_view_req(&old_emp))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(!is_allowed(&authz, &make_view_req(&low_emp)).await);

    // 3. 不同实例却误传增量（is_full = false）必须报错，且不污染旧镜像。
    let bad_cross_inc = AuthzDeltaSnapshot {
        authority_id: Some("hub-new".to_owned()),
        revision: 20,
        is_full: false,
        entities: vec![make_user("new-emp")],
        ..AuthzDeltaSnapshot::default()
    };
    let err = spoke
        .apply_delta(&bad_cross_inc)
        .await
        .expect_err("cross-authority incremental delta must be rejected");
    assert!(matches!(err, AuthzError::Internal(_)), "{err:?}");
    assert_eq!(
        store.authoritative_state().await.unwrap(),
        (Some("hub-old".to_owned()), 17)
    );
    assert!(
        authz
            .inspect(&make_view_req(&old_emp))
            .await
            .unwrap()
            .is_allowed()
    );

    // 4. 同 revision (17) 不同实例 B 全量快照：原子重建，旧员工撤销，新员工放行。
    let snap_b_17 = make_full_snapshot(Some("hub-new"), 17, "new-emp", "new-role", "p-new");
    spoke.apply_delta(&snap_b_17).await.unwrap();
    assert_eq!(
        store.authoritative_state().await.unwrap(),
        (Some("hub-new".to_owned()), 17)
    );
    assert_eq!(authz.authority_id().as_deref(), Some("hub-new"));
    assert_eq!(authz.revision(), 17);
    assert!(
        authz
            .inspect(&make_view_req(&new_emp))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(!is_allowed(&authz, &make_view_req(&old_emp)).await);
    assert!(
        store
            .list_edges_by_child(&old_emp, now_utc_us())
            .await
            .unwrap()
            .is_empty()
    );

    // 5. 低 revision (3) 不同实例 C 全量快照：允许将水位切换至新实例的 3 并重建。
    let snap_c_3 = make_full_snapshot(Some("hub-third"), 3, "low-emp", "low-role", "p-third");
    spoke.apply_delta(&snap_c_3).await.unwrap();
    assert_eq!(
        store.authoritative_state().await.unwrap(),
        (Some("hub-third".to_owned()), 3)
    );
    assert_eq!(authz.authority_id().as_deref(), Some("hub-third"));
    assert_eq!(authz.revision(), 3);
    assert!(
        authz
            .inspect(&make_view_req(&low_emp))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(!is_allowed(&authz, &make_view_req(&new_emp)).await);

    // 6. 切换到全新空 Hub 实例 D（revision = 0）：彻底清除旧实例残留授权。
    let snap_d_0 = AuthzDeltaSnapshot {
        authority_id: Some("hub-empty".to_owned()),
        revision: 0,
        is_full: true,
        ..AuthzDeltaSnapshot::default()
    };
    spoke.apply_delta(&snap_d_0).await.unwrap();
    assert_eq!(
        store.authoritative_state().await.unwrap(),
        (Some("hub-empty".to_owned()), 0)
    );
    assert_eq!(authz.authority_id().as_deref(), Some("hub-empty"));
    assert_eq!(authz.revision(), 0);
    assert!(!is_allowed(&authz, &make_view_req(&low_emp)).await);
    assert!(
        store
            .list_entities_by_type("AdminUser")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn same_revision_different_authority_rebuilds_and_same_authority_rejects_rollback() {
    let mem_store: Arc<dyn EntityStore> = Arc::new(MemoryEntityStore::new());
    verify_authority_switch_and_same_authority_reject(mem_store).await;

    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    {
        use crate::auth::engine::store_sql::SqlEntityStore;
        use sea_orm::Database;

        let db = Database::connect("sqlite::memory:").await.unwrap();
        let sql_store = Arc::new(SqlEntityStore::new(db));
        sql_store.ensure_schema().await.unwrap();
        verify_authority_switch_and_same_authority_reject(sql_store).await;
    }
}
