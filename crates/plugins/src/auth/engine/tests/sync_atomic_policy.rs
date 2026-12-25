#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    feature = "auth-sync"
))]
mod p1_03_atomic_policy {
    use super::super::support::build_record_registry;
    use crate::auth::engine::authorizer::CedarAuthorizer;
    use crate::auth::engine::store::{
        EntityStore, MemoryEntityStore, StoredEdge, StoredEntity, StoredPolicy, now_utc_us,
    };
    use crate::auth::engine::store_sql::SqlEntityStore;
    use crate::auth::sync::{AppAuthzManifest, AuthSyncSpoke, AuthzDeltaSnapshot};
    use kxed_core::audit::Actor;
    use kxed_core::auth::{AttrValue, Authorizer, AuthzError, AuthzRequest, EntityUid};
    use sea_orm::Database;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    fn make_req(principal: &EntityUid) -> AuthzRequest {
        let mut attrs = BTreeMap::new();
        attrs.insert("id".to_owned(), AttrValue::Int(1));
        attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
        attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
        attrs.insert(
            "visibility".to_owned(),
            AttrValue::String("public".to_owned()),
        );
        attrs.insert("amount".to_owned(), AttrValue::Int(10));
        attrs.insert("locked".to_owned(), AttrValue::Bool(false));
        AuthzRequest::new(principal.clone(), "Record::Action::\"View\"")
            .with_resource(EntityUid::new("Record", "1").unwrap(), attrs)
    }

    fn make_manifest() -> AppAuthzManifest {
        AppAuthzManifest {
            app_slug: "gw-spoke".to_owned(),
            build_version: "1.0.0".to_owned(),
            schema_fragment: kxed_core::auth::SchemaFragment::new(None),
            action_ids: vec!["Record::View".to_owned()],
            display_name: None,
            admin_url: None,
            role_templates: Vec::new(),
        }
    }

