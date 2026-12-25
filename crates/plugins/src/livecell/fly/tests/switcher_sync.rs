use crate::livecell::fly::{
    SwitcherAppEntry, filter_switcher_entries, is_loopback_url, is_public_https_url,
    is_safe_switcher_url, is_strict_production_app,
};
use kxed_core::crypto::AppConfig;

#[test]
fn switcher_url_validation_rejects_loopback_and_unsafe_urls_in_strict_production() {
    for loopback in [
        "http://localhost:8080/admin",
        "https://localhost/admin",
        "https://sub.localhost/admin",
        "https://127.0.0.1:8080/admin",
        "https://127.0.0.2/admin",
        "https://[::1]:8443/admin",
        "https://0.0.0.0/admin",
    ] {
        assert!(
            is_loopback_url(loopback),
            "must detect loopback: {loopback}"
        );
        assert!(
            !is_public_https_url(loopback),
            "must reject loopback as public https: {loopback}"
        );
        assert!(
            !is_safe_switcher_url(loopback, true),
            "strict production must reject: {loopback}"
        );
    }

    for unsafe_url in [
        "",
        "javascript:alert(1)",
        "data:text/html,hi",
        "http://app.example.com/admin",
        "https://app.example.com/admin\r\nX-Injected: 1",
    ] {
        assert!(
            !is_safe_switcher_url(unsafe_url, true),
            "strict production must reject: {unsafe_url}"
        );
    }

    assert!(is_public_https_url("https://attr.example.com/admin"));
    assert!(is_safe_switcher_url("https://attr.example.com/admin", true));
    assert!(is_safe_switcher_url("http://127.0.0.1:18080/admin", false));
    assert!(is_safe_switcher_url("/admin", false));
    assert!(!is_safe_switcher_url("javascript:alert(1)", false));

    let prod_cfg: AppConfig =
        serde_json::from_value(serde_json::json!({ "url": "https://hub.example.com" })).unwrap();
    let local_cfg: AppConfig =
        serde_json::from_value(serde_json::json!({ "url": "http://127.0.0.1:18000" })).unwrap();
    assert!(is_strict_production_app(&prod_cfg));
    assert!(!is_strict_production_app(&local_cfg));

    let filtered = filter_switcher_entries(
        vec![
            SwitcherAppEntry {
                slug: "b".to_owned(),
                name: "Beta".to_owned(),
                admin_url: "https://beta.example.com/admin".to_owned(),
                description: None,
                category: None,
                order: 20,
            },
            SwitcherAppEntry {
                slug: "local".to_owned(),
                name: "Local".to_owned(),
                admin_url: "http://127.0.0.1:9000/admin".to_owned(),
                description: None,
                category: None,
                order: 1,
            },
            SwitcherAppEntry {
                slug: "a".to_owned(),
                name: "Alpha".to_owned(),
                admin_url: "https://alpha.example.com/admin".to_owned(),
                description: None,
                category: None,
                order: 10,
            },
        ],
        true,
    );
    let slugs: Vec<&str> = filtered.iter().map(|e| e.slug.as_str()).collect();
    assert_eq!(slugs, vec!["a", "b"]);
}

