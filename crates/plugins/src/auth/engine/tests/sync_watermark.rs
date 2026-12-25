#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    feature = "auth-sync"
))]
mod p0_02_dual_spoke {
    use super::super::support::build_record_registry;
    use crate::auth::engine::authorizer::CedarAuthorizer;
    use crate::auth::engine::store::{
        EntityStore, MemoryEntityStore, StoredEdge, StoredEntity, StoredPolicy, now_utc_us,
    };
    use crate::auth::engine::store_sql::SqlEntityStore;
    use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncSpoke};
    use crate::mesh::plugin::test_mesh_loopback_pair;
    use kxed_core::audit::Actor;
    use kxed_core::auth::{AttrValue, Authorizer, AuthzRequest, DenyReason, EntityUid};
    use sea_orm::Database;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    fn make_record_req(
        principal: &EntityUid,
        record_id: &str,
        tenant_id: &str,
        locked: bool,
    ) -> AuthzRequest {
        let mut attrs = BTreeMap::new();
        attrs.insert("id".to_owned(), AttrValue::Int(1));
        attrs.insert(
            "tenant_id".to_owned(),
            AttrValue::String(tenant_id.to_owned()),
        );
        attrs.insert("owner_id".to_owned(), AttrValue::String("owner".to_owned()));
        attrs.insert(
            "visibility".to_owned(),
            AttrValue::String("public".to_owned()),
        );
        attrs.insert("amount".to_owned(), AttrValue::Int(10));
        attrs.insert("locked".to_owned(), AttrValue::Bool(locked));
        AuthzRequest::new(principal.clone(), "Record::Action::\"View\"")
            .with_resource(EntityUid::new("Record", record_id).unwrap(), attrs)
    }

    fn make_manifest(slug: &str) -> AppAuthzManifest {
        AppAuthzManifest {
            app_slug: slug.to_owned(),
            build_version: "1.0.0".to_owned(),
            schema_fragment: kxed_core::auth::SchemaFragment::new(None),
            action_ids: vec!["Record::View".to_owned()],
            display_name: Some(slug.to_owned()),
            admin_url: None,
            role_templates: Vec::new(),
        }
    }

    async fn pump_local_role_writes(store: &dyn EntityStore, count: usize) {
        let sso_actor = Actor::system();
        for i in 0..count {
            let u = EntityUid::new("AdminUser", format!("local-{i}")).unwrap();
            let r = EntityUid::new("Role", format!("local-role-{i}")).unwrap();
            store
                .grant_edge(
                    StoredEdge::new(u.clone(), r.clone(), &sso_actor, "local sso projection"),
                    &sso_actor,
                    "local sso projection",
                )
                .await
                .unwrap();
            if i % 2 == 1 {
                store
                    .revoke_edge(&u, &r, &sso_actor, "local sso cleanup")
                    .await
                    .unwrap();
            }
        }
    }

    #[tokio::test]
    async fn dual_isolated_spokes_separate_authoritative_and_local_watermarks() {
        let reg = build_record_registry();
        let hub_db = Database::connect("sqlite::memory:").await.unwrap();
        let hub_store = Arc::new(SqlEntityStore::new(hub_db));
        hub_store.ensure_schema().await.unwrap();
        let hub_authz = Arc::new(CedarAuthorizer::build(&reg, "", hub_store.clone()).unwrap());
        let hub = Arc::new(AuthSyncHub::new(hub_authz));

        // Spoke A: 独立 SQLite 文件库（用于验证进程重启后权威水位持久化）
        let tmp_dir = tempfile::tempdir().unwrap();
        let spoke_a_path = tmp_dir.path().join("spoke_a.sqlite");
        let spoke_a_url = format!("sqlite://{}?mode=rwc", spoke_a_path.display());
        let spoke_a_db = Database::connect(&spoke_a_url).await.unwrap();
        let spoke_a_store = Arc::new(SqlEntityStore::new(spoke_a_db));
        spoke_a_store.ensure_schema().await.unwrap();
        let spoke_a_authz =
            Arc::new(CedarAuthorizer::build(&reg, "", spoke_a_store.clone()).unwrap());

        // Spoke B: 独立内存存储
        let spoke_b_store = Arc::new(MemoryEntityStore::new());
        let spoke_b_authz =
            Arc::new(CedarAuthorizer::build(&reg, "", spoke_b_store.clone()).unwrap());

        let ((hub_mesh_a, hub_reg_a), (spoke_a_mesh, _)) =
            test_mesh_loopback_pair("gw-hub", "gw-spoke-a");
        AuthSyncHub::install_mesh_handlers(&hub, &hub_reg_a);
        hub.attach_mesh(hub_mesh_a);
        let spoke_a = Arc::new(
            AuthSyncSpoke::new(make_manifest("gw-spoke-a"), spoke_a_authz.clone())
                .with_hub_peer("gw-hub"),
        );
        spoke_a.attach_mesh(spoke_a_mesh);

        let spoke_b = Arc::new(
            AuthSyncSpoke::new(make_manifest("gw-spoke-b"), spoke_b_authz.clone())
                .with_hub_peer("gw-hub"),
        );

        // 1. 两个 Spoke 本地高频写入 SSO 角色边，推高本地水位远高于 Hub 权威版本
        pump_local_role_writes(spoke_a_store.as_ref(), 12).await;
        pump_local_role_writes(spoke_b_store.as_ref(), 12).await;
        assert!(spoke_a_store.current_revision().await.unwrap() >= 18);
        assert!(spoke_b_store.current_revision().await.unwrap() >= 18);
        assert_eq!(spoke_a_store.authoritative_revision().await.unwrap(), 0);
        assert_eq!(spoke_b_store.authoritative_revision().await.unwrap(), 0);

        // 2. Hub 写入低版本号权威数据（租户边界 + 显式 forbid）
        let admin = Actor::new("AdminUser", "root").unwrap();
        let alice = EntityUid::new("AdminUser", "alice").unwrap();
        let bob = EntityUid::new("AdminUser", "bob").unwrap();
        let role_fin = EntityUid::new("Role", "finance").unwrap();
        for (uid, tenant) in [(&alice, "t1"), (&bob, "t2")] {
            hub_store
                .upsert_entity(
                    StoredEntity::new(uid.clone())
                        .with_attr("tenant_id", tenant)
                        .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
                    &admin,
                    "seed employee",
                )
                .await
                .unwrap();
            hub_store
                .grant_edge(
                    StoredEdge::new(uid.clone(), role_fin.clone(), &admin, "grant finance"),
                    &admin,
                    "grant finance",
                )
                .await
                .unwrap();
        }
        hub_store
            .put_policy(
                StoredPolicy {
                    id: "tenant-finance-policy".to_owned(),
                    source: r#"
                        @id("tenant-finance-permit")
                        permit(
                            principal is AdminUser in Role::"finance",
                            action == Record::Action::"View",
                            resource is Record
                        ) when {
                            principal.tenant_id == resource.tenant_id
                        };
                        @id("locked-record-forbid")
                        forbid(
                            principal,
                            action == Record::Action::"View",
                            resource is Record
                        ) when {
                            resource.locked == true
                        };
                    "#
                    .to_owned(),
                    revision: 0,
                    enabled: true,
                },
                &admin,
                "publish tenant finance policy",
            )
            .await
            .unwrap();

        let hub_rev1 = hub_store.current_revision().await.unwrap();
        assert!(
            hub_rev1 < spoke_a_store.current_revision().await.unwrap(),
            "Hub rev ({hub_rev1}) must be lower than Spoke local rev"
        );

        // Spoke A 经 Mesh 拉取，Spoke B 直接应用快照：两者均必须安装成功
        assert!(spoke_a.sync_once_via_mesh().await.unwrap());
        let snap1 = hub.export_delta(0).await.unwrap();
        spoke_b.apply_delta(&snap1).await.unwrap();
        assert_eq!(
            spoke_a_store.authoritative_revision().await.unwrap(),
            hub_rev1
        );
        assert_eq!(
            spoke_b_store.authoritative_revision().await.unwrap(),
            hub_rev1
        );

        let alice_t1 = make_record_req(&alice, "1", "t1", false);
        let alice_t2 = make_record_req(&alice, "2", "t2", false);
        let alice_t1_locked = make_record_req(&alice, "3", "t1", true);
        let bob_t2 = make_record_req(&bob, "4", "t2", false);
        for authz in [&spoke_a_authz, &spoke_b_authz] {
            assert!(authz.inspect(&alice_t1).await.unwrap().is_allowed());
            assert!(authz.inspect(&bob_t2).await.unwrap().is_allowed());
            assert!(!authz.inspect(&alice_t2).await.unwrap().is_allowed());
            let locked_dec = authz.inspect(&alice_t1_locked).await.unwrap();
            assert!(!locked_dec.is_allowed());
            assert!(matches!(
                locked_dec.deny_reason,
                Some(DenyReason::ExplicitForbid { .. })
            ));
        }

        // 3. 两个 Spoke 继续本地写入，同时 Hub 撤销 alice 角色并停用/删除 bob
        pump_local_role_writes(spoke_a_store.as_ref(), 6).await;
        pump_local_role_writes(spoke_b_store.as_ref(), 6).await;
        hub_store
            .revoke_edge(&alice, &role_fin, &admin, "revoke alice finance")
            .await
            .unwrap();
        let hub_rev2 = hub_store.current_revision().await.unwrap();
        assert!(spoke_a.sync_once_via_mesh().await.unwrap());
        assert_eq!(
            spoke_a_store.authoritative_revision().await.unwrap(),
            hub_rev2
        );
        assert!(!spoke_a_authz.inspect(&alice_t1).await.unwrap().is_allowed());

        // Hub 继续删除 bob（模拟 Spoke B 短暂失联错过 rev2，恢复后从 rev1 重放至 rev3）
        hub_store
            .delete_entity(&bob, &admin, "deactivate bob")
            .await
            .unwrap();
        let hub_rev3 = hub_store.current_revision().await.unwrap();
        assert!(spoke_a.sync_once_via_mesh().await.unwrap());
        let replay_b = hub.export_delta(hub_rev1).await.unwrap();
        assert!(!replay_b.is_full);
        assert_eq!(replay_b.revision, hub_rev3);
        spoke_b.apply_delta(&replay_b).await.unwrap();

        for authz in [&spoke_a_authz, &spoke_b_authz] {
            assert!(!authz.inspect(&alice_t1).await.unwrap().is_allowed());
            assert!(
                !matches!(authz.inspect(&bob_t2).await, Ok(d) if d.is_allowed()),
                "deleted bob must not be allowed"
            );
        }
        assert!(
            spoke_a_store
                .list_edges_by_child(&alice, now_utc_us())
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            spoke_a_store.authoritative_revision().await.unwrap(),
            hub_rev3
        );
        assert_eq!(
            spoke_b_store.authoritative_revision().await.unwrap(),
            hub_rev3
        );

        // 4. 模拟 Spoke A 重启：重开同一 SQLite 文件，权威水位持久化保留且重启同步恢复策略
        drop(spoke_a);
        drop(spoke_a_authz);
        drop(spoke_a_store);

        let reopened_db = Database::connect(&spoke_a_url).await.unwrap();
        let reopened_store = Arc::new(SqlEntityStore::new(reopened_db));
        reopened_store.ensure_schema().await.unwrap();
        assert_eq!(
            reopened_store.authoritative_revision().await.unwrap(),
            hub_rev3
        );
        let reopened_authz =
            Arc::new(CedarAuthorizer::build(&reg, "", reopened_store.clone()).unwrap());
        let reopened_spoke =
            AuthSyncSpoke::new(make_manifest("gw-spoke-a"), reopened_authz.clone());

        let restart_full = hub.export_delta(0).await.unwrap();
        reopened_spoke.apply_delta(&restart_full).await.unwrap();
        assert_eq!(reopened_authz.revision(), hub_rev3);
        assert!(
            !reopened_authz
                .inspect(&alice_t1)
                .await
                .unwrap()
                .is_allowed()
        );
        assert!(
            !matches!(reopened_authz.inspect(&bob_t2).await, Ok(d) if d.is_allowed()),
            "deleted bob must stay denied after restart"
        );

        // 重启后 Hub 新增授权 carol，Spoke A 增量安装生效且仍受租户边界与 forbid 约束
        let carol = EntityUid::new("AdminUser", "carol").unwrap();
        hub_store
            .upsert_entity(
                StoredEntity::new(carol.clone())
                    .with_attr("tenant_id", "t1")
                    .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
                &admin,
                "seed carol",
            )
            .await
            .unwrap();
        hub_store
            .grant_edge(
                StoredEdge::new(carol.clone(), role_fin.clone(), &admin, "grant carol"),
                &admin,
                "grant carol",
            )
            .await
            .unwrap();
        let inc_after_restart = hub.export_delta(hub_rev3).await.unwrap();
        reopened_spoke
            .apply_delta(&inc_after_restart)
            .await
            .unwrap();
        assert!(
            reopened_authz
                .inspect(&make_record_req(&carol, "9", "t1", false))
                .await
                .unwrap()
                .is_allowed()
        );
        assert!(
            !reopened_authz
                .inspect(&make_record_req(&carol, "10", "t2", false))
                .await
                .unwrap()
                .is_allowed()
        );
        assert!(
            !reopened_authz
                .inspect(&make_record_req(&carol, "11", "t1", true))
                .await
                .unwrap()
                .is_allowed()
        );
    }
}
