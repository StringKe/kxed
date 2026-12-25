use crate::support::{
    PSK_PRIMARY, app_config, mesh_addr_of, mesh_config, mesh_url, wait_for_peers,
};
use kxed::plugins::auth::{
    AuthPlugin, AuthSyncHub, AuthSyncSpoke, CedarAuthorizer, StoredEdge, StoredEntity, StoredPolicy,
};
use kxed::plugins::mesh::{DEFAULT_MAX_FRAME_BYTES, MeshPlugin};
use kxed::prelude::*;
use kxed_core::audit::Actor;
use kxed_core::auth::{
    ActionSchema, Authorizer, AuthzRequest, EntityTypeSchema, EntityUid, SchemaFragment,
};
use kxed_core::testing::PluginHarness;
use std::collections::BTreeMap;
use std::sync::Arc;

const CONTENT_OPS: &str = "gw_gamestore:content_ops";
/// 每名员工带一段描述，让整份快照远超一帧。
const EMPLOYEES: usize = 600;

fn panel_schema() -> SchemaFragment {
    SchemaFragment::new(None)
        .with_entity(EntityTypeSchema::new("Employee").with_member_of(["Group", "AppRole"]))
        .with_entity(EntityTypeSchema::new("Group").with_member_of(["AppRole"]))
        .with_entity(EntityTypeSchema::new("AppRole"))
        .with_entity(EntityTypeSchema::new("Panel"))
        .with_action(ActionSchema {
            id: "Panel::Action::\"Access\"".to_owned(),
            namespace: "Panel".to_owned(),
            name: "Access".to_owned(),
            principal_types: vec!["Employee".to_owned()],
            resource_types: vec!["Panel".to_owned()],
            read: true,
            write: false,
            sensitive: false,
        })
}

fn uid(kind: &str, id: &str) -> EntityUid {
    EntityUid::new(kind, id).expect("valid entity uid")
}

/// Hub 上：大量员工，外加 `ann -> ops -> content_ops` 这条经组织拿岗位的链和放行它的策略。
async fn seed_hub(cedar: &CedarAuthorizer) {
    let store = cedar.store();
    let admin = Actor::new("Employee", "root").expect("actor");
    for index in 0..EMPLOYEES {
        let entity = StoredEntity::new(uid("Employee", &format!("staff-{index}")))
            .with_metadata_field(
                "display_name",
                format!("Staff member {index} of the store operations department"),
            );
        store
            .upsert_entity(entity, &admin, "seed")
            .await
            .expect("seed employee");
    }
    let (ann, ops, role) = (
        uid("Employee", "ann"),
        uid("Group", "ops"),
        uid("AppRole", CONTENT_OPS),
    );
    for entity in [&ann, &ops, &role] {
        store
            .upsert_entity(StoredEntity::new(entity.clone()), &admin, "seed")
            .await
            .expect("seed chain");
    }
    for (from, to) in [(&ann, &ops), (&ops, &role)] {
        let edge = StoredEdge::new(from.clone(), to.clone(), &admin, "grant");
        store
            .grant_edge(edge, &admin, "grant")
            .await
            .expect("grant edge");
    }
    let policy = StoredPolicy {
        id: "content-ops-panel".to_owned(),
        source: format!(
            r#"@id("content-ops-panel") permit(principal in AppRole::"{CONTENT_OPS}", action == Panel::Action::"Access", resource is Panel);"#
        ),
        revision: 0,
        enabled: true,
    };
    store
        .put_policy(policy, &admin, "publish")
        .await
        .expect("put policy");
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_hub_snapshot_larger_than_one_frame_reaches_the_spoke_and_grants_panel_access() {
    let hub = App::new()
        .without_logging()
        .config(
            app_config("gw_hub", None)
                .with_override("auth.sync.mode", "hub")
                .expect("override"),
        )
        .plugin(MeshPlugin::new().with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "gw-hub-1",
            vec![],
        )))
        .plugin(AuthPlugin::new().with_schema_fragment(panel_schema()))
        .start()
        .await
        .expect("start hub");
    let hub_cedar = hub
        .app()
        .app_state()
        .get::<Arc<CedarAuthorizer>>()
        .expect("hub authorizer");
    seed_hub(&hub_cedar).await;
    let hub_sync = hub
        .app()
        .app_state()
        .get::<AuthSyncHub>()
        .expect("hub sync");
    let full = hub_sync.export_delta(0).await.expect("export");
    let size = serde_json::to_vec(&full).expect("json").len();
    assert!(
        size > DEFAULT_MAX_FRAME_BYTES,
        "snapshot of {size} bytes must not fit one frame"
    );

    let spoke_mesh = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "gw-gamestore-1",
        vec![("gw_hub", vec![mesh_url(mesh_addr_of(&hub))])],
    );
    let mut spoke = PluginHarness::new()
        .config_override("app.slug", "gw_gamestore")
        .config_override("auth.sync.mode", "spoke")
        .config_override("auth.sync.hub_peer", "gw_hub")
        .plugin(MeshPlugin::new().with_config(spoke_mesh))
        .plugin(AuthPlugin::new().with_schema_fragment(panel_schema()))
        .boot()
        .await
        .expect("start spoke");
    let spoke_ctx = AppCtx::new(spoke.app_state());
    wait_for_peers(&spoke_ctx, "gw_hub", 1).await;
    let sync = spoke
        .app_state()
        .get::<AuthSyncSpoke>()
        .expect("spoke sync");
    sync.sync_once_via_mesh()
        .await
        .expect("pull the full snapshot");

    let spoke_cedar = spoke
        .app_state()
        .get::<Arc<CedarAuthorizer>>()
        .expect("spoke authorizer");
    let access = AuthzRequest::new(uid("Employee", "ann"), "Panel::Action::\"Access\"")
        .with_resource(uid("Panel", "admin"), BTreeMap::new());
    assert!(
        spoke_cedar
            .inspect(&access)
            .await
            .expect("inspect")
            .is_allowed()
    );
    let stranger = AuthzRequest::new(uid("Employee", "staff-0"), "Panel::Action::\"Access\"")
        .with_resource(uid("Panel", "admin"), BTreeMap::new());
    assert!(
        !spoke_cedar
            .inspect(&stranger)
            .await
            .expect("inspect")
            .is_allowed()
    );

    spoke.shutdown().await.expect("stop spoke");
    hub.shutdown().await.expect("stop hub");
}
