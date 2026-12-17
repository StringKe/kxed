//! Spoke 收到 Hub 全量快照后，本地 `policies_dir` / 内联策略仍然生效。

use super::support::build_record_registry;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{
    EntityStore, MemoryEntityStore, StoredEdge, StoredEntity, StoredPolicy,
};
use crate::auth::sync::{AppAuthzManifest, AuthSyncSpoke, AuthzDeltaSnapshot};
use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, Authorizer, AuthzRequest, EntityUid, SchemaFragment};
use std::collections::BTreeMap;
use std::sync::Arc;

const LOCAL_POLICY: &str = r#"
@id("local-carol-view")
permit(
    principal == AdminUser::"carol",
    action == Record::Action::"View",
    resource is Record
);
"#;

fn view(principal: &EntityUid) -> AuthzRequest {
    let mut attrs = BTreeMap::new();
    attrs.insert("id".to_owned(), AttrValue::Int(1));
    attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    attrs.insert("owner_id".to_owned(), AttrValue::String("x".to_owned()));
    attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    attrs.insert("amount".to_owned(), AttrValue::Int(10));
    attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    AuthzRequest::new(principal.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), attrs)
}

fn user(uid: &EntityUid) -> StoredEntity {
    StoredEntity::new(uid.clone())
        .with_attr("tenant_id", "t1")
        .with_attr("allowed_visibilities", AttrValue::Set(vec![]))
}

fn spoke() -> (Arc<CedarAuthorizer>, Arc<MemoryEntityStore>, AuthSyncSpoke) {
    let reg = build_record_registry();
    let store = Arc::new(MemoryEntityStore::new());
    let authz = Arc::new(CedarAuthorizer::build(&reg, LOCAL_POLICY, store.clone()).unwrap());
    let manifest = AppAuthzManifest {
        app_slug: "gw-spoke".to_owned(),
        build_version: "1.0.0".to_owned(),
        schema_fragment: SchemaFragment::new(None),
        action_ids: vec!["Record::View".to_owned()],
        display_name: None,
        admin_url: None,
        role_templates: Vec::new(),
    };
    let spoke = AuthSyncSpoke::new(manifest, authz.clone());
    (authz, store, spoke)
}

/// 总台全量快照：alice 经 finance 岗位放行，carol 只有实体、靠子站本地策略放行。
fn full_snapshot(hub_policy_id: &str) -> AuthzDeltaSnapshot {
    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let carol = EntityUid::new("AdminUser", "carol").unwrap();
    let finance = EntityUid::new("Role", "finance").unwrap();
    AuthzDeltaSnapshot {
        authority_id: None,
        revision: 1,
        is_full: true,
        entities: vec![user(&alice), user(&carol)],
        edges: vec![StoredEdge::new(alice, finance, &admin, "grant")],
        policies: vec![StoredPolicy {
            id: hub_policy_id.to_owned(),
            source: format!(
                r#"
                @id("{hub_policy_id}")
                permit(
                    principal in Role::"finance",
                    action == Record::Action::"View",
                    resource is Record
                );
            "#
            ),
            revision: 1,
            enabled: true,
        }],
        deleted_entities: Vec::new(),
        deleted_edges: Vec::new(),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_hub_policy_reusing_a_local_id_fails_the_sync_and_keeps_the_old_snapshot() {
    let (authz, store, spoke) = spoke();

    spoke
        .apply_delta(&full_snapshot("local-carol-view"))
        .await
        .expect_err("a duplicate @id must not compile");

    assert_eq!(authz.revision(), 0);
    assert_eq!(store.authoritative_revision().await.unwrap(), 0);
    assert!(
        store
            .list_entities_by_type("AdminUser")
            .await
            .unwrap()
            .is_empty(),
        "a failed sync must not half-write entities"
    );
}

#[tokio::test]
async fn a_full_hub_snapshot_keeps_the_spoke_local_policies() {
    let (authz, _store, spoke) = spoke();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let carol = EntityUid::new("AdminUser", "carol").unwrap();

    spoke
        .apply_delta(&full_snapshot("hub-finance-view"))
        .await
        .unwrap();

    assert!(
        authz.inspect(&view(&alice)).await.unwrap().is_allowed(),
        "the Hub policy applies"
    );
    assert!(
        authz.inspect(&view(&carol)).await.unwrap().is_allowed(),
        "the local policy survives the full snapshot"
    );
}
