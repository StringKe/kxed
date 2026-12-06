#![cfg(all(feature = "mesh-iam", feature = "livecell-fly"))]

use super::support::{mesh_config, mesh_url, start_node, start_peer, wait_for_peers, PSK_PRIMARY};
use kxed::plugins::livecell::fly::account::Operators;
use kxed::plugins::livecell::fly::sdui::Viewer;
use kxed::plugins::livecell::fly::{ResourceContract, ResourceError};
use kxed::plugins::mesh::iam::{
    AppCtxMeshIam, AppManifest, IamRolesResource, IamUserRolesResource, MeshIamHub, MeshIamSpoke,
    PermissionSpec, DEFAULT_TENANT_ID,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshPlugin};
use kxed_core::testing::EVENT_LIMIT;
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

#[tokio::test]
async fn iam_fly_resources_broadcast_check_toggle_and_hot_switch() {
    let hub_iam = MeshIamHub::in_memory();
    let hub = start_node(
        "hub",
        None,
        MeshPlugin::new()
            .with_config(mesh_config(PSK_PRIMARY, &[], &["billing"], "hub-1", vec![]))
            .with_iam_hub(hub_iam.clone()),
    )
    .await;
    let hub_url = mesh_url(hub.http_addr());

    let billing_manifest = AppManifest::new("billing", "Billing", "https://billing.local/admin")
        .with_permission(PermissionSpec::new("billing:read", "Read"))
        .with_permission(PermissionSpec::new("billing:write", "Write"));
    let spoke = start_peer(
        "billing",
        MeshPlugin::new()
            .with_config(mesh_config(
                PSK_PRIMARY,
                &[],
                &["hub"],
                "billing-1",
                vec![("hub", vec![hub_url])],
            ))
            .with_iam_spoke(
                MeshIamSpoke::new("hub", billing_manifest).with_cache_ttl(Duration::from_secs(60)),
            ),
    )
    .await;
    wait_for_peers(hub.app(), "billing", 1).await;
    let deadline = Instant::now() + EVENT_LIMIT;
    while hub_iam.registered_apps().await.unwrap().is_empty() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for app registration"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let operators = Operators::in_tenant(DEFAULT_TENANT_ID, ["admin"]);
    let role_of = |viewer: Viewer| async move {
        Ok::<Option<String>, ResourceError>(
            (viewer.subject() == Some("alice")).then(|| "admin".to_owned()),
        )
    };
    let op = Viewer::authenticated("alice").with_tenant(DEFAULT_TENANT_ID);

    // 1. 默认广播开启：改角色与改用户角色绑定立即使子站缓存失效
    let default_roles = IamRolesResource::new(
        hub_iam.clone(),
        hub.app().mesh(),
        operators.clone(),
        role_of,
    )
    .unwrap();
    let default_user_roles = IamUserRolesResource::new(
        hub_iam.clone(),
        hub.app().mesh(),
        operators.clone(),
        role_of,
    )
    .unwrap();

    let role_id = default_roles
        .create(
            &op,
            &json!({ "slug": "ops", "name": "Ops", "permissions": ["billing:read"] }),
        )
        .await
        .unwrap();
    let binding_id = default_user_roles
        .create(&op, &json!({ "user_id": "bob", "role_ids": [&role_id] }))
        .await
        .unwrap();

    let access_v1 = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", DEFAULT_TENANT_ID)
        .await
        .unwrap();
    assert!(access_v1.has_permission("billing:read"));
    assert!(!access_v1.has_permission("billing:write"));

    default_roles
        .update(
            &op,
            &role_id,
            &json!({
                "slug": "ops",
                "name": "Ops",
                "permissions": ["billing:read", "billing:write"]
            }),
        )
        .await
        .unwrap();
    let access_v2 = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", DEFAULT_TENANT_ID)
        .await
        .unwrap();
    assert!(
        access_v2.has_permission("billing:write"),
        "default broadcast must invalidate spoke cache immediately"
    );

    // 2. 钩子返回 false：仅落库不发广播，子站继续命中旧缓存
    let broadcast_enabled = Arc::new(AtomicBool::new(false));
    let flag_roles = Arc::clone(&broadcast_enabled);
    let flag_user_roles = Arc::clone(&broadcast_enabled);
    let gated_roles = IamRolesResource::new(
        hub_iam.clone(),
        hub.app().mesh(),
        operators.clone(),
        role_of,
    )
    .unwrap()
    .with_broadcast_check(move || flag_roles.load(Ordering::Relaxed));
    let gated_user_roles =
        IamUserRolesResource::new(hub_iam.clone(), hub.app().mesh(), operators, role_of)
            .unwrap()
            .with_broadcast_check(move || flag_user_roles.load(Ordering::Relaxed));

    gated_roles
        .update(
            &op,
            &role_id,
            &json!({ "slug": "ops", "name": "Ops", "permissions": ["billing:read"] }),
        )
        .await
        .unwrap();
    assert_eq!(
        gated_roles.find(&op, &role_id).await.unwrap()["permissions_count"],
        1
    );
    let cached_after_role_edit = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", DEFAULT_TENANT_ID)
        .await
        .unwrap();
    assert!(
        cached_after_role_edit.has_permission("billing:write"),
        "hook=false must persist without broadcasting invalidation"
    );

    gated_user_roles
        .update(&op, &binding_id, &json!({ "role_ids": [] }))
        .await
        .unwrap();
    assert!(gated_user_roles.find(&op, &binding_id).await.is_err());
    let cached_after_unbind = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", DEFAULT_TENANT_ID)
        .await
        .unwrap();
    assert!(
        cached_after_unbind.has_access(),
        "hook=false on user_roles update must not invalidate spoke cache"
    );

    gated_roles.delete(&op, &role_id).await.unwrap();
    assert!(gated_roles.find(&op, &role_id).await.is_err());
    let cached_after_role_delete = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", DEFAULT_TENANT_ID)
        .await
        .unwrap();
    assert!(
        cached_after_role_delete.has_access(),
        "hook=false on role delete must not invalidate spoke cache"
    );

    // 3. 动态热切换为 true：恢复广播并立即驱逐子站缓存
    broadcast_enabled.store(true, Ordering::Relaxed);
    let role2_id = gated_roles
        .create(
            &op,
            &json!({ "slug": "ops2", "name": "Ops 2", "permissions": ["billing:read"] }),
        )
        .await
        .unwrap();
    let binding2_id = gated_user_roles
        .create(&op, &json!({ "user_id": "bob", "role_ids": [&role2_id] }))
        .await
        .unwrap();

    let refreshed = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", DEFAULT_TENANT_ID)
        .await
        .unwrap();
    assert!(refreshed.has_permission("billing:read"));
    assert!(
        !refreshed.has_permission("billing:write"),
        "hot-switching hook to true must resume broadcast and refresh spoke cache"
    );

    gated_user_roles.delete(&op, &binding2_id).await.unwrap();
    let revoked = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", DEFAULT_TENANT_ID)
        .await
        .unwrap();
    assert!(
        !revoked.has_access(),
        "hook=true on user_roles delete must broadcast revocation"
    );

    spoke.shutdown().await;
    hub.shutdown().await.unwrap();
}
