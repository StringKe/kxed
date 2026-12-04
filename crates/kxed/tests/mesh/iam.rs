use crate::support::{mesh_config, mesh_url, start_node, start_peer, wait_for_peers, PSK_PRIMARY};
use kxed::plugins::mesh::iam::{
    AppCtxMeshIam, AppGrant, AppManifest, MeshIamHub, MeshIamSpoke, PermissionSpec,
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
async fn hub_spoke_end_to_end_rbac_cache_and_millisecond_invalidation() {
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
    .with_roles(["viewer", "editor"])
    .with_permission(PermissionSpec::new("oracle.edit", "Edit Oracle"));

    let billing_manifest = AppManifest::new("billing", "Billing", "https://billing.internal/admin")
        .with_description("Billing console")
        .with_icon("credit-card")
        .with_roles(["viewer", "admin"])
        .with_permission(PermissionSpec::new("billing.refund", "Refund"));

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

    hub_handle
        .grant(
            &hub_mesh,
            AppGrant::new("bob", "acme", "shubh_oracle", "editor")
                .with_permissions(["oracle.edit"]),
        )
        .await
        .expect("grant bob oracle");
    hub_handle
        .grant(
            &hub_mesh,
            AppGrant::wildcard("alice", "acme", "super_admin"),
        )
        .await
        .expect("grant alice super_admin");

    let bob_a = spoke_a
        .app()
        .resolve_mesh_access("bob", "acme")
        .await
        .expect("resolve bob on spoke A");
    assert!(bob_a.has_access());
    assert!(bob_a.has_role("editor"));
    assert!(bob_a.has_permission("oracle.edit"));
    assert!(!bob_a.is_super_admin);
    assert_eq!(bob_a.version, 1);
    assert_eq!(bob_a.accessible_apps.len(), 1);
    assert_eq!(bob_a.accessible_apps[0].app_slug, "shubh_oracle");

    // 绕过广播直接改写底层存储以验证 Spoke A 下一次 resolve 命中本地 Moka 缓存（零网络 RPC）。
    hub_handle
        .store()
        .upsert_grant(
            AppGrant::new("bob", "acme", "shubh_oracle", "editor")
                .with_permissions(["oracle.edit", "oracle.hidden"]),
        )
        .await
        .expect("direct store bump");
    let bob_a_cached = spoke_a
        .app()
        .resolve_mesh_access("bob", "acme")
        .await
        .expect("cached resolve bob on spoke A");
    assert_eq!(bob_a_cached.version, 1);
    assert!(!bob_a_cached.has_permission("oracle.hidden"));

    let bob_b = spoke_b
        .app()
        .resolve_mesh_access("bob", "acme")
        .await
        .expect("resolve bob on spoke B");
    assert!(!bob_b.has_access());
    assert_eq!(bob_b.accessible_apps.len(), 1);
    assert_eq!(bob_b.accessible_apps[0].app_slug, "shubh_oracle");

    let bob_other_tenant = spoke_a
        .app()
        .resolve_mesh_access("bob", "other")
        .await
        .expect("resolve bob other tenant");
    assert!(!bob_other_tenant.has_access());
    assert!(bob_other_tenant.accessible_apps.is_empty());

    let alice_a = spoke_a
        .app()
        .resolve_mesh_access("alice", "acme")
        .await
        .expect("resolve alice on spoke A");
    let alice_b = spoke_b
        .app()
        .resolve_mesh_access("alice", "acme")
        .await
        .expect("resolve alice on spoke B");
    assert!(alice_a.has_access() && alice_a.is_super_admin);
    assert!(alice_b.has_access() && alice_b.is_super_admin);
    assert_eq!(alice_a.accessible_apps.len(), 2);
    assert_eq!(alice_b.accessible_apps.len(), 2);

    // 新增非通配授权（为 bob 授予 billing）：Spoke A 侧栏缓存的 accessible_apps 亦须毫秒级同步更新。
    let nav_grant_started = Instant::now();
    hub_handle
        .grant(&hub_mesh, AppGrant::new("bob", "acme", "billing", "viewer"))
        .await
        .expect("grant bob billing");
    let bob_a_after_billing_grant = spoke_a
        .app()
        .resolve_mesh_access("bob", "acme")
        .await
        .expect("resolve bob on spoke A after billing grant");
    let nav_slugs_added: Vec<&str> = bob_a_after_billing_grant
        .accessible_apps
        .iter()
        .map(|app| app.app_slug.as_str())
        .collect();
    assert_eq!(nav_slugs_added, vec!["billing", "shubh_oracle"]);
    assert!(nav_grant_started.elapsed() < EVENT_LIMIT);

    // 撤销非通配授权（撤销 bob 的 billing）：Spoke A 侧栏缓存的 accessible_apps 亦须毫秒级同步移除。
    let nav_revoke_started = Instant::now();
    let revoked_billing = hub_handle
        .revoke(&hub_mesh, "bob", "acme", "billing")
        .await
        .expect("revoke bob billing");
    assert!(revoked_billing);
    let bob_a_after_billing_revoke = spoke_a
        .app()
        .resolve_mesh_access("bob", "acme")
        .await
        .expect("resolve bob on spoke A after billing revoke");
    let nav_slugs_removed: Vec<&str> = bob_a_after_billing_revoke
        .accessible_apps
        .iter()
        .map(|app| app.app_slug.as_str())
        .collect();
    assert_eq!(nav_slugs_removed, vec!["shubh_oracle"]);
    assert!(nav_revoke_started.elapsed() < EVENT_LIMIT);

    // 封号/全量撤销触发 Hub broadcast_all("iam.invalidate")，Spoke A 缓存毫秒级失效（无需等待 60s TTL）。
    let started = Instant::now();
    let removed = hub_handle
        .revoke_user_all(&hub_mesh, "bob")
        .await
        .expect("revoke bob all");
    assert_eq!(removed, 1);

    let bob_a_after = spoke_a
        .app()
        .resolve_mesh_access("bob", "acme")
        .await
        .expect("resolve bob after revoke");
    assert!(!bob_a_after.has_access());
    assert!(bob_a_after.accessible_apps.is_empty());
    assert!(
        started.elapsed() < EVENT_LIMIT,
        "cache invalidation should take milliseconds, not TTL"
    );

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
                    .with_roles(["operator"]),
            )),
    )
    .await;

    wait_for_peers(hub.app(), "growth", 1).await;
    let hub_handle = hub.app().iam_hub().expect("lazy sql hub registered");
    let apps = wait_for_registered_apps(&hub_handle, 1).await;
    assert_eq!(apps[0].app_slug, "growth");

    hub_handle
        .grant(
            &hub.app().mesh(),
            AppGrant::new("u42", "t1", "growth", "operator").with_permissions(["campaign.write"]),
        )
        .await
        .expect("grant on lazy sql hub");

    let access = spoke
        .app()
        .resolve_mesh_access("u42", "t1")
        .await
        .expect("resolve access via lazy sql hub");
    assert!(access.has_access());
    assert!(access.has_role("operator"));
    assert!(access.has_permission("campaign.write"));

    spoke.shutdown().await;
    let _ = hub.shutdown().await;
}
