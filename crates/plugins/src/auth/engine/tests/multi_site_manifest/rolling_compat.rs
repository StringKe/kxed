use super::multi_site_registry;
use crate::auth::engine::store::{EntityStore, MemoryEntityStore, StoredEntity, StoredPolicy};
use crate::auth::engine::{CedarAuthorizer, SqlEntityStore, StoredEdge};
use crate::auth::sync::{
    AppAuthzManifest, AuthSyncHub, AuthSyncSpoke, RoleTemplateManifest,
    MESH_METHOD_REGISTER_MANIFEST,
};
use crate::mesh::plugin::test_mesh_loopback_pair;
use kxed_core::audit::Actor;
use kxed_core::auth::{EntityUid, SchemaFragment};
use sea_orm::Database;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 模拟升级前旧版 Spoke / Hub 的 5 字段角色模板 postcard 线缆结构。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct OldRoleTemplate {
    role_key: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    actions: Vec<String>,
    #[serde(default)]
    inherits: Vec<String>,
    #[serde(default)]
    renamed_from: Option<String>,
}

/// 模拟升级前旧版 Spoke / Hub 的整帧清单 postcard 线缆结构。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct OldManifest {
    app_slug: String,
    build_version: String,
    schema_fragment: SchemaFragment,
    action_ids: Vec<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    admin_url: Option<String>,
    #[serde(default)]
    role_templates: Vec<OldRoleTemplate>,
}

/// 模拟 `83893869d` 之后带 `authority_id` 的 3 字段旧回执。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct OldAckV2 {
    accepted: bool,
    revision: u64,
    #[serde(default)]
    authority_id: Option<String>,
}

/// 模拟更早不带 `authority_id` 的 2 字段旧回执。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct OldAckV1 {
    accepted: bool,
    revision: u64,
}

/// 模拟旧版 Spoke 的 JSON 快照反序列化结构（不含新增的 4 个模板/链接字段）。
#[derive(Clone, Debug, Deserialize)]
struct OldDeltaSnapshot {
    #[serde(default)]
    authority_id: Option<String>,
    revision: u64,
    #[serde(default)]
    is_full: bool,
    entities: Vec<StoredEntity>,
    edges: Vec<StoredEdge>,
    policies: Vec<StoredPolicy>,
}

