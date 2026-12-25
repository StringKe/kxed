#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth", feature = "seaorm"),
    feature = "auth-sync"
))]
use super::support::build_record_registry;
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth", feature = "seaorm"),
    feature = "auth-sync"
))]
use crate::auth::engine::authorizer::CedarAuthorizer;
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth", feature = "seaorm"),
    feature = "auth-sync"
))]
use crate::auth::engine::store::{EntityStore, StoredEdge, StoredEntity, StoredPolicy};
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth", feature = "seaorm"),
    feature = "auth-sync"
))]
use kxed_core::audit::Actor;
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth", feature = "seaorm"),
    feature = "auth-sync"
))]
use kxed_core::auth::{AttrValue, Authorizer, AuthzRequest, EntityUid};
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth", feature = "seaorm"),
    feature = "auth-sync"
))]
use std::collections::BTreeMap;
#[cfg(any(
    feature = "auth-sql",
    all(feature = "auth", feature = "seaorm"),
    feature = "auth-sync"
))]
use std::sync::Arc;

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[tokio::test]
async fn auth_sync_sql_full_and_incremental_delta_and_manifest_persistence() {
    use crate::auth::engine::store::now_utc_us;
    use crate::auth::engine::store_sql::SqlEntityStore;
    use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncSpoke, RoleTemplateManifest};
    use sea_orm::Database;

    let hub_db = Database::connect("sqlite::memory:").await.unwrap();
    let spoke_db = Database::connect("sqlite::memory:").await.unwrap();
    let hub_store = Arc::new(SqlEntityStore::new(hub_db));
    let spoke_store = Arc::new(SqlEntityStore::new(spoke_db));
    hub_store.ensure_schema().await.unwrap();
    spoke_store.ensure_schema().await.unwrap();

    let reg = build_record_registry();
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
    let spoke_authz = Arc::new(CedarAuthorizer::build(&reg, "", spoke_store.clone()).unwrap());

    let hub = AuthSyncHub::new(hub_authz);
    let manifest = AppAuthzManifest {
        app_slug: "gw-igaming".to_owned(),
        build_version: "1.2.3".to_owned(),
        schema_fragment: kxed_core::auth::SchemaFragment::new(Some("GwIgaming".to_owned())),
        action_ids: vec!["Record::View".to_owned()],
        display_name: Some("iGaming 后台".to_owned()),
        admin_url: Some("https://igaming.gworksapce.app".to_owned()),
        role_templates: vec![RoleTemplateManifest {
            role_key: "finance".to_owned(),
            display_name: Some("财务".to_owned()),
            actions: vec!["Record::View".to_owned()],
            inherits: vec![],
            renamed_from: None,
            ..Default::default()
        }],
    };
    let spoke = AuthSyncSpoke::new(manifest.clone(), spoke_authz.clone());

    let admin = Actor::new("AdminUser", "root").unwrap();
    hub.register_manifest_persisted(manifest.clone(), &admin, "register igaming")
        .await
        .unwrap();
    let loaded_manifests = hub.load_persisted_manifests().await.unwrap();
    assert_eq!(loaded_manifests.len(), 1);
    assert_eq!(
        loaded_manifests[0].display_name.as_deref(),
        Some("iGaming 后台")
    );
    assert_eq!(loaded_manifests[0].role_templates.len(), 1);

    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role_fin = EntityUid::new("Role", "finance").unwrap();
    hub_store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![]))
                .with_metadata_field("display_name", "Alice"),
            &admin,
            "seed alice",
        )
        .await
        .unwrap();
    hub_store
        .grant_edge(
            StoredEdge::new(alice.clone(), role_fin.clone(), &admin, "grant finance"),
            &admin,
            "grant finance",
        )
        .await
        .unwrap();
    hub_store
        .put_policy(
            StoredPolicy {
                id: "finance-view".to_owned(),
                source: r#"
                    @id("finance-view")
                    permit(
                        principal in Role::"finance",
                        action == Record::Action::"View",
                        resource is Record
                    );
                "#
                .to_owned(),
                revision: 0,
                enabled: true,
            },
            &admin,
            "publish finance policy",
        )
        .await
        .unwrap();

    // 1. 全量同步（since_revision == 0）
    let full = hub.export_delta(0).await.unwrap();
    assert!(full.is_full);
    assert!(!full.entities.is_empty());
    assert_eq!(full.edges.len(), 1);
    assert_eq!(full.policies.len(), 1);
    spoke.apply_delta(&full).await.unwrap();

    // 验证 Spoke 本地 SQL EntityStore 同步了实体、metadata_json、边与策略，且求值放行
    let spoke_users = spoke_store
        .list_entities_by_type("AdminUser")
        .await
        .unwrap();
    assert_eq!(spoke_users.len(), 1);
    assert_eq!(spoke_users[0].metadata_value()["display_name"], "Alice");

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

    // 2. 增量同步（since_revision = full.revision）：Hub 撤销边
    hub_store
        .revoke_edge(&alice, &role_fin, &admin, "revoke finance")
        .await
        .unwrap();
    let inc = hub.export_delta(full.revision).await.unwrap();
    assert!(!inc.is_full);
    assert_eq!(inc.deleted_edges, vec![(alice.clone(), role_fin.clone())]);
    spoke.apply_delta(&inc).await.unwrap();

    // Spoke 本地 SQL EntityStore 边已删除，求值立即拒绝
    assert!(
        spoke_store
            .list_edges_by_child(&alice, now_utc_us())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!spoke_authz.inspect(&req).await.unwrap().is_allowed());
}

