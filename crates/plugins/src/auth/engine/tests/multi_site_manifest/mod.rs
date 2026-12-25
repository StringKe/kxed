#![cfg(all(feature = "auth-sync", feature = "seaorm-sqlite"))]

mod rolling_compat;
mod template_links;

use crate::auth::AuthPlugin;
use crate::auth::engine::store::MemoryEntityStore;
use crate::auth::engine::{AUTH_MANIFESTS_TABLE, CedarAuthorizer, EntityStore, SqlEntityStore};
use crate::auth::sync::{
    AppAuthzManifest, AuthSyncHub, AuthSyncSpoke, MANIFEST_ENTITY_TYPE, RoleTemplateManifest,
};
use crate::mesh::plugin::test_mesh_loopback_pair;
use kxed_core::auth::{
    ActionSchema, AttrSchema, AttrType, EntityTypeSchema, SchemaFragment, SchemaRegistry,
};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use sea_orm::{Database, DbBackend};
use std::sync::Arc;

pub(super) fn multi_site_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("Employee").with_member_of(["Group", "AppRole"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("Group").with_member_of(["AppRole"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("App")).unwrap();
    reg.register_entity(EntityTypeSchema::new("AppRole"))
        .unwrap();
    reg.register_entity(
        EntityTypeSchema::new("Site").with_attr("id", AttrSchema::required(AttrType::String)),
    )
    .unwrap();
    for (name, read, write) in [("View", true, false), ("Manage", false, true)] {
        reg.register_action(ActionSchema {
            id: format!("Site::Action::\"{name}\""),
            namespace: "Site".to_owned(),
            name: name.to_owned(),
            principal_types: vec!["Employee".to_owned()],
            resource_types: vec!["Site".to_owned()],
            read,
            write,
            sensitive: false,
        })
        .unwrap();
    }
    reg
}

#[tokio::test]
async fn large_manifest_streams_over_mesh_and_persists_isolated_from_entities() {
    let reg = multi_site_registry();
    let hub_store = Arc::new(SqlEntityStore::new(
        Database::connect("sqlite::memory:").await.unwrap(),
    ));
    hub_store.ensure_schema().await.unwrap();
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
    let hub = Arc::new(AuthSyncHub::new(hub_authz).with_app_role_materialization());
    let hub_auth_id = hub.authority_id().await.unwrap();

    let spoke_store = Arc::new(MemoryEntityStore::new());
    let spoke_authz = Arc::new(CedarAuthorizer::build(&reg, "", spoke_store).unwrap());

    // 构造 1200 个角色模板，JSON 远超 Mesh 单帧 64 KiB 上限，强制触发跨帧分片流式传输。
    let role_templates: Vec<RoleTemplateManifest> = (0..1200)
        .map(|i| RoleTemplateManifest {
            role_key: format!("site_{i:04}_operator"),
            display_name: Some(format!("站点 {i:04} 运营管理员职责描述与菜单权限集合")),
            actions: vec!["Site::Action::\"View\"".to_owned()],
            ..Default::default()
        })
        .collect();
    let manifest = AppAuthzManifest {
        app_slug: "gw-game".to_owned(),
        build_version: "2.4.0".to_owned(),
        schema_fragment: SchemaFragment::new(Some("GwGame".to_owned())),
        action_ids: vec![
            "Site::Action::\"View\"".to_owned(),
            "Site::Action::\"Manage\"".to_owned(),
        ],
        display_name: Some("游戏多站点控制台".to_owned()),
        admin_url: Some("https://game.example.com/admin".to_owned()),
        role_templates,
    };
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap().len();
    assert!(
        manifest_bytes > 128 * 1024,
        "manifest must exceed 128 KiB to verify streaming beyond 64 KiB frame cap (got {manifest_bytes})"
    );
    let expected_digest = manifest.digest();

    let spoke = AuthSyncSpoke::new(manifest, spoke_authz).with_hub_peer("gw-hub");
    let ((hub_mesh, hub_reg), (spoke_mesh, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
    hub.attach_mesh(hub_mesh);
    AuthSyncHub::install_mesh_handlers(&hub, &hub_reg);
    spoke.attach_mesh(spoke_mesh);

    let ack = spoke.register_manifest_via_mesh().await.unwrap();
    assert!(ack.accepted);
    assert_eq!(ack.authority_id.as_deref(), Some(hub_auth_id.as_str()));
    assert_eq!(
        ack.manifest_digest.as_deref(),
        Some(expected_digest.as_str())
    );

    // 1. 清单独立落在 kxed_auth_manifests，不混入 kxed_auth_entities，也不进入 export_delta 广播。
    assert!(
        hub_store
            .list_entities_by_type(MANIFEST_ENTITY_TYPE)
            .await
            .unwrap()
            .is_empty(),
        "manifests must not be stored in kxed_auth_entities"
    );
    let persisted = hub.load_persisted_manifests().await.unwrap();
    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].role_templates.len(), 1200);

    let delta = hub.export_delta(0).await.unwrap();
    assert!(
        delta
            .entities
            .iter()
            .all(|e| e.uid.entity_type() != MANIFEST_ENTITY_TYPE),
        "export_delta must never leak AppAuthzManifest payloads"
    );

    // 2. 验证 MySQL/TiDB 专用清单表 DDL 使用 MEDIUMTEXT 规避 64 KiB TEXT 截断。
    let mysql_ddl = SqlEntityStore::manifests_table_ddl(DbBackend::MySql, AUTH_MANIFESTS_TABLE);
    assert!(
        mysql_ddl.contains("manifest_json MEDIUMTEXT NOT NULL"),
        "MySQL manifest DDL must use MEDIUMTEXT: {mysql_ddl}"
    );

    // 3. 验证本地与远端状态探查均返回一致摘要与版本。
    let local_status = spoke.manifest_status();
    assert!(local_status.registered);
    assert_eq!(local_status.local_digest, expected_digest);
    assert_eq!(
        local_status.accepted_digest.as_deref(),
        Some(expected_digest.as_str())
    );
    assert_eq!(local_status.consecutive_failures, 0);
    assert!(local_status.last_error.is_none());

    let hub_status = spoke.query_hub_manifest_status_via_mesh().await.unwrap();
    assert!(hub_status.registered);
    assert_eq!(hub_status.app_slug, "gw-game");
    assert_eq!(hub_status.build_version.as_deref(), Some("2.4.0"));
    assert_eq!(hub_status.digest.as_deref(), Some(expected_digest.as_str()));
    assert_eq!(
        hub_status.authority_id.as_deref(),
        Some(hub_auth_id.as_str())
    );
    assert_eq!(hub_status.revision, Some(ack.revision));
}

#[tokio::test]
async fn require_manifest_registered_gates_plugin_readiness_and_tracks_failure_diagnostics() {
    let manifest = AppAuthzManifest {
        app_slug: "gw-game".to_owned(),
        build_version: "1.0.0".to_owned(),
        schema_fragment: SchemaFragment::new(None),
        action_ids: Vec::new(),
        display_name: None,
        admin_url: None,
        role_templates: Vec::new(),
    };

    // 1. 默认关闭 require_manifest_registered：Spoke 启动即就绪。
    let mut default_app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.sync.mode", "spoke")
        .config_override("auth.sync.hub_peer", "gw-hub")
        .plugin(AuthPlugin::new().with_sync_manifest(manifest.clone()))
        .boot()
        .await
        .unwrap();
    assert!(
        default_app.readiness().is_every_plugin_ready(),
        "require_manifest_registered must default to false"
    );
    default_app.shutdown().await.unwrap();

    // 2. 显式开启 require_manifest_registered = true：清单注册完成前插件就绪保持为红（/readyz 503）。
    let mut gated_app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.sync.mode", "spoke")
        .config_override("auth.sync.hub_peer", "gw-hub")
        .config_override("auth.sync.reconcile_interval_secs", 1)
        .config_override("auth.sync.require_manifest_registered", true)
        .plugin(AuthPlugin::new().with_sync_manifest(manifest))
        .boot()
        .await
        .unwrap();
    let readiness = gated_app.readiness();
    tokio::time::timeout(EVENT_LIMIT, async {
        while readiness.is_every_plugin_ready() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("require_manifest_registered=true must turn plugin readiness red until registered");

    // 3. 验证失败计数与恢复清零诊断语义，以及注册完成后插件就绪自动转绿。
    let spoke = gated_app.state::<AuthSyncSpoke>().unwrap();
    let ((hub_mesh, hub_reg), (spoke_mesh, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
    spoke.attach_mesh(spoke_mesh);
    assert!(spoke.register_manifest_via_mesh().await.is_err());
    assert!(spoke.register_manifest_via_mesh().await.is_err());
    let failing = spoke.manifest_status();
    assert!(!failing.registered);
    assert!(failing.consecutive_failures >= 2);
    assert!(failing.last_error.is_some());

    let reg = multi_site_registry();
    let hub_authz =
        Arc::new(CedarAuthorizer::build(&reg, "", Arc::new(MemoryEntityStore::new())).unwrap());
    let hub = Arc::new(AuthSyncHub::new(hub_authz));
    hub.attach_mesh(hub_mesh);
    AuthSyncHub::install_mesh_handlers(&hub, &hub_reg);

    tokio::time::timeout(EVENT_LIMIT, async {
        while !readiness.is_every_plugin_ready() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("readiness must turn green once manifest registers with hub");

    let recovered = spoke.manifest_status();
    assert!(recovered.registered);
    assert_eq!(recovered.consecutive_failures, 0);
    assert!(recovered.last_error.is_none());
    assert_eq!(
        recovered.accepted_digest.as_deref(),
        Some(spoke.manifest_digest())
    );
    gated_app.shutdown().await.unwrap();
}