#[tokio::test]
async fn new_hub_accepts_old_spoke_single_frame_register_and_serves_json_delta() {
    let reg = multi_site_registry();
    let hub_store = Arc::new(SqlEntityStore::new(
        Database::connect("sqlite::memory:").await.unwrap(),
    ));
    hub_store.ensure_schema().await.unwrap();
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
    let hub = Arc::new(AuthSyncHub::new(hub_authz).with_app_role_materialization());
    let hub_auth_id = hub.authority_id().await.unwrap();

    let ((hub_mesh, hub_reg), (old_spoke_mesh, _)) = test_mesh_loopback_pair("gw-hub", "gw-okcall");
    hub.attach_mesh(hub_mesh);
    AuthSyncHub::install_mesh_handlers(&hub, &hub_reg);

    let old_manifest = OldManifest {
        app_slug: "gw-okcall".to_owned(),
        build_version: "1.9.0".to_owned(),
        schema_fragment: SchemaFragment::new(None),
        action_ids: vec!["Site::Action::\"View\"".to_owned()],
        display_name: Some("外呼控制台".to_owned()),
        admin_url: Some("https://okcall.example.com".to_owned()),
        role_templates: vec![OldRoleTemplate {
            role_key: "agent".to_owned(),
            display_name: Some("坐席".to_owned()),
            actions: vec!["Site::Action::\"View\"".to_owned()],
            inherits: Vec::new(),
            renamed_from: None,
        }],
    };

    // 1. 旧版 Spoke（3 字段回执）通过整帧 call 注册必须成功并落入 kxed_auth_manifests 与 AppRole。
    let ack_v2: OldAckV2 = old_spoke_mesh
        .peer("gw-hub")
        .call(MESH_METHOD_REGISTER_MANIFEST, &old_manifest)
        .await
        .expect("new hub must accept old spoke single-frame register_manifest");
    assert!(ack_v2.accepted);
    assert!(ack_v2.revision > 0);
    assert_eq!(ack_v2.authority_id.as_deref(), Some(hub_auth_id.as_str()));

    // 2. 更早的 2 字段回执旧 Spoke 也能正常解码新 Hub 返回。
    let ack_v1: OldAckV1 = old_spoke_mesh
        .peer("gw-hub")
        .call(MESH_METHOD_REGISTER_MANIFEST, &old_manifest)
        .await
        .expect("pre-authority_id old spoke must also decode ack");
    assert!(ack_v1.accepted);

    let persisted = hub.load_persisted_manifests().await.unwrap();
    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].app_slug, "gw-okcall");
    assert_eq!(persisted[0].role_templates.len(), 1);
    assert_eq!(persisted[0].role_templates[0].role_key, "agent");

    let roles = hub_store.list_entities_by_type("AppRole").await.unwrap();
    assert!(roles.iter().any(|r| r.uid.id() == "gw-okcall:agent"));

    // 3. 伪造其他应用 app_slug 仍必须被拒绝。
    let mut rng = crate::proptest_support::Rng::new(0x8bf4_f3e2);
    let mut forged = old_manifest;
    for _ in 0..12 {
        forged.app_slug = format!("gw-other-{}", rng.ident(1, 14));
        let err = old_spoke_mesh
            .peer("gw-hub")
            .call::<_, OldAckV2>(MESH_METHOD_REGISTER_MANIFEST, &forged)
            .await
            .expect_err("mismatched legacy manifest must be rejected");
        assert!(
            err.to_string().contains("mesh_manifest_peer_mismatch"),
            "{err}"
        );
    }
    assert_eq!(hub.load_persisted_manifests().await.unwrap(), persisted);
    assert_eq!(
        hub_store.list_entities_by_type("AppRole").await.unwrap(),
        roles
    );

    // 4. 新 Hub 导出的 JSON 快照（含新模板字段）可被旧版 Spoke 无损反序列化，不破坏存量授权。
    let actor = Actor::new("AdminUser", "root").unwrap();
    let emp = EntityUid::new("Employee", "e1").unwrap();
    hub_store
        .upsert_entity(StoredEntity::new(emp), &actor, "seed emp")
        .await
        .unwrap();
    let snapshot = hub.export_delta(0).await.unwrap();
    let json = serde_json::to_vec(&snapshot).unwrap();
    let old_decoded: OldDeltaSnapshot = serde_json::from_slice(&json).unwrap();
    assert!(old_decoded.is_full);
    assert_eq!(old_decoded.revision, snapshot.revision);
    assert_eq!(old_decoded.authority_id, snapshot.authority_id);
    assert!(old_decoded.entities.iter().any(|e| e.uid.id() == "e1"));
    assert!(old_decoded.edges.is_empty());
    assert!(old_decoded.policies.is_empty());
}