#[cfg(feature = "auth-sync")]
#[tokio::test]
async fn auth_sync_mesh_rpc_and_invalidation_loopback() {
    use crate::auth::engine::store::MemoryEntityStore;
    use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncSpoke};
    use crate::mesh::plugin::test_mesh_loopback_pair;

    let ((hub_mesh, hub_registrar), (spoke_mesh, spoke_registrar)) =
        test_mesh_loopback_pair("gw-hub", "gw-spoke");

    let reg = build_record_registry();
    let hub_store = Arc::new(MemoryEntityStore::new());
    let spoke_store = Arc::new(MemoryEntityStore::new());
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
    let spoke_authz = Arc::new(CedarAuthorizer::build(&reg, "", spoke_store.clone()).unwrap());

    let hub = Arc::new(AuthSyncHub::new(hub_authz));
    hub.attach_mesh(hub_mesh);
    AuthSyncHub::install_mesh_handlers(&hub, &hub_registrar);

    let manifest = AppAuthzManifest {
        app_slug: "gw-spoke".to_owned(),
        build_version: "0.1.0".to_owned(),
        schema_fragment: kxed_core::auth::SchemaFragment::new(None),
        action_ids: vec!["Record::View".to_owned()],
        display_name: Some("Spoke App".to_owned()),
        admin_url: None,
        role_templates: Vec::new(),
    };
    let spoke = Arc::new(AuthSyncSpoke::new(manifest, spoke_authz.clone()).with_hub_peer("gw-hub"));
    spoke.attach_mesh(spoke_mesh);
    AuthSyncSpoke::install_mesh_handlers(&spoke, &spoke_registrar);

    // 1. Spoke 经由 Mesh 上报清单
    let ack = spoke.register_manifest_via_mesh().await.unwrap();
    assert!(ack.accepted);
    assert_eq!(hub.manifests().len(), 1);
    assert_eq!(hub.manifests()[0].app_slug, "gw-spoke");

    // 2. Hub 写入实体、边与策略，Spoke 经 Mesh 拉取全量同步
    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role_reader = EntityUid::new("Role", "reader").unwrap();
    hub_store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![]))
                .with_metadata_field("display_name", "Alice Mesh"),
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
            "publish reader policy",
        )
        .await
        .unwrap();

    assert!(spoke.sync_once_via_mesh().await.unwrap());
    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(7));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let req = AuthzRequest::new(alice.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "7").unwrap(), rec_attrs);
    assert!(spoke_authz.inspect(&req).await.unwrap().is_allowed());

    // 3. Hub 撤销边并经 Mesh 广播失效，Spoke 自动拉取增量并立即生效
    hub_store
        .revoke_edge(&alice, &role_reader, &admin, "revoke reader")
        .await
        .unwrap();
    let inv = hub
        .build_invalidation(vec![alice.clone()], false)
        .await
        .unwrap();
    let report = hub.broadcast_invalidation(&inv).await;
    assert_eq!(report.total_instances, 1);
    assert_eq!(report.delivered_instances, 1);
    assert_eq!(report.delivered_peers, 1);
    assert_eq!(report.skipped_draining, 0);
    assert!(report.is_all_delivered());

    // 等待异步 notify 处理器完成拉取
    for _ in 0..40 {
        if !spoke_authz.inspect(&req).await.unwrap().is_allowed() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(!spoke_authz.inspect(&req).await.unwrap().is_allowed());
}

