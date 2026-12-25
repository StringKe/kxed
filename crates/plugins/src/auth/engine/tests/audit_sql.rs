#![cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]

use super::support::build_record_registry;
use crate::auth::engine::audit::AuthzAuditSink;
use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{EntityStore, StoredEdge, StoredEntity};
use crate::auth::engine::store_sql::SqlEntityStore;
use kxed_core::audit::{
    AUDIT_KIND_AUTHZ_DECISION, Actor, AuthzChangeKind, AuthzDecisionEvent, AuthzDecisionOutcome,
};
use kxed_core::auth::{AttrValue, AuthContext, Authorizer, AuthzDecision, AuthzRequest, EntityUid};
use sea_orm::Database;
use std::collections::BTreeMap;
use std::sync::Arc;

#[tokio::test]
async fn sql_authz_audit_sink_persists_decisions_and_transactional_changes() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = Arc::new(SqlAuthzAuditSink::new(db.clone()));
    sink.ensure_schema().await.unwrap();

    let store = Arc::new(SqlEntityStore::new(db.clone()).with_sql_audit_sink(sink.clone()));
    store.ensure_schema().await.unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role = EntityUid::new("Role", "super_admin").unwrap();

    store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            &admin,
            "create alice",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role.clone(), &admin, "grant super_admin"),
            &admin,
            "grant super_admin",
        )
        .await
        .unwrap();

    // 同事务落库：无需 flush 即可直接查到 authz_change
    let changes = sink.query_changes(10).await.unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].change_kind, AuthzChangeKind::EntityUpdated);
    assert_eq!(changes[1].change_kind, AuthzChangeKind::EdgeGranted);

    // 验证 authz_decision 落库 kxed_audit_log（Allow + Deny）
    let reg = build_record_registry();
    let policy_src = r#"
        @id("allow-super-admin-view")
        permit(
            principal in Role::"super_admin",
            action == Record::Action::"View",
            resource is Record
        );
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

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

    let allow_req = AuthzRequest::new(alice.clone(), "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs.clone());
    assert!(authorizer.inspect(&allow_req).await.unwrap().is_allowed());

    let deny_req = AuthzRequest::new(alice, "Record::Action::\"Delete\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs);
    assert!(!authorizer.inspect(&deny_req).await.unwrap().is_allowed());

    sink.flush().await.unwrap();
    let decisions = sink.query_decisions(10).await.unwrap();
    assert_eq!(decisions.len(), 2);
    assert_eq!(decisions[0].outcome, AuthzDecisionOutcome::Allow);
    assert_eq!(decisions[1].outcome, AuthzDecisionOutcome::Deny);
}

#[tokio::test]
async fn revoked_edge_audit_names_the_parent_that_was_removed() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = Arc::new(SqlAuthzAuditSink::new(db.clone()));
    sink.ensure_schema().await.unwrap();
    let store = SqlEntityStore::new(db).with_sql_audit_sink(sink.clone());
    store.ensure_schema().await.unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role = EntityUid::new("Role", "editor").unwrap();
    let edge = StoredEdge::new(alice.clone(), role.clone(), &admin, "grant");
    store.grant_edge(edge, &admin, "grant").await.unwrap();
    store
        .revoke_edge(&alice, &role, &admin, "revoke")
        .await
        .unwrap();

    let changes = sink.query_changes(10).await.unwrap();
    assert_eq!(changes[1].change_kind, AuthzChangeKind::EdgeRevoked);
    let before = changes[1].before.as_ref().unwrap();
    assert_eq!(before["parent"], serde_json::to_value(&role).unwrap());
    assert_eq!(before["child"], serde_json::to_value(&alice).unwrap());
}