#[tokio::test]
async fn new_spoke_falls_back_to_single_frame_call_when_hub_is_old() {
    let reg = multi_site_registry();
    let spoke_authz =
        Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
    let manifest = AppAuthzManifest {
        app_slug: "gw-game".to_owned(),
        build_version: "3.1.0".to_owned(),
        schema_fragment: SchemaFragment::new(Some("GwGame".to_owned())),
        action_ids: vec!["Site::Action::\"View\"".to_owned()],
        display_name: Some("游戏管理台".to_owned()),
        admin_url: None,
        role_templates: vec![RoleTemplateManifest {
            role_key: "site_viewer".to_owned(),
            display_name: Some("站点只读".to_owned()),
            actions: vec!["Site::Action::\"View\"".to_owned()],
            scope_type: Some("Site".to_owned()),
            policy_template: Some(
                r#"permit(principal == ?principal, action == Site::Action::"View", resource == ?resource);"#
                    .to_owned(),
            ),
            ..Default::default()
        }],
    };

    // 场景 A：旧 Hub 返回 3 字段 OldAckV2（无 register_stream 处理器）。
    let ((_old_hub_mesh, old_hub_reg), (spoke_mesh_v2, _)) =
        test_mesh_loopback_pair("gw-hub", "gw-game");
    let received_v2 = Arc::new(AtomicUsize::new(0));
    let received_v2_ref = Arc::clone(&received_v2);
    old_hub_reg.register_call(
        MESH_METHOD_REGISTER_MANIFEST,
        move |caller, req: OldManifest| {
            let counter = Arc::clone(&received_v2_ref);
            async move {
                assert_eq!(caller.peer_slug, "gw-game");
                assert_eq!(req.app_slug, "gw-game");
                assert_eq!(req.role_templates.len(), 1);
                assert_eq!(req.role_templates[0].role_key, "site_viewer");
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(OldAckV2 {
                    accepted: true,
                    revision: 42,
                    authority_id: Some("old-hub-v2".to_owned()),
                })
            }
        },
    );
    let spoke_v2 =
        AuthSyncSpoke::new(manifest.clone(), spoke_authz.clone()).with_hub_peer("gw-hub");
    spoke_v2.attach_mesh(spoke_mesh_v2);
    let ack = spoke_v2.register_manifest_via_mesh().await.unwrap();
    assert!(ack.accepted);
    assert_eq!(ack.revision, 42);
    assert_eq!(ack.authority_id.as_deref(), Some("old-hub-v2"));
    assert!(ack.manifest_digest.is_none());
    assert!(spoke_v2.is_manifest_registered());
    assert_eq!(received_v2.load(Ordering::SeqCst), 1);

    // 场景 B：更旧 Hub 返回 2 字段 OldAckV1（无 authority_id，无 register_stream）。
    let ((_old_hub_mesh_v1, old_hub_reg_v1), (spoke_mesh_v1, _)) =
        test_mesh_loopback_pair("gw-hub", "gw-game");
    old_hub_reg_v1.register_call(
        MESH_METHOD_REGISTER_MANIFEST,
        move |_caller, req: OldManifest| async move {
            assert_eq!(req.app_slug, "gw-game");
            Ok(OldAckV1 {
                accepted: true,
                revision: 7,
            })
        },
    );
    let spoke_v1 = AuthSyncSpoke::new(manifest, spoke_authz).with_hub_peer("gw-hub");
    spoke_v1.attach_mesh(spoke_mesh_v1);
    let ack_v1 = spoke_v1.register_manifest_via_mesh().await.unwrap();
    assert!(ack_v1.accepted);
    assert_eq!(ack_v1.revision, 7);
    assert!(ack_v1.authority_id.is_none());
    assert!(spoke_v1.is_manifest_registered());
}

#[tokio::test]
async fn stream_errors_do_not_trigger_legacy_manifest_registration() {
    use crate::auth::sync::RegisterManifestOpen;
    use crate::proptest_support::Rng;
    use kxed_core::AppErr;

    let registry = multi_site_registry();
    let mut rng = Rng::new(0x975f_bede);
    for index in 0..16 {
        let slug = format!("gw-{}", rng.ident(2, 12));
        let revision = rng.range(1, 500) as u64;
        let legacy = index % 2 == 0;
        let ((_hub, handlers), (mesh, _)) = test_mesh_loopback_pair("gw-hub", &slug);
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        handlers.register_call(
            MESH_METHOD_REGISTER_MANIFEST,
            move |caller, req: OldManifest| {
                seen.fetch_add(1, Ordering::Relaxed);
                async move {
                    assert_eq!(req.app_slug, caller.peer_slug);
                    Ok(OldAckV1 {
                        accepted: true,
                        revision,
                    })
                }
            },
        );
        if !legacy {
            let code = format!("registration_{}", rng.ident(1, 12));
            handlers.register_stream(
                MESH_METHOD_REGISTER_MANIFEST,
                move |_, _: RegisterManifestOpen, _| {
                    let code = code.clone();
                    async move { Err(AppErr::internal("registration declined").with_code(code)) }
                },
            );
        }
        let authz = Arc::new(
            CedarAuthorizer::build(&registry, "", Arc::new(MemoryEntityStore::new())).unwrap(),
        );
        let manifest = AppAuthzManifest {
            app_slug: slug,
            build_version: "1.0.0".into(),
            schema_fragment: SchemaFragment::new(None),
            action_ids: vec![],
            display_name: None,
            admin_url: None,
            role_templates: vec![],
        };
        let spoke = AuthSyncSpoke::new(manifest, authz).with_hub_peer("gw-hub");
        spoke.attach_mesh(mesh);
        let result = spoke.register_manifest_via_mesh().await;
        if legacy {
            assert_eq!(result.unwrap().revision, revision);
        } else {
            assert!(result.is_err());
        }
        let status = spoke.manifest_status();
        assert_eq!(status.registered, legacy);
        assert_eq!(status.consecutive_failures, u32::from(!legacy));
        assert_eq!(calls.load(Ordering::Relaxed), usize::from(legacy));
    }
}