#[cfg(feature = "mesh")]
#[tokio::test]
async fn fly_switcher_hub_spoke_sync_enforces_acl_and_strict_production_sanitization() {
    use crate::livecell::fly::tests::service::Directory;
    use crate::livecell::fly::{
        FlyAccounts, FlySwitcherHub, FlySwitcherSpoke, MESH_METHOD_SWITCHER_APPS,
        MESH_TOPIC_SWITCHER_UPDATED, SwitcherAppsSnapshot,
    };
    use crate::mesh::error::MeshError;
    use crate::mesh::test_mesh_loopback_pair;
    use kxed_livecell::fly::AppLink;
    use std::sync::Arc;

    let hub_accounts =
        FlyAccounts::new("/account", "/admin", Arc::new(Directory::default())).unwrap();
    let spoke_accounts = FlyAccounts::new("/account", "/admin", Arc::new(Directory::default()))
        .unwrap()
        .with_accessible_apps([
            AppLink::new("Local Stale", "http://127.0.0.1:18010/admin").slug("stale"),
            AppLink::new("Prod Safe", "https://safe.example.com/admin").slug("safe"),
        ]);

    let ((spoke_mesh, spoke_reg), (hub_mesh, hub_reg)) =
        test_mesh_loopback_pair("gw_igaming", "gw_hub");
    let hub = Arc::new(
        FlySwitcherHub::new(hub_accounts, hub_mesh, true).with_allowed_peers(["gw_igaming"]),
    );
    hub.install_mesh_handlers(&hub_reg);

    // 严格生产模式初始化 Spoke 时自动清除本地回环回退条目
    let spoke = Arc::new(FlySwitcherSpoke::new(
        spoke_accounts.clone(),
        "gw_hub",
        true,
    ));
    spoke.install_mesh_handlers(&spoke_reg);
    assert_eq!(spoke_accounts.registered_apps().len(), 1);
    assert_eq!(
        spoke_accounts.registered_apps()[0].slug_text(),
        Some("safe")
    );

    // Hub 发布含回环与公网条目的清单 -> 仅保留公网 HTTPS 并热推送至 Spoke
    let report = hub
        .publish_entries(vec![
            SwitcherAppEntry {
                slug: "igaming".to_owned(),
                name: "iGaming".to_owned(),
                admin_url: "https://igaming.example.com/admin".to_owned(),
                description: Some("Games".to_owned()),
                category: Some("Core".to_owned()),
                order: 10,
            },
            SwitcherAppEntry {
                slug: "bad_local".to_owned(),
                name: "Local".to_owned(),
                admin_url: "https://localhost:8443/admin".to_owned(),
                description: None,
                category: None,
                order: 5,
            },
        ])
        .await;
    assert_eq!(report.total_instances, 1);
    assert_eq!(report.delivered_instances, 1);
    assert_eq!(report.delivered_peers, 1);
    assert_eq!(report.skipped_draining, 0);
    assert!(report.is_all_delivered());
    let pushed = spoke_accounts.registered_apps();
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].slug_text(), Some("igaming"));

    let pulled = spoke.pull_once(&spoke_mesh).await.expect("pull_once");
    assert_eq!(pulled, 1);

    // 未在白名单的 peer 拉取 Hub 清单 -> 403 fail-closed
    let ((rogue_mesh, _), (_, hub_reg_2)) = test_mesh_loopback_pair("rogue_app", "gw_hub");
    hub.install_mesh_handlers(&hub_reg_2);
    let err = rogue_mesh
        .peer("gw_hub")
        .call::<_, SwitcherAppsSnapshot>(
            MESH_METHOD_SWITCHER_APPS,
            &crate::livecell::fly::SwitcherAppsRequest {},
        )
        .await
        .expect_err("rogue peer must be denied by method ACL");
    assert!(matches!(err, MeshError::PeerNotAllowed { .. }));

    // 非 Hub 对端伪造推送 fly.switcher.updated -> 403 fail-closed 且不污染本地清单
    let ((spoof_mesh, _), (_, spoke_reg_2)) = test_mesh_loopback_pair("evil_peer", "gw_igaming");
    spoke.install_mesh_handlers(&spoke_reg_2);
    let spoof_err = spoof_mesh
        .peer("gw_igaming")
        .notify_ack(
            MESH_TOPIC_SWITCHER_UPDATED,
            &SwitcherAppsSnapshot {
                entries: vec![SwitcherAppEntry {
                    slug: "evil".to_owned(),
                    name: "Evil".to_owned(),
                    admin_url: "https://evil.example.com/admin".to_owned(),
                    description: None,
                    category: None,
                    order: 0,
                }],
            },
        )
        .await
        .expect_err("non-hub switcher push must be denied");
    assert!(matches!(spoof_err, MeshError::PeerNotAllowed { .. }));
    assert_eq!(
        spoke_accounts.registered_apps()[0].slug_text(),
        Some("igaming")
    );
}

