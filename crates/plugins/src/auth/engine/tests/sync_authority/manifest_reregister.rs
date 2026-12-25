use super::make_manifest;
use crate::auth::engine::store::{EntityStore, MemoryEntityStore};
use crate::auth::engine::{CedarAuthorizer, SqlEntityStore};
use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncSpoke, RoleTemplateManifest};
use crate::mesh::plugin::test_mesh_loopback_pair;
use kxed_core::auth::{EntityTypeSchema, SchemaRegistry};
use sea_orm::Database;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn multi_role_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("Employee").with_member_of(["Group", "AppRole"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("Group").with_member_of(["AppRole"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("App")).unwrap();
    reg.register_entity(EntityTypeSchema::new("AppRole"))
        .unwrap();
    reg
}

fn manifest_with_roles(slug: &str) -> AppAuthzManifest {
    let mut m = make_manifest(slug);
    m.display_name = Some("Game Console".to_owned());
    m.role_templates = vec![
        RoleTemplateManifest {
            role_key: "site_admin".to_owned(),
            display_name: Some("Site Admin".to_owned()),
            actions: vec!["Site::Manage".to_owned()],
            ..Default::default()
        },
        RoleTemplateManifest {
            role_key: "site_viewer".to_owned(),
            display_name: Some("Site Viewer".to_owned()),
            actions: vec!["Site::View".to_owned()],
            ..Default::default()
        },
    ];
    m
}

async fn empty_sql_hub(reg: &SchemaRegistry) -> (Arc<AuthSyncHub>, Arc<SqlEntityStore>, String) {
    let store = Arc::new(SqlEntityStore::new(
        Database::connect("sqlite::memory:").await.unwrap(),
    ));
    store.ensure_schema().await.unwrap();
    let authz = Arc::new(CedarAuthorizer::build(reg, "", store.clone()).unwrap());
    let hub = Arc::new(AuthSyncHub::new(authz).with_app_role_materialization());
    let authority = hub.authority_id().await.unwrap();
    (hub, store, authority)
}

#[tokio::test]
async fn hub_swap_to_empty_store_auto_reregisters_manifest_on_sync_once() {
    let reg = multi_role_registry();
    let (hub_a, _store_a, auth_a) = empty_sql_hub(&reg).await;
    let (hub_b, store_b, auth_b) = empty_sql_hub(&reg).await;
    assert_ne!(auth_a, auth_b);

    let spoke_store = Arc::new(SqlEntityStore::new(
        Database::connect("sqlite::memory:").await.unwrap(),
    ));
    spoke_store.ensure_schema().await.unwrap();
    let spoke_authz = Arc::new(CedarAuthorizer::build(&reg, "", spoke_store.clone()).unwrap());
    let spoke = Arc::new(
        AuthSyncSpoke::new(manifest_with_roles("gw-game"), spoke_authz.clone())
            .with_hub_peer("gw-hub"),
    );

    // 1. 首次连上 Hub A，完成注册与同步。
    let ((hub_a_mesh, hub_a_reg), (spoke_mesh_a, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
    hub_a.attach_mesh(hub_a_mesh);
    AuthSyncHub::install_mesh_handlers(&hub_a, &hub_a_reg);
    spoke.attach_mesh(spoke_mesh_a);

    let ack_a = spoke
        .ensure_manifest_registered_via_mesh()
        .await
        .unwrap()
        .expect("initial registration must execute");
    assert!(ack_a.accepted);
    assert_eq!(ack_a.authority_id.as_deref(), Some(auth_a.as_str()));
    assert!(spoke.is_manifest_registered());
    assert_eq!(
        spoke.registered_authority_id().as_deref(),
        Some(auth_a.as_str())
    );
    assert!(spoke.sync_once_via_mesh().await.unwrap());
    assert_eq!(hub_a.manifests().len(), 1);

    // 2. 不重启 Spoke，切换到全新空 Hub B（新 authority_id，初始 revision=0）。
    let updates_b = Arc::new(AtomicUsize::new(0));
    let updates_b_obs = Arc::clone(&updates_b);
    hub_b.on_manifest_updated(move |_| {
        updates_b_obs.fetch_add(1, Ordering::SeqCst);
    });
    let ((hub_b_mesh, hub_b_reg), (spoke_mesh_b, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
    hub_b.attach_mesh(hub_b_mesh);
    AuthSyncHub::install_mesh_handlers(&hub_b, &hub_b_reg);
    spoke.attach_mesh(spoke_mesh_b);

    // 业务路径或同步循环只需调一次 sync_once_via_mesh，即可发现 authority 切换并自动重注册。
    assert!(spoke.sync_once_via_mesh().await.unwrap());
    assert_eq!(updates_b.load(Ordering::SeqCst), 1);
    assert_eq!(hub_b.manifests().len(), 1);
    assert_eq!(hub_b.manifests()[0].app_slug, "gw-game");
    assert_eq!(hub_b.manifests()[0].role_templates.len(), 2);

    let roles_b = store_b.list_entities_by_type("AppRole").await.unwrap();
    assert_eq!(roles_b.len(), 2, "Hub B must materialize AppRole entities");
    assert!(spoke.is_manifest_registered());
    assert_eq!(
        spoke.registered_authority_id().as_deref(),
        Some(auth_b.as_str())
    );
    assert!(
        spoke_authz.revision() >= 1,
        "spoke should also pull materialized entities after re-registration"
    );

    // 3. 重复触发保持幂等：不再重新注册。
    assert!(!spoke.sync_once_via_mesh().await.unwrap());
    assert!(
        spoke
            .ensure_manifest_registered_via_mesh()
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(updates_b.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn hub_swap_reregistration_is_idempotent_under_concurrent_triggers() {
    let reg = multi_role_registry();
    let store = Arc::new(MemoryEntityStore::new());
    let authz = Arc::new(CedarAuthorizer::build(&reg, "", store.clone()).unwrap());
    let spoke =
        Arc::new(AuthSyncSpoke::new(manifest_with_roles("gw-game"), authz).with_hub_peer("gw-hub"));
    let mut rng = crate::proptest_support::Rng::new(0x8389_3869);
    for generation in 0..8 {
        let (hub, hub_store, authority) = empty_sql_hub(&reg).await;
        let register_count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&register_count);
        hub.on_manifest_updated(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let ((hub_mesh, handlers), (spoke_mesh, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
        hub.attach_mesh(hub_mesh);
        AuthSyncHub::install_mesh_handlers(&hub, &handlers);
        spoke.attach_mesh(spoke_mesh);
        if generation == 0 {
            spoke.ensure_manifest_registered_via_mesh().await.unwrap();
        }

        let mut handles = Vec::new();
        for _ in 0..rng.range(2, 10) {
            let s = Arc::clone(&spoke);
            handles.push(tokio::spawn(async move {
                s.sync_once_via_mesh().await.unwrap();
                if generation % 2 == 0 {
                    s.ensure_manifest_registered_via_mesh().await.unwrap();
                }
            }));
        }
        for h in handles {
            h.await.unwrap();
        }

        assert_eq!(register_count.load(Ordering::SeqCst), 1, "hub={generation}");
        assert_eq!(spoke.registered_authority_id(), Some(authority));
        assert_eq!(hub.manifests().len(), 1);
        let expected = hub_store.list_entities_by_type("AppRole").await.unwrap();
        assert_eq!(expected.len(), 2);
        let found = store.list_entities_by_type("AppRole").await.unwrap();
        assert_eq!(found.len(), 2);
        for role in expected {
            assert!(found.iter().any(|row| row.uid == role.uid));
        }
    }
}

#[tokio::test]
async fn invalidation_broadcast_from_new_hub_triggers_manifest_recovery() {
    let reg = multi_role_registry();
    let (hub_a, _, _) = empty_sql_hub(&reg).await;
    let (hub_c, _, auth_c) = empty_sql_hub(&reg).await;

    let spoke_authz =
        Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
    let spoke = Arc::new(
        AuthSyncSpoke::new(manifest_with_roles("gw-game"), spoke_authz).with_hub_peer("gw-hub"),
    );

    let ((hub_a_mesh, hub_a_reg), (spoke_mesh_a, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
    hub_a.attach_mesh(hub_a_mesh);
    AuthSyncHub::install_mesh_handlers(&hub_a, &hub_a_reg);
    spoke.attach_mesh(spoke_mesh_a);
    spoke.ensure_manifest_registered_via_mesh().await.unwrap();
    spoke.sync_once_via_mesh().await.unwrap();

    // 切到空 Hub C，仅由 Hub C 发出失效广播触发 Spoke 自动恢复。
    let ((hub_c_mesh, hub_c_reg), (spoke_mesh_c, spoke_reg_c)) =
        test_mesh_loopback_pair("gw-hub", "gw-game");
    hub_c.attach_mesh(hub_c_mesh);
    AuthSyncHub::install_mesh_handlers(&hub_c, &hub_c_reg);
    spoke.attach_mesh(spoke_mesh_c);
    AuthSyncSpoke::install_mesh_handlers(&spoke, &spoke_reg_c);

    let inv = hub_c.build_invalidation(vec![], false).await.unwrap();
    let report = hub_c.broadcast_invalidation(&inv).await;
    assert_eq!(report.delivered_instances, 1);
    assert_eq!(report.delivered_peers, 1);
    assert!(report.is_all_delivered());

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while tokio::time::Instant::now() < deadline {
        if hub_c.manifests().len() == 1
            && spoke.registered_authority_id().as_deref() == Some(auth_c.as_str())
        {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(hub_c.manifests().len(), 1);
    assert_eq!(
        spoke.registered_authority_id().as_deref(),
        Some(auth_c.as_str())
    );
}

#[tokio::test]
async fn failed_reregistration_keeps_invalidated_state_until_hub_recovers() {
    let reg = multi_role_registry();
    let (hub_a, _, _) = empty_sql_hub(&reg).await;
    let (hub_b, _, auth_b) = empty_sql_hub(&reg).await;

    let spoke_authz =
        Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
    let spoke = Arc::new(
        AuthSyncSpoke::new(manifest_with_roles("gw-game"), spoke_authz).with_hub_peer("gw-hub"),
    );

    let ((hub_a_mesh, hub_a_reg), (spoke_mesh_a, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
    hub_a.attach_mesh(hub_a_mesh);
    AuthSyncHub::install_mesh_handlers(&hub_a, &hub_a_reg);
    spoke.attach_mesh(spoke_mesh_a);
    spoke.ensure_manifest_registered_via_mesh().await.unwrap();
    spoke.sync_once_via_mesh().await.unwrap();

    // 切换到新 Hub B，但仅允许 pull_delta 而不注册 register_manifest 模拟注册瞬时失败。
    let ((hub_b_mesh, hub_b_reg), (spoke_mesh_b, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
    hub_b.attach_mesh(hub_b_mesh);
    let hub_b_pull = Arc::clone(&hub_b);
    hub_b_reg.register_stream(
        crate::auth::sync::MESH_METHOD_PULL_DELTA,
        move |_caller, req: crate::auth::sync::PullDeltaRequest, stream| {
            let hub = Arc::clone(&hub_b_pull);
            async move {
                let delta = hub
                    .export_delta(req.since_revision)
                    .await
                    .map_err(kxed_core::AppErr::from)?;
                let json = serde_json::to_vec(&delta)
                    .map_err(|e| kxed_core::AppErr::internal(e.to_string()))?;
                stream
                    .send(&(json.len() as u64))
                    .await
                    .map_err(|e| kxed_core::AppErr::internal(e.to_string()))?;
                for chunk in json.chunks(stream.max_item_bytes()) {
                    stream
                        .send_bytes(chunk.to_vec())
                        .await
                        .map_err(|e| kxed_core::AppErr::internal(e.to_string()))?;
                }
                stream
                    .close()
                    .map_err(|e| kxed_core::AppErr::internal(e.to_string()))
            }
        },
    );
    spoke.attach_mesh(spoke_mesh_b);

    // 首次 sync_once_via_mesh 发现 authority 切换并完成镜像切换，但重注册失败返回 Err，状态保持未注册。
    assert!(spoke.sync_once_via_mesh().await.is_err());
    assert!(!spoke.is_manifest_registered());
    assert!(spoke.registered_authority_id().is_none());

    // 补全 Hub B 的全部 Mesh 处理器（模拟 Hub 恢复）后，再次 sync_once_via_mesh 立即补齐清单。
    AuthSyncHub::install_mesh_handlers(&hub_b, &hub_b_reg);
    assert!(spoke.sync_once_via_mesh().await.unwrap());
    assert!(spoke.is_manifest_registered());
    assert_eq!(
        spoke.registered_authority_id().as_deref(),
        Some(auth_b.as_str())
    );
    assert_eq!(hub_b.manifests().len(), 1);
}
