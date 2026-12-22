use super::sample_manifest;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{
    EntityStore, MemoryEntityStore, StoredEdge, StoredEntity, StoredPolicy,
};
use crate::auth::engine::tests::support::build_record_registry;
use crate::auth::sync::{AuthSyncHub, AuthSyncSpoke};
use crate::mesh::plugin::MeshHandlerRegistrar;
use crate::mesh::{AppCtxMesh, MeshConfig, MeshPeerConfig, MeshPlugin};
use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, Authorizer, AuthzRequest, EntityUid};
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::{AppCtx, SecretString};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[tokio::test(flavor = "multi_thread")]
async fn broadcast_invalidation_fans_out_to_three_same_slug_spokes_and_skips_draining() {
    const PSK: &str = "0123456789abcdef0123456789abcdef";

    let hub_mesh_cfg = MeshConfig {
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
        .plugin(MeshPlugin::new().with_config(hub_mesh_cfg))
        .boot()
        .await
        .expect("boot hub mesh harness");
    let hub_ctx = AppCtx::new(hub_harness.app_state());
    let hub_addr = hub_ctx
        .mesh()
        .bound_addr()
        .expect("hub mesh listener must bind");
    let hub_reg = hub_harness
        .require_state::<MeshHandlerRegistrar>()
        .expect("hub registrar");

    let reg = build_record_registry();
    let hub_store = Arc::new(MemoryEntityStore::new());
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
    let hub = Arc::new(AuthSyncHub::new(hub_authz));
    hub.attach_mesh(hub_ctx.mesh());
    AuthSyncHub::install_mesh_handlers(&hub, &hub_reg);

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role_reader = EntityUid::new("Role", "reader").unwrap();
    hub_store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            &admin,
            "seed alice",
        )
        .await
        .unwrap();
    hub_store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_reader.clone(), &admin, "grant reader"),
            &admin,
            "grant reader",
        )
        .await
        .unwrap();
    hub_store
        .put_policy(
            StoredPolicy {
                id: "reader-view".to_owned(),
                source: r#"
                    @id("reader-view")
                    permit(
                        principal in Role::"reader",
                        action == Record::Action::"View",
                        resource is Record
                    );
                "#
                .to_owned(),
                revision: 0,
                enabled: true,
            },
            &admin,
            "publish policy",
        )
        .await
        .unwrap();

    let mut spoke_harnesses = Vec::new();
    let mut spoke_ctxs = Vec::new();
    let mut spokes = Vec::new();
    let mut spoke_authzs = Vec::new();

    for idx in 1..=3 {
        let mut spoke_cfg = MeshConfig {
            enabled: true,
            psk: Some(SecretString::from(PSK.to_owned())),
            instance_id: Some(format!("gw-spoke-{idx}")),
            heartbeat_interval: Duration::from_millis(200),
            reconnect_backoff: Duration::from_millis(50),
            ..MeshConfig::default()
        };
        spoke_cfg.peers.insert(
            "gw_hub".to_owned(),
            MeshPeerConfig::new(vec![format!("ws://{hub_addr}/_mesh/v1")]),
        );

        let harness = PluginHarness::new()
            .config_override("app.slug", "gw_spoke")
            .plugin(MeshPlugin::new().with_config(spoke_cfg))
            .boot()
            .await
            .expect("boot spoke mesh harness");
        let ctx = AppCtx::new(harness.app_state());
        let spoke_reg = harness
            .require_state::<MeshHandlerRegistrar>()
            .expect("spoke registrar");
        let spoke_authz =
            Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
        let spoke = Arc::new(
            AuthSyncSpoke::new(sample_manifest("gw_spoke"), spoke_authz.clone())
                .with_hub_peer("gw_hub"),
        );
        spoke.attach_mesh(ctx.mesh());
        AuthSyncSpoke::install_mesh_handlers(&spoke, &spoke_reg);

        spoke_harnesses.push(harness);
        spoke_ctxs.push(ctx);
        spokes.push(spoke);
        spoke_authzs.push(spoke_authz);
    }

    let deadline = Instant::now() + EVENT_LIMIT;
    while hub_ctx
        .mesh()
        .peers()
        .iter()
        .filter(|p| p.slug == "gw_spoke" && !p.draining)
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

    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(1));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let req = AuthzRequest::new(alice.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs);

    for (spoke, authz) in spokes.iter().zip(spoke_authzs.iter()) {
        assert!(spoke.sync_once_via_mesh().await.unwrap());
        assert!(authz.inspect(&req).await.unwrap().is_allowed());
    }

    // 1. 全部 3 个同 slug 副本均健康时，撤权广播必须同时失效全部 3 个副本
    hub_store
        .revoke_edge(&alice, &role_reader, &admin, "revoke all 3")
        .await
        .unwrap();
    let inv_all = hub
        .build_invalidation(vec![alice.clone()], false)
        .await
        .unwrap();
    let report_all = hub.broadcast_invalidation(&inv_all).await;
    assert_eq!(report_all.total_instances, 3);
    assert_eq!(report_all.delivered_instances, 3);
    assert_eq!(report_all.skipped_draining, 0);
    assert_eq!(report_all.delivered_peers, 1);
    assert!(report_all.is_all_delivered());

    let deadline = Instant::now() + EVENT_LIMIT;
    for (idx, authz) in spoke_authzs.iter().enumerate() {
        while authz.inspect(&req).await.unwrap().is_allowed() {
            assert!(
                Instant::now() < deadline,
                "spoke #{idx} was not invalidated in time"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    // 2. 恢复权限并同步全部 3 副本，然后将第 3 副本置为 draining，再次撤权广播应送达 2 健康副本并跳过 1 个 draining 副本
    hub_store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_reader.clone(), &admin, "re-grant"),
            &admin,
            "re-grant",
        )
        .await
        .unwrap();
    for (spoke, authz) in spokes.iter().zip(spoke_authzs.iter()) {
        assert!(spoke.sync_once_via_mesh().await.unwrap());
        assert!(authz.inspect(&req).await.unwrap().is_allowed());
    }

    spoke_ctxs[2].mesh().begin_drain();
    let deadline = Instant::now() + EVENT_LIMIT;
    while !hub_ctx
        .mesh()
        .peers()
        .iter()
        .any(|p| p.slug == "gw_spoke" && p.instance_id == "gw-spoke-3" && p.draining)
    {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for gw-spoke-3 to mark draining"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    hub_store
        .revoke_edge(&alice, &role_reader, &admin, "revoke with 1 draining")
        .await
        .unwrap();
    let inv_two = hub
        .build_invalidation(vec![alice.clone()], false)
        .await
        .unwrap();
    let report_two = hub.broadcast_invalidation(&inv_two).await;
    assert_eq!(report_two.total_instances, 2);
    assert_eq!(report_two.delivered_instances, 2);
    assert_eq!(report_two.skipped_draining, 1);
    assert_eq!(report_two.delivered_peers, 1);
    assert!(report_two.is_all_delivered());

    let deadline = Instant::now() + EVENT_LIMIT;
    for (idx, authz) in spoke_authzs.iter().take(2).enumerate() {
        while authz.inspect(&req).await.unwrap().is_allowed() {
            assert!(
                Instant::now() < deadline,
                "healthy spoke #{idx} was not invalidated"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    // draining 副本已被跳过，仍保留排水前的内存缓存视图
    assert!(spoke_authzs[2].inspect(&req).await.unwrap().is_allowed());

    for mut h in spoke_harnesses {
        let _ = h.shutdown().await;
    }
    let _ = hub_harness.shutdown().await;
}
