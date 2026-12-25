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

#[tokio::test]
async fn changing_hubs_and_rejected_snapshots_preserve_local_and_authoritative_permissions() {
    use crate::proptest_support::Rng;

    let (authz, store, spoke) = spoke();
    let alice = view(&EntityUid::new("AdminUser", "alice").unwrap());
    let carol = view(&EntityUid::new("AdminUser", "carol").unwrap());
    let mut rng = Rng::new(0x53e3_89e3);
    let mut authority = "hub-a";
    let mut revision = 1;
    let mut granted = true;
    let mut initial = full_snapshot("initial");
    initial.authority_id = Some(authority.to_owned());
    spoke.apply_delta(&initial).await.unwrap();

    for step in 0..48 {
        let next = *rng.choose(&["hub-a", "hub-b", "hub-c"]);
        let incoming = *rng.choose(&[1, revision, revision + 1, revision + 3]);
        let switched = authority != next;
        let mut delta = full_snapshot(&format!("role-{step}"));
        delta.authority_id = Some(next.to_owned());
        delta.revision = incoming;
        delta.policies[0].revision = incoming;

        if switched {
            delta.is_full = false;
            assert!(spoke.apply_delta(&delta).await.is_err(), "step={step}");
            delta.is_full = true;
        }
        if switched || incoming > revision {
            let mut broken = delta.clone();
            broken.policies[0].source = LOCAL_POLICY.to_owned();
            assert!(spoke.apply_delta(&broken).await.is_err(), "step={step}");
            assert_eq!(
                store.authoritative_state().await.unwrap(),
                (Some(authority.into()), revision)
            );
            assert_eq!(authz.inspect(&alice).await.unwrap().is_allowed(), granted);
            assert!(authz.inspect(&carol).await.unwrap().is_allowed());
        }
        let permit = rng.bool();
        if !permit {
            delta.policies.clear();
        }
        spoke.apply_delta(&delta).await.unwrap();
        if switched || incoming > revision {
            (authority, revision, granted) = (next, incoming, permit);
        }
        let expected = (Some(authority.to_owned()), revision);
        assert_eq!(
            store.authoritative_state().await.unwrap(),
            expected,
            "step={step}"
        );
        assert_eq!(
            (authz.authority_id(), authz.revision()),
            expected,
            "step={step}"
        );
        assert_eq!(
            authz.inspect(&alice).await.unwrap().is_allowed(),
            granted,
            "step={step}"
        );
        assert!(
            authz.inspect(&carol).await.unwrap().is_allowed(),
            "step={step}"
        );
    }
}

#[tokio::test]
async fn chunked_snapshots_publish_only_after_the_declared_length_is_received() {
    use crate::auth::engine::StoreDelta;
    use crate::auth::sync::{AuthSyncHub, MESH_METHOD_PULL_DELTA, PullDeltaRequest};
    use crate::mesh::{DEFAULT_MAX_FRAME_BYTES, plugin::test_mesh_loopback_pair};
    use crate::proptest_support::Rng;
    use kxed_core::AppErr;

    let mut rng = Rng::new(0xbd3d_cbc2);
    for index in 0..8 {
        let (authz, store, spoke) = spoke();
        let alice = EntityUid::new("AdminUser", "alice").unwrap();
        let source = Arc::new(MemoryEntityStore::new());
        let hub = Arc::new(AuthSyncHub::new(Arc::new(
            CedarAuthorizer::build(&build_record_registry(), "", source.clone()).unwrap(),
        )));
        let mut full = full_snapshot("reader");
        let size = DEFAULT_MAX_FRAME_BYTES * rng.range(1, 3) + rng.range(0, 256);
        let label = "条目".repeat(size / "条目".len() + 1);
        full.entities[0] = user(&alice).with_metadata_field("label", label.clone());
        source.apply_delta(&StoreDelta::from(&full)).await.unwrap();
        let wire = serde_json::to_vec(&hub.export_delta(0).await.unwrap()).unwrap();
        assert!(wire.len() > DEFAULT_MAX_FRAME_BYTES);

        let ((_peer, handlers), (mesh, _)) = test_mesh_loopback_pair("hub", "gw-spoke");
        let offset = rng.range(1, 2048);
        let expected = if index % 2 == 0 {
            wire.len() - offset
        } else {
            wire.len() + offset
        };
        let chunk_size = rng.range(2048, 8192);
        handlers.register_stream(
            MESH_METHOD_PULL_DELTA,
            move |_, _: PullDeltaRequest, stream| {
                let bytes = wire.clone();
                async move {
                    stream
                        .send(&(expected as u64))
                        .await
                        .map_err(|e| AppErr::internal(e.to_string()))?;
                    for chunk in bytes.chunks(chunk_size) {
                        stream
                            .send_bytes(chunk.to_vec())
                            .await
                            .map_err(|e| AppErr::internal(e.to_string()))?;
                    }
                    stream.close().map_err(|e| AppErr::internal(e.to_string()))
                }
            },
        );
        spoke.attach_mesh(mesh);
        let err = spoke.sync_once_via_mesh().await.unwrap_err();
        assert!(
            err.to_string().contains(&format!("expected {expected}")),
            "{err}"
        );
        assert_eq!(store.authoritative_revision().await.unwrap(), 0);
        assert!(
            store
                .list_entities_by_type("AdminUser")
                .await
                .unwrap()
                .is_empty()
        );

        let ((hub_mesh, handlers), (mesh, _)) = test_mesh_loopback_pair("hub", "gw-spoke");
        hub.attach_mesh(hub_mesh);
        AuthSyncHub::install_mesh_handlers(&hub, &handlers);
        spoke.attach_mesh(mesh);
        assert!(spoke.sync_once_via_mesh().await.unwrap());
        let users = store.list_entities_by_type("AdminUser").await.unwrap();
        let found = users.iter().find(|row| row.uid == alice).unwrap();
        assert_eq!(found.metadata_value()["label"], label);
        assert!(authz.inspect(&view(&alice)).await.unwrap().is_allowed());
    }
}