#[cfg(feature = "auth-sync")]
#[tokio::test]
async fn auth_sync_register_manifest_rejects_mismatched_mesh_peer() {
    use crate::auth::engine::store::MemoryEntityStore;
    use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncSpoke};
    use crate::mesh::plugin::test_mesh_loopback_pair;

    let ((hub_mesh, hub_registrar), (isobay_mesh, _isobay_registrar)) =
        test_mesh_loopback_pair("gw-hub", "gw-isobay");

    let reg = build_record_registry();
    let hub_store = Arc::new(MemoryEntityStore::new());
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store).unwrap());
    let hub = Arc::new(AuthSyncHub::new(hub_authz));
    hub.attach_mesh(hub_mesh);
    AuthSyncHub::install_mesh_handlers(&hub, &hub_registrar);

    let make_manifest = |slug: &str| AppAuthzManifest {
        app_slug: slug.to_owned(),
        build_version: "1.0.0".to_owned(),
        schema_fragment: kxed_core::auth::SchemaFragment::new(None),
        action_ids: vec!["Record::View".to_owned()],
        display_name: Some(format!("App {slug}")),
        admin_url: None,
        role_templates: Vec::new(),
    };

    // 1. 已认证对端 gw-isobay 通过流式协议注册自身 app_slug = "gw-isobay" 必须成功并落库。
    let valid_authz =
        Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
    let valid_spoke =
        AuthSyncSpoke::new(make_manifest("gw-isobay"), valid_authz).with_hub_peer("gw-hub");
    valid_spoke.attach_mesh(isobay_mesh.clone());
    let ack = valid_spoke
        .register_manifest_via_mesh()
        .await
        .expect("matching peer_slug must succeed");
    assert!(ack.accepted);
    assert_eq!(
        ack.manifest_digest.as_deref(),
        Some(valid_spoke.manifest_digest())
    );
    assert_eq!(hub.manifests().len(), 1);
    assert_eq!(hub.manifests()[0].app_slug, "gw-isobay");

    let mut rng = crate::proptest_support::Rng::new(0x8bf4_f3e2);
    let mut mismatches = vec!["gw-hub".to_owned(), "gw-attr".to_owned()];
    mismatches.extend((0..12).map(|_| format!("gw-isobay-{}", rng.ident(1, 12))));
    for forged_slug in mismatches {
        let forged_authz =
            Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
        let forged_spoke =
            AuthSyncSpoke::new(make_manifest(&forged_slug), forged_authz).with_hub_peer("gw-hub");
        forged_spoke.attach_mesh(isobay_mesh.clone());
        let err = forged_spoke
            .register_manifest_via_mesh()
            .await
            .expect_err("mismatched peer_slug must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("mesh_manifest_peer_mismatch")
                || msg.contains("not allowed to register manifest"),
            "unexpected error for forged {forged_slug}: {msg}"
        );
    }

    let slugs: Vec<String> = hub.manifests().into_iter().map(|m| m.app_slug).collect();
    assert_eq!(slugs, vec!["gw-isobay".to_owned()]);
    let persisted: Vec<String> = hub
        .load_persisted_manifests()
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.app_slug)
        .collect();
    assert_eq!(persisted, vec!["gw-isobay".to_owned()]);
}

#[cfg(feature = "auth-sync")]
#[tokio::test]
async fn mesh_duplicate_call_handler_does_not_silently_overwrite_existing() {
    use crate::auth::engine::store::MemoryEntityStore;
    use crate::auth::sync::{
        AuthSyncHub, MESH_METHOD_MANIFEST_STATUS, ManifestStatusRequest, ManifestStatusResponse,
    };
    use crate::mesh::plugin::test_mesh_loopback_pair;

    let ((hub_mesh, hub_registrar), (spoke_mesh, _spoke_registrar)) =
        test_mesh_loopback_pair("gw-hub", "gw-isobay");

    let installed_custom = hub_registrar.register_call(
        MESH_METHOD_MANIFEST_STATUS,
        move |_caller, req: ManifestStatusRequest| async move {
            Ok(ManifestStatusResponse {
                app_slug: req.app_slug,
                registered: true,
                build_version: Some("custom".to_owned()),
                digest: None,
                revision: Some(9_999),
                updated_at: None,
                authority_id: None,
            })
        },
    );
    assert!(installed_custom);

    let reg = build_record_registry();
    let hub_authz =
        Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
    let hub = Arc::new(AuthSyncHub::new(hub_authz));
    hub.attach_mesh(hub_mesh);
    AuthSyncHub::install_mesh_handlers(&hub, &hub_registrar);

    let duplicate = hub_registrar.register_call(
        MESH_METHOD_MANIFEST_STATUS,
        move |_caller, req: ManifestStatusRequest| async move {
            Ok(ManifestStatusResponse {
                app_slug: req.app_slug,
                registered: false,
                build_version: None,
                digest: None,
                revision: Some(1),
                updated_at: None,
                authority_id: None,
            })
        },
    );
    assert!(!duplicate, "duplicate registration must be rejected");

    let resp: ManifestStatusResponse = spoke_mesh
        .peer("gw-hub")
        .call(
            MESH_METHOD_MANIFEST_STATUS,
            &ManifestStatusRequest {
                app_slug: "gw-isobay".to_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        resp.revision,
        Some(9_999),
        "builtin handler must not silently overwrite custom handler"
    );
    assert!(hub.manifests().is_empty());
}
