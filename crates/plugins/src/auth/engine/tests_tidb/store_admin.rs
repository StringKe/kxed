use super::support::with_temp_tidb;
use crate::auth::engine::store_contract::check_concurrent_revisions;
use crate::auth::engine::{
    CedarAuthorizer, EntityStatus, EntityStore, SqlAuthzAuditSink, SqlEntityStore, StoredEdge,
    StoredEntity,
};
use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, RoleTemplateManifest};
use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, AuthzError, EntityUid, SchemaFragment, SchemaRegistry};
use sea_orm::TransactionTrait;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires local TiDB/MySQL instance at 127.0.0.1:4000"]
async fn tidb_sql_entity_store_admin_tx_and_manifest_materialization() {
    with_temp_tidb(|db, _db_name| async move {
        let audit = Arc::new(SqlAuthzAuditSink::new(db.clone()));
        audit.ensure_schema().await.unwrap();
        let store = Arc::new(SqlEntityStore::new(db.clone()).with_sql_audit_sink(audit.clone()));
        store.ensure_schema().await.unwrap();
        // 再次 ensure_schema，验证幂等且 _type_created 索引无冲突
        store.ensure_schema().await.unwrap();

        let actor = Actor::new("Employee", "tidb-admin").unwrap();
        let e1 = EntityUid::new("Employee", "e1").unwrap();
        let e2 = EntityUid::new("Employee", "e2").unwrap();
        let g1 = EntityUid::new("Group", "Ops-Team").unwrap();

        store
            .create_entity_unique(StoredEntity::new(g1.clone()), &actor, "create group")
            .await
            .unwrap();
        // TiDB utf8mb4_bin 下验证大小写不敏感查重
        let dup = store
            .create_entity_unique(
                StoredEntity::new(EntityUid::new("Group", "ops-team").unwrap()),
                &actor,
                "dup case",
            )
            .await
            .unwrap_err();
        assert!(matches!(dup, AuthzError::EntityAlreadyExists(_)));

        store
            .grant_edge(
                StoredEdge::new(e1.clone(), g1.clone(), &actor, "join"),
                &actor,
                "join",
            )
            .await
            .unwrap();
        let edges_map = store
            .list_edges_by_children(&[e1.clone(), e2.clone()], 1)
            .await
            .unwrap();
        assert_eq!(edges_map[&e1].len(), 1);
        assert!(edges_map[&e2].is_empty());

        // 外部事务回滚与提交
        {
            let tx = db.begin().await.unwrap();
            store
                .upsert_entity_on_tx(
                    &tx,
                    StoredEntity::new(e1.clone()).with_attr("active", true),
                    &actor,
                    "tx rollback",
                )
                .await
                .unwrap();
            tx.rollback().await.unwrap();
        }
        assert!(
            store
                .list_entities_by_type("Employee")
                .await
                .unwrap()
                .is_empty()
        );

        {
            let tx = db.begin().await.unwrap();
            store
                .upsert_entity_on_tx(
                    &tx,
                    StoredEntity::new(e1.clone()).with_attr("active", true),
                    &actor,
                    "tx commit",
                )
                .await
                .unwrap();
            assert!(
                store
                    .set_entity_active_on_tx(&tx, &e1, false, &actor, "tx disable")
                    .await
                    .unwrap()
            );
            tx.commit().await.unwrap();
        }
        let created_map = store
            .list_entity_created_at_by_type("Employee")
            .await
            .unwrap();
        assert!(created_map.contains_key("e1"));

        store
            .upsert_entity(
                StoredEntity::new(e2.clone()).with_attr("active", true),
                &actor,
                "e2",
            )
            .await
            .unwrap();
        let (page, total) = store
            .paginate_entity_ids_by_created_at("Employee", false, 1, 0)
            .await
            .unwrap();
        assert_eq!(total, 2);
        assert_eq!(page.len(), 1);

        // AuthSyncHub 自动物化 App / AppRole
        let authorizer =
            Arc::new(CedarAuthorizer::build(&SchemaRegistry::new(), "", store.clone()).unwrap());
        let hub = AuthSyncHub::new(authorizer).with_app_role_materialization();
        hub.register_manifest_persisted(
            AppAuthzManifest {
                app_slug: "gw_tg".to_owned(),
                build_version: "1.2.3".to_owned(),
                schema_fragment: SchemaFragment::new(None),
                action_ids: vec![],
                display_name: Some("TG 营销".to_owned()),
                admin_url: Some("https://tg.example.com/admin".to_owned()),
                role_templates: vec![RoleTemplateManifest {
                    role_key: "operator".to_owned(),
                    display_name: Some("运营".to_owned()),
                    ..Default::default()
                }],
            },
            &actor,
            "tidb manifest",
        )
        .await
        .unwrap();

        let roles = store.list_entities_by_type("AppRole").await.unwrap();
        assert_eq!(roles.len(), 1);
        assert_eq!(roles[0].uid.id(), "gw_tg:operator");
        assert_eq!(
            roles[0].attrs.get("status"),
            Some(&AttrValue::String("active".to_owned()))
        );
        assert_eq!(roles[0].status, EntityStatus::Active);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires local TiDB/MySQL instance at 127.0.0.1:4000"]
async fn tidb_concurrent_writers_never_share_a_revision() {
    with_temp_tidb(|db, _db_name| async move {
        let store = SqlEntityStore::new(db);
        store.ensure_schema().await.unwrap();
        check_concurrent_revisions(Arc::new(store)).await;
    })
    .await;
}

#[tokio::test]
#[ignore = "requires local TiDB/MySQL instance at 127.0.0.1:4000"]
async fn tidb_transaction_with_a_stale_snapshot_gets_a_fresh_revision() {
    with_temp_tidb(|db, _db_name| async move {
        let store = SqlEntityStore::new(db.clone());
        store.ensure_schema().await.unwrap();
        let actor = Actor::system();
        let employee = |id: &str| StoredEntity::new(EntityUid::new("Employee", id).unwrap());

        let tx = db.begin().await.unwrap();
        // 目标不存在，只为在另一笔写入提交前固定本事务的快照。
        let missing = EntityUid::new("Employee", "missing").unwrap();
        assert!(
            !store
                .set_entity_active_on_tx(&tx, &missing, true, &actor, "snapshot")
                .await
                .unwrap()
        );
        store
            .upsert_entity(employee("first"), &actor, "first")
            .await
            .unwrap();
        let first = store.current_revision().await.unwrap();
        store
            .upsert_entity_on_tx(&tx, employee("second"), &actor, "second")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(store.current_revision().await.unwrap(), first + 1);
    })
    .await;
}