#[tokio::test]
async fn sql_authz_audit_sink_bounded_queue_drops_when_full_and_shutdown_flushes() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = SqlAuthzAuditSink::with_capacity(db, 1);
    sink.ensure_schema().await.unwrap();

    let total = 32usize;
    for idx in 0..total {
        let req = AuthzRequest::new(
            EntityUid::new("User", format!("u{idx}")).unwrap(),
            "Doc::Action::\"Read\"",
        );
        let event =
            AuthzDecisionEvent::from_request_and_decision(&req, &AuthzDecision::allow(vec![], 0));
        sink.record_decision(event);
    }

    sink.shutdown().await.unwrap();
    let persisted = sink.query_decisions(64).await.unwrap().len();
    let dropped = sink.dropped_events_total() as usize;
    assert_eq!(persisted + dropped, total);
    assert!(
        dropped > 0,
        "expected bounded queue capacity=1 to drop overflow events"
    );
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sql_authz_audit_sink_query_by_kind_returns_latest_limit_rows() {
    use kxed_core::audit::AUDIT_KIND_AUTHZ_CHANGE;

    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let sink = Arc::new(SqlAuthzAuditSink::new(db.clone()));
    sink.ensure_schema().await.unwrap();
    let store = Arc::new(SqlEntityStore::new(db.clone()).with_sql_audit_sink(sink.clone()));
    store.ensure_schema().await.unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    for i in 1..=5 {
        let uid = EntityUid::new("AdminUser", format!("user-{i}")).unwrap();
        store
            .upsert_entity(
                StoredEntity::new(uid)
                    .with_attr("tenant_id", "t1")
                    .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
                &admin,
                &format!("create user-{i}"),
            )
            .await
            .unwrap();
    }

    let latest_change_rows = sink
        .query_by_kind(AUDIT_KIND_AUTHZ_CHANGE, 3)
        .await
        .unwrap();
    assert_eq!(latest_change_rows.len(), 3);
    assert!(latest_change_rows[0].id < latest_change_rows[1].id);
    assert!(latest_change_rows[1].id < latest_change_rows[2].id);

    let latest_changes = sink.query_changes(3).await.unwrap();
    let change_reasons: Vec<&str> = latest_changes.iter().map(|c| c.reason.as_str()).collect();
    assert_eq!(
        change_reasons,
        vec!["create user-3", "create user-4", "create user-5"]
    );

    let reg = build_record_registry();
    let policy_src = r#"
        @id("allow-view")
        permit(
            principal is AdminUser,
            action == Record::Action::"View",
            resource is Record
        );
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

    for i in 1..=5 {
        let mut rec_attrs = BTreeMap::new();
        rec_attrs.insert("id".to_owned(), AttrValue::Int(i));
        rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
        rec_attrs.insert(
            "owner_id".to_owned(),
            AttrValue::String("user-1".to_owned()),
        );
        rec_attrs.insert(
            "visibility".to_owned(),
            AttrValue::String("public".to_owned()),
        );
        rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
        rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
        let req = AuthzRequest::new(
            EntityUid::new("AdminUser", format!("user-{i}")).unwrap(),
            "Record::Action::\"View\"",
        )
        .with_resource(EntityUid::new("Record", i.to_string()).unwrap(), rec_attrs);
        assert!(authorizer.inspect(&req).await.unwrap().is_allowed());
    }
    sink.flush().await.unwrap();

    let latest_decision_rows = sink
        .query_by_kind(AUDIT_KIND_AUTHZ_DECISION, 3)
        .await
        .unwrap();
    assert_eq!(latest_decision_rows.len(), 3);
    assert!(latest_decision_rows[0].id < latest_decision_rows[1].id);
    assert!(latest_decision_rows[1].id < latest_decision_rows[2].id);

    let latest_decisions = sink.query_decisions(3).await.unwrap();
    let principals: Vec<&str> = latest_decisions.iter().map(|d| d.principal.id()).collect();
    assert_eq!(principals, vec!["user-3", "user-4", "user-5"]);
}

#[tokio::test]
async fn sql_authz_audit_sink_persists_context_metadata_via_app() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = Arc::new(SqlAuthzAuditSink::new(db.clone()));
    sink.ensure_schema().await.unwrap();

    let store = Arc::new(SqlEntityStore::new(db.clone()).with_sql_audit_sink(sink.clone()));
    store.ensure_schema().await.unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let role = EntityUid::new("Role", "super_admin").unwrap();
    store
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            &admin,
            "create alice",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(alice.clone(), role, &admin, "grant super_admin"),
            &admin,
            "grant super_admin",
        )
        .await
        .unwrap();

    let reg = build_record_registry();
    let policy_src = r#"
        @id("allow-super-admin-view-metadata")
        permit(
            principal in Role::"super_admin",
            action == Record::Action::"View",
            resource is Record
        );
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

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

    let ctx = AuthContext::new()
        .with_tenant("t1")
        .with_auth_scheme("mesh_delegated")
        .with_credential_id("pat_9981")
        .with_metadata("via_app", "gw-tg");
    let req = AuthzRequest::new(alice, "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), rec_attrs)
        .with_context(ctx);
    assert!(authorizer.inspect(&req).await.unwrap().is_allowed());

    sink.flush().await.unwrap();

    let decisions = sink.query_decisions(10).await.unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].outcome, AuthzDecisionOutcome::Allow);
    assert_eq!(decisions[0].auth_scheme.as_deref(), Some("mesh_delegated"));
    assert_eq!(decisions[0].credential_id.as_deref(), Some("pat_9981"));
    assert_eq!(
        decisions[0].metadata.get("via_app"),
        Some(&AttrValue::String("gw-tg".to_owned()))
    );

    let rows = sink
        .query_by_kind(AUDIT_KIND_AUTHZ_DECISION, 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let raw: serde_json::Value = serde_json::from_str(&rows[0].changes_json).unwrap();
    assert_eq!(raw["metadata"]["via_app"], serde_json::json!("gw-tg"));
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn audit_limits_select_the_suffix_of_each_interleaved_kind() {
    use crate::proptest_support::Rng;
    use crate::seaorm::audit::history::{AuditLogStore, LogLine, SqlAuditLogStore};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let sink = SqlAuthzAuditSink::new(db.clone());
    sink.ensure_schema().await.unwrap();
    let log = SqlAuditLogStore::with_default_tables(db);
    let kinds = ["authz_change", "authz_decision", "auth"];
    let actor = Actor::new("AdminUser", "root").unwrap();
    let mut rng = Rng::new(0x45bf_692a);
    let mut events = Vec::new();
    for index in 0..64 {
        let kind = *rng.choose(&kinds);
        let id = index.to_string();
        log.write(LogLine {
            kind,
            subject: "record",
            subject_id: &id,
            tenant_id: "",
            action: "view",
            changes: serde_json::json!({}),
            actor: &actor,
        })
        .await
        .unwrap();
        events.push((kind, id));
    }
    for kind in kinds {
        let matching = events
            .iter()
            .filter(|(k, _)| *k == kind)
            .map(|(_, id)| id.as_str())
            .collect::<Vec<_>>();
        for limit in 0..=matching.len() + 1 {
            let found = sink.query_by_kind(kind, limit as u64).await.unwrap();
            let ids = found
                .iter()
                .map(|row| row.subject_id.as_str())
                .collect::<Vec<_>>();
            assert_eq!(
                ids,
                matching[matching.len().saturating_sub(limit)..],
                "{kind}: {limit}"
            );
        }
    }
}
