use crate::support::{mesh_config, mesh_url, start_node, start_peer, wait_for_peers, PSK_PRIMARY};
use kxed::plugins::mesh::iam::{
    AppCtxMeshIam, AppManifest, IamRole, MeshIamHub, MeshIamSpoke, PermissionSpec,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshPlugin};
use kxed_core::testing::EVENT_LIMIT;
use std::time::{Duration, Instant};

async fn wait_for_registered_apps(hub: &MeshIamHub, expected: usize) -> Vec<AppManifest> {
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let apps = hub.registered_apps().await.expect("list registered apps");
        if apps.len() >= expected {
            return apps;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {expected} registered apps; current={apps:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn hub_spoke_end_to_end_standard_rbac_multi_role_and_role_update_invalidation() {
    let hub_iam = MeshIamHub::in_memory();
    let hub_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &["shubh_oracle", "billing"],
        "hub-1",
        vec![],
    );
    let hub = start_node(
        "hub",
        None,
        MeshPlugin::new()
            .with_config(hub_cfg)
            .with_iam_hub(hub_iam.clone()),
    )
    .await;
    let hub_url = mesh_url(hub.http_addr());

    let oracle_manifest = AppManifest::new(
        "shubh_oracle",
        "Shubh Oracle",
        "https://oracle.internal/admin",
    )
    .with_description("Oracle operations")
    .with_icon("sparkles")
    .with_permission(PermissionSpec::new(
        "shubh_oracle:ops:page:edit",
        "Edit Oracle",
    ))
    .with_permission(PermissionSpec::new(
        "shubh_oracle:ops:page:publish",
        "Publish Oracle",
    ));

    let billing_manifest = AppManifest::new("billing", "Billing", "https://billing.internal/admin")
        .with_description("Billing console")
        .with_icon("credit-card")
        .with_permission(PermissionSpec::new("billing:fin:invoice:refund", "Refund"));

    let spoke_a = start_peer(
        "shubh_oracle",
        MeshPlugin::new()
            .with_config(mesh_config(
                PSK_PRIMARY,
                &[],
                &["hub"],
                "oracle-1",
                vec![("hub", vec![hub_url.clone()])],
            ))
            .with_iam_spoke(
                MeshIamSpoke::new("hub", oracle_manifest).with_cache_ttl(Duration::from_secs(60)),
            ),
    )
    .await;

    let spoke_b = start_peer(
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

    wait_for_peers(hub.app(), "shubh_oracle", 1).await;
    wait_for_peers(hub.app(), "billing", 1).await;

    let apps = wait_for_registered_apps(&hub_iam, 2).await;
    let slugs: Vec<&str> = apps.iter().map(|a| a.app_slug.as_str()).collect();
    assert_eq!(slugs, vec!["billing", "shubh_oracle"]);

    let hub_handle = hub.app().iam_hub().expect("hub handle from ctx");
    let hub_mesh = hub.app().mesh();

    let editor = hub_handle
        .upsert_role(
            Some(&hub_mesh),
            IamRole::new("oracle_editor", "Oracle Editor")
                .with_permission("shubh_oracle:ops:page:edit"),
        )
        .await
        .expect("create oracle_editor");
    let publisher = hub_handle
        .upsert_role(
            Some(&hub_mesh),
            IamRole::new("oracle_publisher", "Oracle Publisher")
                .with_permission("shubh_oracle:ops:page:publish"),
        )
        .await
        .expect("create oracle_publisher");
    let super_admin = hub_handle
        .upsert_role(
            Some(&hub_mesh),
            IamRole::super_admin("super_admin", "Super Admin"),
        )
        .await
        .expect("create super_admin");

    // 多角色叠加绑定给 bob。
    hub_handle
        .set_user_roles_in_tenant(
            Some(&hub_mesh),
            "bob",
            "acme",
            &[editor.id.clone(), publisher.id.clone()],
        )
        .await
        .expect("assign bob two roles");
    hub_handle
        .assign_role_in_tenant(Some(&hub_mesh), "alice", "acme", &super_admin.id)
        .await
        .expect("assign alice super_admin");

    let bob_a = spoke_a
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("resolve bob on spoke A");
    assert!(bob_a.has_access());
    assert_eq!(bob_a.roles, vec!["oracle_editor", "oracle_publisher"]);
    assert!(bob_a.has_role("oracle_editor"));
    assert!(bob_a.has_role("oracle_publisher"));
    assert!(bob_a.can_quad("shubh_oracle", "ops", "page", "edit"));
    assert!(bob_a.can_quad("shubh_oracle", "ops", "page", "publish"));
    assert!(!bob_a.is_super_admin);
    assert_eq!(bob_a.accessible_apps.len(), 1);
    assert_eq!(bob_a.accessible_apps[0].app_slug, "shubh_oracle");

    // 预热 bob 在 spoke_b 的缓存（当前无 billing 权限）。
    let bob_b = spoke_b
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("resolve bob on spoke B");
    assert!(!bob_b.has_access());

    // 关键验证：修改角色权限（给 oracle_editor 增加 billing 权限变为跨应用角色）-> 自动计算受影响用户并毫秒级广播失效！
    let started = Instant::now();
    hub_handle
        .upsert_role(
            Some(&hub_mesh),
            IamRole::new("oracle_editor", "Oracle Editor & Billing")
                .with_permissions(["shubh_oracle:ops:page:edit", "billing:fin:invoice:refund"]),
        )
        .await
        .expect("update oracle_editor permissions");

    let bob_b_after = spoke_b
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("resolve bob on spoke B after role edit");
    assert!(bob_b_after.has_access());
    assert!(bob_b_after.can_quad("billing", "fin", "invoice", "refund"));
    let nav_slugs: Vec<&str> = bob_b_after
        .accessible_apps
        .iter()
        .map(|a| a.app_slug.as_str())
        .collect();
    assert_eq!(nav_slugs, vec!["billing", "shubh_oracle"]);
    assert!(started.elapsed() < EVENT_LIMIT);

    // 删除角色 -> 级联解绑并自动广播失效。
    assert!(hub_handle
        .delete_role(Some(&hub_mesh), &editor.id)
        .await
        .expect("delete oracle_editor"));
    let bob_b_revoked = spoke_b
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("resolve bob on spoke B after role delete");
    assert!(!bob_b_revoked.has_access());
    assert_eq!(bob_b_revoked.accessible_apps.len(), 1);

    // 超管角色访问全部应用。
    let alice_b = spoke_b
        .app()
        .resolve_mesh_access_in_tenant("alice", "acme")
        .await
        .expect("resolve alice on spoke B");
    assert!(alice_b.has_access() && alice_b.is_super_admin);
    assert_eq!(alice_b.accessible_apps.len(), 2);

    // 封号全量撤销。
    let removed = hub_handle
        .revoke_user_all(Some(&hub_mesh), "bob")
        .await
        .expect("revoke bob all");
    assert_eq!(removed, 1);
    let bob_a_after = spoke_a
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("resolve bob after revoke");
    assert!(!bob_a_after.has_access());
    assert!(bob_a_after.accessible_apps.is_empty());

    spoke_a.shutdown().await;
    spoke_b.shutdown().await;
    let _ = hub.shutdown().await;
}

#[cfg(all(feature = "mesh-iam-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn lazy_sql_hub_auto_migrates_and_serves_spoke() {
    use crate::support::app_config;
    use kxed::plugins::seaorm::SeaOrmPlugin;
    use kxed::App;

    let hub_cfg = mesh_config(PSK_PRIMARY, &[], &["growth"], "hub-sql-1", vec![]);
    let hub = App::new()
        .without_logging()
        .config(
            app_config("iam_hub", None)
                .with_override("database.url", "sqlite::memory:")
                .expect("database.url"),
        )
        .plugin(MeshPlugin::new().with_config(hub_cfg).with_iam_hub_sql())
        .plugin(SeaOrmPlugin::new())
        .start()
        .await
        .expect("start lazy sql hub");
    let hub_url = mesh_url(hub.http_addr());

    let spoke = start_peer(
        "growth",
        MeshPlugin::new()
            .with_config(mesh_config(
                PSK_PRIMARY,
                &[],
                &["iam_hub"],
                "growth-1",
                vec![("iam_hub", vec![hub_url])],
            ))
            .with_iam_spoke(MeshIamSpoke::new(
                "iam_hub",
                AppManifest::new("growth", "Growth", "https://growth.internal/admin")
                    .with_permission(PermissionSpec::new(
                        "growth:mkt:campaign:write",
                        "Write Campaign",
                    )),
            )),
    )
    .await;

    wait_for_peers(hub.app(), "growth", 1).await;
    let hub_handle = hub.app().iam_hub().expect("lazy sql hub registered");
    let apps = wait_for_registered_apps(&hub_handle, 1).await;
    assert_eq!(apps[0].app_slug, "growth");

    let op_role = hub_handle
        .upsert_role(
            Some(&hub.app().mesh()),
            IamRole::new("operator", "Operator").with_permission("growth:mkt:campaign:write"),
        )
        .await
        .expect("upsert operator role");
    hub_handle
        .assign_role_in_tenant(Some(&hub.app().mesh()), "u42", "t1", &op_role.id)
        .await
        .expect("assign operator role");

    let access = spoke
        .app()
        .resolve_mesh_access_in_tenant("u42", "t1")
        .await
        .expect("resolve access via lazy sql hub");
    assert!(access.has_access());
    assert!(access.has_role("operator"));
    assert!(access.can_quad("growth", "mkt", "campaign", "write"));

    spoke.shutdown().await;
    let _ = hub.shutdown().await;
}

#[tokio::test]
async fn hub_write_methods_decouple_persistence_from_broadcast() {
    let hub_iam = MeshIamHub::in_memory();
    let hub_cfg = mesh_config(PSK_PRIMARY, &[], &["docs"], "hub-decouple-1", vec![]);
    let hub = start_node(
        "hub",
        None,
        MeshPlugin::new()
            .with_config(hub_cfg)
            .with_iam_hub(hub_iam.clone()),
    )
    .await;
    let hub_url = mesh_url(hub.http_addr());

    let manifest = AppManifest::new("docs", "Docs", "https://docs.example.com/admin")
        .with_permission(PermissionSpec::new("docs:page:read", "Read"))
        .with_permission(PermissionSpec::new("docs:page:write", "Write"));
    let spoke = start_peer(
        "docs",
        MeshPlugin::new()
            .with_config(mesh_config(
                PSK_PRIMARY,
                &[],
                &["hub"],
                "docs-1",
                vec![("hub", vec![hub_url])],
            ))
            .with_iam_spoke(
                MeshIamSpoke::new("hub", manifest).with_cache_ttl(Duration::from_secs(60)),
            ),
    )
    .await;

    wait_for_peers(hub.app(), "docs", 1).await;
    let hub_handle = hub.app().iam_hub().expect("hub handle");
    let _ = wait_for_registered_apps(&hub_handle, 1).await;
    let hub_mesh = hub.app().mesh();

    // 1. 关闭广播（mesh = None）创建角色并绑定用户：落库成功，但 Spoke 预热的空缓存不会被驱逐。
    let before = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("warm empty cache");
    assert!(!before.has_access());

    let reader = hub_handle
        .upsert_role(
            None,
            IamRole::new("docs_reader", "Docs Reader").with_permission("docs:page:read"),
        )
        .await
        .expect("local upsert_role");
    assert!(hub_handle
        .assign_role_in_tenant(None, "bob", "acme", &reader.id)
        .await
        .expect("local assign_role"));
    // Hub 侧落库已生效。
    assert_eq!(
        hub_handle
            .list_user_roles_in_tenant("bob", "acme")
            .await
            .unwrap()
            .len(),
        1
    );
    // 短暂等待确认无广播送达，Spoke 仍命中旧缓存。
    tokio::time::sleep(Duration::from_millis(80)).await;
    let still_cached = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("cache should remain intact when broadcast disabled");
    assert!(!still_cached.has_access());

    // 2. 开启广播（Some(&hub_mesh)）更新角色权限 -> Spoke 缓存即时失效并读到最新权限。
    let writer = hub_handle
        .upsert_role(
            Some(&hub_mesh),
            IamRole::new("docs_reader", "Docs Editor")
                .with_permissions(["docs:page:read", "docs:page:write"]),
        )
        .await
        .expect("broadcast upsert_role");
    let refreshed = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("refreshed access after broadcast");
    assert!(refreshed.has_access());
    assert!(refreshed.has_permission("docs:page:write"));

    // 3. 关闭广播执行 unassign_role / set_user_roles / revoke_user_all / delete_role：落库生效但不驱逐缓存。
    assert!(hub_handle
        .unassign_role_in_tenant(None, "bob", "acme", &writer.id)
        .await
        .expect("local unassign_role"));
    assert!(hub_handle
        .list_user_roles_in_tenant("bob", "acme")
        .await
        .unwrap()
        .is_empty());
    let still_allowed = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("still cached after local unassign");
    assert!(still_allowed.has_access());

    hub_handle
        .set_user_roles_in_tenant(None, "bob", "acme", std::slice::from_ref(&writer.id))
        .await
        .expect("local set_user_roles");
    assert_eq!(hub_handle.revoke_user_all(None, "bob").await.unwrap(), 1);
    assert!(hub_handle.delete_role(None, &writer.id).await.unwrap());
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .unwrap()
        .has_access());

    // 4. 开启广播调用 revoke_user_all -> 驱逐缓存，Spoke 立即看到已清空。
    assert_eq!(
        hub_handle
            .revoke_user_all(Some(&hub_mesh), "bob")
            .await
            .unwrap(),
        0
    );
    let final_access = spoke
        .app()
        .resolve_mesh_access_in_tenant("bob", "acme")
        .await
        .expect("revoked after broadcast");
    assert!(!final_access.has_access());

    spoke.shutdown().await;
    let _ = hub.shutdown().await;
}