    async fn verify_compile_failure_keeps_old_snapshot_and_retry_recovers(
        store: Arc<dyn EntityStore>,
    ) {
        let reg = build_record_registry();
        let authz = Arc::new(CedarAuthorizer::build(&reg, "", store.clone()).unwrap());
        let spoke = AuthSyncSpoke::new(make_manifest(), authz.clone());

        let admin = Actor::new("AdminUser", "root").unwrap();
        let alice = EntityUid::new("AdminUser", "alice").unwrap();
        let bob = EntityUid::new("AdminUser", "bob").unwrap();
        let role_v1 = EntityUid::new("Role", "v1").unwrap();
        let role_v2 = EntityUid::new("Role", "v2").unwrap();

        let snap_v1 = AuthzDeltaSnapshot {
            authority_id: None,
            revision: 1,
            is_full: true,
            entities: vec![
                StoredEntity::new(alice.clone())
                    .with_attr("tenant_id", "t1")
                    .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            ],
            edges: vec![StoredEdge::new(
                alice.clone(),
                role_v1.clone(),
                &admin,
                "seed v1",
            )],
            policies: vec![StoredPolicy {
                id: "p-v1".to_owned(),
                source: r#"
                    @id("p-v1")
                    permit(
                        principal in Role::"v1",
                        action == Record::Action::"View",
                        resource is Record
                    );
                "#
                .to_owned(),
                revision: 1,
                enabled: true,
            }],
            deleted_entities: Vec::new(),
            deleted_edges: Vec::new(),
            ..Default::default()
        };
        spoke.apply_delta(&snap_v1).await.unwrap();
        assert_eq!(authz.revision(), 1);
        assert_eq!(store.authoritative_revision().await.unwrap(), 1);
        assert!(authz.inspect(&make_req(&alice)).await.unwrap().is_allowed());
        assert_eq!(
            store
                .list_entities_by_type("AdminUser")
                .await
                .unwrap()
                .len(),
            1
        );

        // rev 2 携带实体/边改动 + 无法通过 Strict 校验的非法策略，必须先失败且绝不半写入 EntityStore
        let bad_snap = AuthzDeltaSnapshot {
            authority_id: None,
            revision: 2,
            is_full: false,
            entities: vec![
                StoredEntity::new(bob.clone())
                    .with_attr("tenant_id", "t1")
                    .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            ],
            edges: vec![StoredEdge::new(
                bob.clone(),
                role_v2.clone(),
                &admin,
                "seed bob v2",
            )],
            policies: vec![StoredPolicy {
                id: "p-broken".to_owned(),
                source: r#"
                    @id("p-broken")
                    permit(
                        principal in Role::"v2",
                        action == Record::Action::"View",
                        resource is Record
                    ) when {
                        principal.nonexistent_schema_field == "boom"
                    };
                "#
                .to_owned(),
                revision: 2,
                enabled: true,
            }],
            deleted_entities: Vec::new(),
            deleted_edges: vec![(alice.clone(), role_v1.clone())],
            ..Default::default()
        };
        let err = spoke
            .apply_delta(&bad_snap)
            .await
            .expect_err("invalid Cedar policy must fail before mutating store");
        assert!(matches!(err, AuthzError::Schema(_)), "{err:?}");

        // 完整旧版快照保持不变：水位仍为 1、alice 边未删、bob 未写入、裁决仍按 v1 放行
        assert_eq!(authz.revision(), 1);
        assert_eq!(store.authoritative_revision().await.unwrap(), 1);
        assert_eq!(
            store
                .list_edges_by_child(&alice, now_utc_us())
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            store
                .list_edges_by_child(&bob, now_utc_us())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(authz.inspect(&make_req(&alice)).await.unwrap().is_allowed());
        assert_eq!(
            store
                .list_entities_by_type("AdminUser")
                .await
                .unwrap()
                .len(),
            1
        );

        // 恢复重试：Hub 修复策略发布 rev 3，Spoke 成功原子切换到完整新版
        let fixed_snap = AuthzDeltaSnapshot {
            authority_id: None,
            revision: 3,
            is_full: false,
            entities: vec![
                StoredEntity::new(bob.clone())
                    .with_attr("tenant_id", "t1")
                    .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            ],
            edges: vec![StoredEdge::new(
                bob.clone(),
                role_v2.clone(),
                &admin,
                "seed bob v3",
            )],
            policies: vec![StoredPolicy {
                id: "p-v3".to_owned(),
                source: r#"
                    @id("p-v3")
                    permit(
                        principal in Role::"v2",
                        action == Record::Action::"View",
                        resource is Record
                    );
                "#
                .to_owned(),
                revision: 3,
                enabled: true,
            }],
            deleted_entities: Vec::new(),
            deleted_edges: vec![(alice.clone(), role_v1.clone())],
            ..Default::default()
        };
        spoke.apply_delta(&fixed_snap).await.unwrap();
        assert_eq!(authz.revision(), 3);
        assert_eq!(store.authoritative_revision().await.unwrap(), 3);
        assert!(!authz.inspect(&make_req(&alice)).await.unwrap().is_allowed());
        assert!(authz.inspect(&make_req(&bob)).await.unwrap().is_allowed());
    }

    #[tokio::test]
    async fn policy_compile_failure_preserves_old_snapshot_on_sql_and_memory() {
        let mem_store: Arc<dyn EntityStore> = Arc::new(MemoryEntityStore::new());
        verify_compile_failure_keeps_old_snapshot_and_retry_recovers(mem_store).await;

        let db = Database::connect("sqlite::memory:").await.unwrap();
        let sql_store = Arc::new(SqlEntityStore::new(db));
        sql_store.ensure_schema().await.unwrap();
        verify_compile_failure_keeps_old_snapshot_and_retry_recovers(sql_store).await;
    }

    #[tokio::test]
    async fn concurrent_reads_never_observe_torn_entity_and_policy_versions() {
        let reg = build_record_registry();
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let store = Arc::new(SqlEntityStore::new(db));
        store.ensure_schema().await.unwrap();
        let authz = Arc::new(CedarAuthorizer::build(&reg, "", store.clone()).unwrap());
        let spoke = Arc::new(AuthSyncSpoke::new(make_manifest(), authz.clone()));

        let admin = Actor::new("AdminUser", "root").unwrap();
        let alice = EntityUid::new("AdminUser", "alice").unwrap();
        let role_for = |v: u64| EntityUid::new("Role", format!("gen-{v}")).unwrap();
        let make_snap = |v: u64| AuthzDeltaSnapshot {
            authority_id: None,
            revision: v,
            is_full: true,
            entities: vec![
                StoredEntity::new(alice.clone())
                    .with_attr("tenant_id", "t1")
                    .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            ],
            edges: vec![StoredEdge::new(
                alice.clone(),
                role_for(v),
                &admin,
                format!("gen {v}"),
            )],
            policies: vec![StoredPolicy {
                id: format!("p-gen-{v}"),
                source: format!(
                    r#"
                    @id("p-gen-{v}")
                    permit(
                        principal in Role::"gen-{v}",
                        action == Record::Action::"View",
                        resource is Record
                    );
                    "#
                ),
                revision: v,
                enabled: true,
            }],
            deleted_entities: Vec::new(),
            deleted_edges: Vec::new(),
            ..Default::default()
        };

        spoke.apply_delta(&make_snap(1)).await.unwrap();

        let req = make_req(&alice);
        let reader_authz = authz.clone();
        let reader_task = tokio::spawn(async move {
            for _ in 0..80 {
                let dec = reader_authz.inspect(&req).await.unwrap();
                assert!(
                    dec.is_allowed(),
                    "torn read detected: entity and policy versions diverged ({dec:?})"
                );
                tokio::task::yield_now().await;
            }
        });

        for v in 2..=12 {
            spoke.apply_delta(&make_snap(v)).await.unwrap();
            tokio::task::yield_now().await;
        }
        reader_task.await.unwrap();
        assert_eq!(authz.revision(), 12);
        assert_eq!(store.authoritative_revision().await.unwrap(), 12);
    }
}
