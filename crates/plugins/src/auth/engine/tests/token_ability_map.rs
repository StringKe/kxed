use super::support::{build_record_registry, record_column_mappings};
use crate::auth::engine::ability_map::TokenAbilityMap;
use crate::auth::engine::audit::MemoryAuthzAuditSink;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::builtin_policies::BUILTIN_FORBID_RESTRICTED_TOKEN_ID;
use crate::auth::engine::store::{MemoryEntityStore, StoredEntity};
use kxed_core::auth::{
    AttrValue, AuthContext, Authorizer, AuthzRequest, EntityUid, FilterPlan, FilterRequest,
    PrincipalUid,
};
use std::collections::BTreeMap;
use std::sync::Arc;

fn record_attrs(id: i64, owner: &str) -> BTreeMap<String, AttrValue> {
    let mut attrs = BTreeMap::new();
    attrs.insert("id".to_owned(), AttrValue::Int(id));
    attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    attrs.insert("owner_id".to_owned(), AttrValue::String(owner.to_owned()));
    attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    attrs.insert("amount".to_owned(), AttrValue::Int(100));
    attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    attrs
}

#[tokio::test]
async fn token_ability_map_fail_closed_default_and_maps_inspect_and_plan_filter() {
    let reg = build_record_registry();
    let store = Arc::new(MemoryEntityStore::new());
    let sink = Arc::new(MemoryAuthzAuditSink::new());
    let user_uid = PrincipalUid::new("AdminUser", "u1").unwrap();
    store.insert_entity_sync(
        StoredEntity::new(user_uid.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", vec!["public"]),
    );

    let policy = r#"
        @id("allow-view-and-update")
        permit(
            principal is AdminUser,
            action in [Record::Action::"View", Record::Action::"Update"],
            resource is Record
        ) when { resource.tenant_id == principal.tenant_id };
    "#;

    let authz = CedarAuthorizer::build(&reg, policy, store)
        .unwrap()
        .with_audit_sink(sink.clone());

    let ctx_coarse = AuthContext::new().with_restricted_token(["tg:overview.read"]);
    let view_req = AuthzRequest::new(user_uid.clone(), r#"Record::Action::"View""#)
        .with_resource(
            EntityUid::new("Record", "r1").unwrap(),
            record_attrs(1, "u1"),
        )
        .with_context(ctx_coarse.clone());
    let filter_req = FilterRequest::new(
        user_uid.clone(),
        r#"Record::Action::"View""#,
        "Record",
        record_column_mappings(),
        ctx_coarse.clone(),
    );

    // 1. 默认空映射 fail-closed：inspect 与 plan_filter 均拒绝未映射粗粒度能力
    let denied = authz.inspect(&view_req).await.unwrap();
    assert!(!denied.allowed);
    assert!(
        denied
            .matched_policies
            .iter()
            .any(|id| id == BUILTIN_FORBID_RESTRICTED_TOKEN_ID)
    );
    let plan_denied = authz.plan_filter(&filter_req).await.unwrap();
    assert!(matches!(plan_denied, FilterPlan::DenyAll));

    // 2. 配置粗粒度能力 -> Cedar action 映射后，inspect 与 plan_filter 同口径放行 View，仍拒绝未映射的 Update
    authz.set_token_ability_map(
        TokenAbilityMap::new().grant_one("tg:overview.read", r#"Record::Action::"View""#),
    );
    let allowed = authz.inspect(&view_req).await.unwrap();
    assert!(allowed.allowed, "mapped coarse ability must allow View");
    let plan_allowed = authz.plan_filter(&filter_req).await.unwrap();
    assert!(!matches!(plan_allowed, FilterPlan::DenyAll));

    let update_req = AuthzRequest::new(user_uid.clone(), r#"Record::Action::"Update""#)
        .with_resource(
            EntityUid::new("Record", "r1").unwrap(),
            record_attrs(1, "u1"),
        )
        .with_context(ctx_coarse);
    let update_denied = authz.inspect(&update_req).await.unwrap();
    assert!(!update_denied.allowed);
    assert!(
        update_denied
            .matched_policies
            .iter()
            .any(|id| id == BUILTIN_FORBID_RESTRICTED_TOKEN_ID)
    );
}

#[tokio::test]
async fn token_ability_map_wildcard_still_enforces_principal_policy_and_active_status() {
    let reg = build_record_registry();
    let store = Arc::new(MemoryEntityStore::new());
    let alice = PrincipalUid::new("AdminUser", "alice").unwrap();
    let bob = PrincipalUid::new("AdminUser", "bob").unwrap();
    store.insert_entity_sync(
        StoredEntity::new(alice.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", vec!["public"]),
    );
    store.insert_entity_sync(
        StoredEntity::new(bob.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", vec!["public"]),
    );

    let policy = r#"
        @id("allow-view-only")
        permit(principal is AdminUser, action == Record::Action::"View", resource is Record);

        @id("forbid-suspended-bob")
        forbid(principal == AdminUser::"bob", action, resource);
    "#;

    let ctx_star = AuthContext::new().with_restricted_token(["*"]);
    let view_alice = AuthzRequest::new(alice.clone(), r#"Record::Action::"View""#)
        .with_resource(
            EntityUid::new("Record", "r1").unwrap(),
            record_attrs(1, "alice"),
        )
        .with_context(ctx_star.clone());

    // 默认禁止通配符 "*"
    let strict_authz = CedarAuthorizer::build(&reg, policy, store.clone()).unwrap();
    assert!(!strict_authz.inspect(&view_alice).await.unwrap().allowed);

    // 显式开启通配符后：仅放行 token 能力护栏，仍强制校验主策略与停用状态
    let wild_authz = CedarAuthorizer::build(&reg, policy, store)
        .unwrap()
        .with_token_ability_map(TokenAbilityMap::new().with_wildcard(true));
    assert!(wild_authz.inspect(&view_alice).await.unwrap().allowed);

    let update_alice = AuthzRequest::new(alice, r#"Record::Action::"Update""#)
        .with_resource(
            EntityUid::new("Record", "r1").unwrap(),
            record_attrs(1, "alice"),
        )
        .with_context(ctx_star.clone());
    assert!(
        !wild_authz.inspect(&update_alice).await.unwrap().allowed,
        "wildcard ability must never bypass missing permit policy"
    );

    let view_bob = AuthzRequest::new(bob, r#"Record::Action::"View""#)
        .with_resource(
            EntityUid::new("Record", "r1").unwrap(),
            record_attrs(1, "bob"),
        )
        .with_context(ctx_star);
    let bob_decision = wild_authz.inspect(&view_bob).await.unwrap();
    assert!(
        !bob_decision.allowed,
        "wildcard ability must never bypass principal-level forbid policy"
    );
    assert!(
        bob_decision
            .matched_policies
            .iter()
            .any(|id| id == "forbid-suspended-bob")
    );
}
