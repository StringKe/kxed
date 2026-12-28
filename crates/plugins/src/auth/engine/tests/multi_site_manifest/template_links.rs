use super::multi_site_registry;
use crate::auth::engine::store::{
    EntityStore, MemoryEntityStore, StoredEntity, StoredPolicyTemplate, StoredTemplateLink,
};
use crate::auth::engine::{CedarAuthorizer, SqlEntityStore};
use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncSpoke, RoleTemplateManifest};
use crate::mesh::plugin::test_mesh_loopback_pair;
use kxed_core::audit::Actor;
use kxed_core::auth::{
    ActionSchema, AttrValue, AuthContext, Authorizer, AuthzRequest, BatchAuthzRequest,
    BatchResource, EntityTypeSchema, EntityUid, SchemaFragment, SchemaRegistry,
};
use sea_orm::Database;
use std::collections::BTreeMap;
use std::sync::Arc;

fn okcall_only_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("Employee").with_member_of(["Group", "AppRole"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("Group").with_member_of(["AppRole"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("App")).unwrap();
    reg.register_entity(EntityTypeSchema::new("AppRole"))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("CallRecord"))
        .unwrap();
    reg.register_action(ActionSchema {
        id: "CallRecord::Action::\"Read\"".to_owned(),
        namespace: "CallRecord".to_owned(),
        name: "Read".to_owned(),
        principal_types: vec!["Employee".to_owned()],
        resource_types: vec!["CallRecord".to_owned()],
        read: true,
        write: false,
        sensitive: false,
    })
    .unwrap();
    reg
}

fn site_req(principal: &EntityUid, action: &str, site_id: &str) -> AuthzRequest {
    let mut attrs = BTreeMap::new();
    attrs.insert("id".to_owned(), AttrValue::String(site_id.to_owned()));
    AuthzRequest::new(principal.clone(), action)
        .with_resource(EntityUid::new("Site", site_id).unwrap(), attrs)
}

async fn run_b1_scoped_template_link_e2e(
    hub_store: Arc<dyn EntityStore>,
    spoke_store: Arc<dyn EntityStore>,
) {
    let reg = multi_site_registry();
    let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
    let hub = Arc::new(AuthSyncHub::new(hub_authz).with_app_role_materialization());

    let spoke_authz = Arc::new(CedarAuthorizer::build(&reg, "", spoke_store.clone()).unwrap());
    let manifest = AppAuthzManifest {
        app_slug: "gw-game".to_owned(),
        build_version: "3.0.0".to_owned(),
        schema_fragment: SchemaFragment::new(Some("GwGame".to_owned())),
        action_ids: vec![
            "Site::Action::\"View\"".to_owned(),
            "Site::Action::\"Manage\"".to_owned(),
        ],
        display_name: Some("游戏管理台".to_owned()),
        admin_url: None,
        role_templates: vec![
            RoleTemplateManifest {
                role_key: "site_admin".to_owned(),
                display_name: Some("站点管理员".to_owned()),
                actions: vec![
                    "Site::Action::\"View\"".to_owned(),
                    "Site::Action::\"Manage\"".to_owned(),
                ],
                scope_type: Some("Site".to_owned()),
                policy_template: Some(
                    r#"permit(principal == ?principal, action in [Site::Action::"View", Site::Action::"Manage"], resource == ?resource);"#
                        .to_owned(),
                ),
                ..Default::default()
            },
            RoleTemplateManifest {
                role_key: "site_viewer".to_owned(),
                display_name: Some("站点只读".to_owned()),
                actions: vec!["Site::Action::\"View\"".to_owned()],
                scope_type: Some("Site".to_owned()),
                policy_template: Some(
                    r#"permit(principal == ?principal, action == Site::Action::"View", resource == ?resource);"#
                        .to_owned(),
                ),
                ..Default::default()
            },
        ],
    };

    let spoke = AuthSyncSpoke::new(manifest, spoke_authz.clone()).with_hub_peer("gw-hub");
    let ((hub_mesh, hub_reg), (spoke_mesh, _)) = test_mesh_loopback_pair("gw-hub", "gw-game");
    hub.attach_mesh(hub_mesh);
    AuthSyncHub::install_mesh_handlers(&hub, &hub_reg);
    spoke.attach_mesh(spoke_mesh);

    // Spoke 注册 O(1) 职责模板清单；Hub 自动物化 AppRole 元数据与 Cedar Policy Template。
    spoke.register_manifest_via_mesh().await.unwrap();
    let templates = hub_store.list_policy_templates().await.unwrap();
    assert_eq!(templates.len(), 2);
    assert_eq!(templates[0].id, "gw-game:site_admin");
    assert_eq!(templates[0].app_slug.as_deref(), Some("gw-game"));
    let roles = hub_store.list_entities_by_type("AppRole").await.unwrap();
    let admin_role = roles
        .iter()
        .find(|r| r.uid.id() == "gw-game:site_admin")
        .unwrap();
    assert_eq!(admin_role.metadata_value()["scope_type"], "Site");
    assert_eq!(
        admin_role.metadata_value()["policy_template_id"],
        "gw-game:site_admin"
    );

    // Hub 为 Alice 授予：s001 为 site_admin，s002..=s050 为 site_viewer（不产生笛卡尔积越权）。
    let actor = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("Employee", "alice").unwrap();
    hub_store
        .upsert_entity(StoredEntity::new(alice.clone()), &actor, "seed alice")
        .await
        .unwrap();
    hub_store
        .link_template(
            StoredTemplateLink::new(
                "alice:site_admin:s001",
                "gw-game:site_admin",
                Some(alice.clone()),
                Some(EntityUid::new("Site", "s001").unwrap()),
                &actor,
                "grant s001 admin",
            ),
            &actor,
            "grant s001 admin",
        )
        .await
        .unwrap();
    for idx in 2..=50 {
        let site_id = format!("s{idx:03}");
        hub_store
            .link_template(
                StoredTemplateLink::new(
                    format!("alice:site_viewer:{site_id}"),
                    "gw-game:site_viewer",
                    Some(alice.clone()),
                    Some(EntityUid::new("Site", site_id.as_str()).unwrap()),
                    &actor,
                    "grant site viewer",
                ),
                &actor,
                "grant site viewer",
            )
            .await
            .unwrap();
    }

    // Spoke 拉取快照并验证单条鉴权与 1000 站点内存目录批量授权（TPE 折叠为 HashSet）。
    assert!(spoke.sync_once_via_mesh().await.unwrap());
    assert!(
        spoke_authz
            .inspect(&site_req(&alice, "Site::Action::\"Manage\"", "s001"))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(
        !spoke_authz
            .inspect(&site_req(&alice, "Site::Action::\"Manage\"", "s002"))
            .await
            .unwrap()
            .is_allowed(),
        "s002 viewer must NOT leak Manage permission from s001 admin"
    );
    assert!(
        spoke_authz
            .inspect(&site_req(&alice, "Site::Action::\"View\"", "s050"))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(
        !spoke_authz
            .inspect(&site_req(&alice, "Site::Action::\"View\"", "s051"))
            .await
            .unwrap()
            .is_allowed()
    );

    let catalog: Vec<BatchResource> = (1..=1000)
        .map(|i| {
            let sid = format!("s{i:03}");
            let mut attrs = BTreeMap::new();
            attrs.insert("id".to_owned(), AttrValue::String(sid.clone()));
            BatchResource::new(EntityUid::new("Site", sid).unwrap(), attrs)
        })
        .collect();
    let allowed_view = spoke_authz
        .authorize_batch(&BatchAuthzRequest::new(
            alice.clone(),
            "Site::Action::\"View\"",
            "Site",
            catalog.clone(),
            AuthContext::default(),
        ))
        .await
        .unwrap();
    let allowed_view_indices: Vec<usize> = allowed_view
        .iter()
        .enumerate()
        .filter_map(|(idx, &ok)| ok.then_some(idx))
        .collect();
    assert_eq!(allowed_view_indices, (0..50).collect::<Vec<_>>());
    let allowed_manage = spoke_authz
        .authorize_batch(&BatchAuthzRequest::new(
            alice.clone(),
            "Site::Action::\"Manage\"",
            "Site",
            catalog.clone(),
            AuthContext::default(),
        ))
        .await
        .unwrap();
    let allowed_manage_indices: Vec<usize> = allowed_manage
        .iter()
        .enumerate()
        .filter_map(|(idx, &ok)| ok.then_some(idx))
        .collect();
    assert_eq!(allowed_manage_indices, vec![0]);

    // Hub 撤销单个站点 s002 链接 -> 增量同步仅携带 1 条 deleted_template_links -> Spoke 立即生效。
    let rev_before_unlink = spoke_authz.revision();
    hub_store
        .unlink_template("alice:site_viewer:s002", &actor, "revoke single site")
        .await
        .unwrap();
    let inc = hub
        .export_delta_for_app(rev_before_unlink, Some("gw-game"))
        .await
        .unwrap();
    assert!(!inc.is_full);
    assert_eq!(
        inc.deleted_template_links,
        vec!["alice:site_viewer:s002".to_owned()]
    );
    assert!(inc.template_links.is_empty());

    assert!(spoke.sync_once_via_mesh().await.unwrap());
    assert!(
        !spoke_authz
            .inspect(&site_req(&alice, "Site::Action::\"View\"", "s002"))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(
        spoke_authz
            .inspect(&site_req(&alice, "Site::Action::\"View\"", "s003"))
            .await
            .unwrap()
            .is_allowed()
    );
    let allowed_view_after = spoke_authz
        .authorize_batch(&BatchAuthzRequest::new(
            alice.clone(),
            "Site::Action::\"View\"",
            "Site",
            catalog,
            AuthContext::default(),
        ))
        .await
        .unwrap();
    assert_eq!(allowed_view_after.iter().filter(|&&ok| ok).count(), 49);
    assert!(!allowed_view_after[1], "s002 (index 1) must be revoked");

    // 多应用隔离：不含 Site 实体的其他应用 gw-okcall 从同一 Hub 同步不会受 gw-game 模板污染。
    let okcall_reg = okcall_only_registry();
    let okcall_store = Arc::new(MemoryEntityStore::new());
    let okcall_authz = Arc::new(CedarAuthorizer::build(&okcall_reg, "", okcall_store).unwrap());
    let okcall_manifest = AppAuthzManifest {
        app_slug: "gw-okcall".to_owned(),
        build_version: "1.0.0".to_owned(),
        schema_fragment: SchemaFragment::new(None),
        action_ids: vec!["CallRecord::Action::\"Read\"".to_owned()],
        display_name: None,
        admin_url: None,
        role_templates: Vec::new(),
    };
    let okcall_spoke = AuthSyncSpoke::new(okcall_manifest, okcall_authz);
    let okcall_delta = hub
        .export_delta_for_app(0, Some("gw-okcall"))
        .await
        .unwrap();
    assert!(okcall_delta.policy_templates.is_empty());
    assert!(okcall_delta.template_links.is_empty());
    okcall_spoke.apply_delta(&okcall_delta).await.unwrap();

    // 删除 site_viewer 模板级联撤销其全部链接，Spoke 同步后拒绝 s003 的 View，s001 的 Manage 仍放行。
    hub_store
        .delete_policy_template("gw-game:site_viewer", &actor, "retire viewer template")
        .await
        .unwrap();
    assert!(spoke.sync_once_via_mesh().await.unwrap());
    assert!(
        !spoke_authz
            .inspect(&site_req(&alice, "Site::Action::\"View\"", "s003"))
            .await
            .unwrap()
            .is_allowed()
    );
    assert!(
        spoke_authz
            .inspect(&site_req(&alice, "Site::Action::\"Manage\"", "s001"))
            .await
            .unwrap()
            .is_allowed()
    );

    // 直接写入全局模板后 reload_from_store 同样生效。
    spoke_store
        .put_policy_template(
            StoredPolicyTemplate::new(
                "global_site_view",
                r#"permit(principal == ?principal, action == Site::Action::"View", resource == ?resource);"#,
            ),
            &actor,
            "local reload test",
        )
        .await
        .unwrap();
    spoke_store
        .link_template(
            StoredTemplateLink::new(
                "alice:global:s099",
                "global_site_view",
                Some(alice.clone()),
                Some(EntityUid::new("Site", "s099").unwrap()),
                &actor,
                "local link",
            ),
            &actor,
            "local link",
        )
        .await
        .unwrap();
    spoke_authz.reload_from_store().await.unwrap();
    assert!(
        spoke_authz
            .inspect(&site_req(&alice, "Site::Action::\"View\"", "s099"))
            .await
            .unwrap()
            .is_allowed()
    );
}

#[tokio::test]
async fn b1_scoped_role_templates_and_cedar_template_links_work_on_memory_and_sql() {
    run_b1_scoped_template_link_e2e(
        Arc::new(MemoryEntityStore::new()),
        Arc::new(MemoryEntityStore::new()),
    )
    .await;

    let hub_sql = Arc::new(SqlEntityStore::new(
        Database::connect("sqlite::memory:").await.unwrap(),
    ));
    hub_sql.ensure_schema().await.unwrap();
    let spoke_sql = Arc::new(SqlEntityStore::new(
        Database::connect("sqlite::memory:").await.unwrap(),
    ));
    spoke_sql.ensure_schema().await.unwrap();
    run_b1_scoped_template_link_e2e(hub_sql, spoke_sql).await;
}