#[cfg(feature = "mesh")]
#[tokio::test(flavor = "multi_thread")]
async fn fly_switcher_hub_publishes_to_three_same_slug_spokes_and_skips_draining() {
    use crate::livecell::fly::tests::service::Directory;
    use crate::livecell::fly::{FlyAccounts, FlySwitcherHub, FlySwitcherSpoke};
    use crate::mesh::plugin::MeshHandlerRegistrar;
    use crate::mesh::{AppCtxMesh, MeshConfig, MeshPeerConfig, MeshPlugin};
    use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
    use kxed_core::{AppCtx, SecretString};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const PSK: &str = "0123456789abcdef0123456789abcdef";

    let hub_cfg = MeshConfig {
        enabled: true,
        bind: Some("127.0.0.1:0".to_owned()),
        psk: Some(SecretString::from(PSK.to_owned())),
        instance_id: Some("gw-hub-1".to_owned()),
        heartbeat_interval: Duration::from_millis(200),
        reconnect_backoff: Duration::from_millis(50),
        ..MeshConfig::default()
    };

    let mut hub_harness = PluginHarness::new()
        .config_override("app.slug", "gw_hub")
        .plugin(MeshPlugin::new().with_config(hub_cfg))
        .boot()
        .await
        .expect("boot hub harness");
    let hub_ctx = AppCtx::new(hub_harness.app_state());
    let hub_addr = hub_ctx.mesh().bound_addr().expect("hub bound");
    let hub_reg = hub_harness
        .require_state::<MeshHandlerRegistrar>()
        .expect("hub registrar");

    let hub_accounts =
        FlyAccounts::new("/account", "/admin", Arc::new(Directory::default())).unwrap();
    let hub = Arc::new(
        FlySwitcherHub::new(hub_accounts, hub_ctx.mesh(), true).with_allowed_peers(["gw_igaming"]),
    );
    hub.install_mesh_handlers(&hub_reg);

    let mut spoke_harnesses = Vec::new();
    let mut spoke_ctxs = Vec::new();
    let mut spoke_accounts_list = Vec::new();
    let mut _spokes = Vec::new();

    for idx in 1..=3 {
        let mut cfg = MeshConfig {
            enabled: true,
            psk: Some(SecretString::from(PSK.to_owned())),
            instance_id: Some(format!("gw-igaming-{idx}")),
            heartbeat_interval: Duration::from_millis(200),
            reconnect_backoff: Duration::from_millis(50),
            ..MeshConfig::default()
        };
        cfg.peers.insert(
            "gw_hub".to_owned(),
            MeshPeerConfig::new(vec![format!("ws://{hub_addr}/_mesh/v1")]),
        );

        let harness = PluginHarness::new()
            .config_override("app.slug", "gw_igaming")
            .plugin(MeshPlugin::new().with_config(cfg))
            .boot()
            .await
            .expect("boot spoke harness");
        let ctx = AppCtx::new(harness.app_state());
        let reg = harness
            .require_state::<MeshHandlerRegistrar>()
            .expect("spoke registrar");
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(Directory::default())).unwrap();
        let spoke = Arc::new(FlySwitcherSpoke::new(accounts.clone(), "gw_hub", true));
        spoke.install_mesh_handlers(&reg);

        spoke_harnesses.push(harness);
        spoke_ctxs.push(ctx);
        spoke_accounts_list.push(accounts);
        _spokes.push(spoke);
    }

    let deadline = Instant::now() + EVENT_LIMIT;
    while hub_ctx
        .mesh()
        .peers()
        .iter()
        .filter(|p| p.slug == "gw_igaming" && !p.draining)
        .count()
        < 3
        || !spoke_ctxs.iter().all(|ctx| {
            ctx.mesh()
                .peers()
                .iter()
                .any(|p| p.slug == "gw_hub" && !p.draining)
        })
    {
        assert!(Instant::now() < deadline, "timed out waiting for 3 spokes");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // 1. 全部 3 副本健康 -> publish_entries 实时推送到全部 3 个副本
    let report_all = hub
        .publish_entries(vec![SwitcherAppEntry {
            slug: "igaming".to_owned(),
            name: "iGaming".to_owned(),
            admin_url: "https://igaming.example.com/admin".to_owned(),
            description: None,
            category: None,
            order: 10,
        }])
        .await;
    assert_eq!(report_all.total_instances, 3);
    assert_eq!(report_all.delivered_instances, 3);
    assert_eq!(report_all.skipped_draining, 0);
    assert_eq!(report_all.delivered_peers, 1);
    assert!(report_all.is_all_delivered());
    for (idx, acc) in spoke_accounts_list.iter().enumerate() {
        let apps = acc.registered_apps();
        assert_eq!(apps.len(), 1, "spoke #{idx} missing switcher entry");
        assert_eq!(apps[0].slug_text(), Some("igaming"));
    }

    // 2. 第 3 副本进入 draining -> 推送新清单只送达 2 健康副本并跳过 draining 副本
    spoke_ctxs[2].mesh().begin_drain();
    let deadline = Instant::now() + EVENT_LIMIT;
    while !hub_ctx
        .mesh()
        .peers()
        .iter()
        .any(|p| p.slug == "gw_igaming" && p.instance_id == "gw-igaming-3" && p.draining)
    {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for gw-igaming-3 draining"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let report_two = hub
        .publish_entries(vec![SwitcherAppEntry {
            slug: "oracle".to_owned(),
            name: "Oracle".to_owned(),
            admin_url: "https://oracle.example.com/admin".to_owned(),
            description: None,
            category: None,
            order: 1,
        }])
        .await;
    assert_eq!(report_two.total_instances, 2);
    assert_eq!(report_two.delivered_instances, 2);
    assert_eq!(report_two.skipped_draining, 1);
    assert_eq!(report_two.delivered_peers, 1);
    assert!(report_two.is_all_delivered());

    for acc in spoke_accounts_list.iter().take(2) {
        let apps = acc.registered_apps();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].slug_text(), Some("oracle"));
    }
    // draining 副本被跳过，保留之前的清单
    assert_eq!(
        spoke_accounts_list[2].registered_apps()[0].slug_text(),
        Some("igaming")
    );

    for mut h in spoke_harnesses {
        let _ = h.shutdown().await;
    }
    let _ = hub_harness.shutdown().await;
}
