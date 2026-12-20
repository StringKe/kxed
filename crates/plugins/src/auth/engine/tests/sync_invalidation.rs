use super::support::build_record_registry;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{
    EntityStore, MemoryEntityStore, StoredEdge, StoredEntity, StoredPolicy,
};
use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncSpoke};
use crate::mesh::plugin::test_mesh_loopback_pair;
use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, Authorizer, AuthzRequest, EntityUid, SchemaFragment};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tracing::dispatcher::DefaultGuard;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Dispatch, Event, Level, Metadata, Subscriber};

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct SyncWarnLogs(Arc<Mutex<Vec<Fields>>>);

struct FieldVisitor(Fields);

impl Visit for FieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for SyncWarnLogs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "kxed::auth::sync" && *metadata.level() <= Level::WARN
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        if event.metadata().target() != "kxed::auth::sync" {
            return;
        }
        let mut visitor = FieldVisitor(Fields::new());
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

struct WarnCapture {
    logs: SyncWarnLogs,
    _default: DefaultGuard,
    _second: Dispatch,
}

fn capture_sync_warnings() -> WarnCapture {
    let second = Dispatch::new(SyncWarnLogs::default());
    let logs = SyncWarnLogs::default();
    let default = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    WarnCapture {
        logs,
        _default: default,
        _second: second,
    }
}

impl WarnCapture {
    fn take_failed_broadcast_peers(&self) -> Vec<String> {
        let mut events = self.logs.0.lock().unwrap();
        let peers = events
            .iter()
            .filter(|fields| {
                fields.get("message").map(String::as_str)
                    == Some("failed to broadcast authz invalidation to peer")
            })
            .filter_map(|fields| fields.get("peer").cloned())
            .collect();
        events.clear();
        peers
    }
}

fn sample_manifest(app_slug: &str) -> AppAuthzManifest {
    AppAuthzManifest {
        app_slug: app_slug.to_owned(),
        build_version: "1.0.0".to_owned(),
        schema_fragment: SchemaFragment::new(None),
        action_ids: vec!["Record::View".to_owned()],
        display_name: Some(format!("App {app_slug}")),
        admin_url: None,
        role_templates: Vec::new(),
    }
}

#[tokio::test]
async fn broadcast_invalidation_skips_local_hub_slug_while_delivering_to_spokes() {
    let ((hub_mesh, hub_registrar), (spoke_mesh, spoke_registrar)) =
        test_mesh_loopback_pair("gw_hub", "gw_spoke");

    let reg = build_record_registry();
    let hub_store = Arc::new(MemoryEntityStore::new());
    let spoke_store = Arc::new(MemoryEntityStore::new());
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
    let spoke_authz = Arc::new(CedarAuthorizer::build(&reg, "", spoke_store).unwrap());

    let hub = Arc::new(AuthSyncHub::new(hub_authz));
    hub.attach_mesh(hub_mesh);
    AuthSyncHub::install_mesh_handlers(&hub, &hub_registrar);

    let spoke = Arc::new(
        AuthSyncSpoke::new(sample_manifest("gw_spoke"), spoke_authz.clone())
            .with_hub_peer("gw_hub"),
    );
    spoke.attach_mesh(spoke_mesh);
    AuthSyncSpoke::install_mesh_handlers(&spoke, &spoke_registrar);

    let admin = Actor::new("AdminUser", "root").unwrap();
    // 模拟 Hub 启动时将自身应用清单落库并登记到 manifests。
    hub.register_manifest_persisted(sample_manifest("gw_hub"), &admin, "register self manifest")
        .await
        .unwrap();
    assert!(spoke.register_manifest_via_mesh().await.unwrap().accepted);

    let manifest_slugs: BTreeSet<String> = hub
        .manifests()
        .into_iter()
        .map(|manifest| manifest.app_slug)
        .collect();
    assert_eq!(
        manifest_slugs,
        BTreeSet::from(["gw_hub".to_owned(), "gw_spoke".to_owned()])
    );
    let persisted_slugs: BTreeSet<String> = hub
        .load_persisted_manifests()
        .await
        .unwrap()
        .into_iter()
        .map(|manifest| manifest.app_slug)
        .collect();
    assert_eq!(
        persisted_slugs,
        BTreeSet::from(["gw_hub".to_owned(), "gw_spoke".to_owned()])
    );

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

    assert!(spoke.sync_once_via_mesh().await.unwrap());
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
    assert!(spoke_authz.inspect(&req).await.unwrap().is_allowed());

    // 撤权并广播失效：必须跳过 Hub 自身 slug，同时照常投递给在线 Spoke。
    hub_store
        .revoke_edge(&alice, &role_reader, &admin, "revoke reader")
        .await
        .unwrap();
    let inv = hub
        .build_invalidation(vec![alice.clone()], false)
        .await
        .unwrap();

    let capture = capture_sync_warnings();
    let targets = hub.invalidation_target_peers();
    let report = hub.broadcast_invalidation(&inv).await;
    let failed_peers = capture.take_failed_broadcast_peers();

    assert_eq!(report.total_instances, 1);
    assert_eq!(report.delivered_instances, 1);
    assert_eq!(report.delivered_peers, 1);
    assert_eq!(report.skipped_draining, 0);
    assert!(report.is_all_delivered());
    assert_eq!(
        targets,
        BTreeSet::from(["gw_spoke".to_owned()]),
        "broadcast targets must exclude local hub slug (failed warnings: {failed_peers:?})"
    );
    assert!(
        failed_peers.is_empty(),
        "broadcast must not warn for local hub slug, got: {failed_peers:?}"
    );

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while tokio::time::Instant::now() < deadline {
        if !spoke_authz.inspect(&req).await.unwrap().is_allowed() {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(!spoke_authz.inspect(&req).await.unwrap().is_allowed());

    // 额外登记一个真实离线 Spoke：仍应进入广播目标并按原语义记录离线告警，且不恢复本机 slug。
    hub.register_manifest(sample_manifest("gw_offline_spoke"));
    assert_eq!(
        hub.invalidation_target_peers(),
        BTreeSet::from(["gw_offline_spoke".to_owned(), "gw_spoke".to_owned()])
    );
    let report_with_offline = hub.broadcast_invalidation(&inv).await;
    assert_eq!(report_with_offline.total_instances, 1);
    assert_eq!(report_with_offline.delivered_instances, 1);
    assert_eq!(report_with_offline.delivered_peers, 1);
    assert!(report_with_offline.has_failures());
    assert_eq!(report_with_offline.failed.len(), 1);
    assert_eq!(report_with_offline.failed[0].peer, "gw_offline_spoke");
    assert_eq!(report_with_offline.failed[0].instance_id, None);
    assert_eq!(
        capture.take_failed_broadcast_peers(),
        vec!["gw_offline_spoke".to_owned()]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn broadcast_invalidation_fans_out_to_three_same_slug_spokes_and_skips_draining() {
    use crate::mesh::plugin::MeshHandlerRegistrar;
    use crate::mesh::{AppCtxMesh, MeshConfig, MeshPeerConfig, MeshPlugin};
    use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
    use kxed_core::{AppCtx, SecretString};
    use std::time::{Duration, Instant};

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
