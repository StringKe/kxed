use super::support::build_record_registry;
use crate::auth::engine::audit::MemoryAuthzAuditSink;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::builtin_policies::{
    AUTH_ACTION_CHANGE_PASSWORD, BUILTIN_FORBID_IMPERSONATOR_SENSITIVE_ID,
    BUILTIN_FORBID_RESTRICTED_TOKEN_ID,
};
use crate::auth::engine::store::{MemoryEntityStore, StoredEntity};
use kxed_core::audit::AuthzDecisionOutcome;
use kxed_core::auth::{
    AttrValue, AuthContext, Authorizer, AuthzError, AuthzRequest, DenyReason, EntityUid,
    PrincipalUid, RecentAuth,
};
use std::collections::BTreeMap;
use std::sync::Arc;

#[test]
fn startup_strict_schema_validation_rejects_unknown_attr_and_duplicate_id() {
    let reg = build_record_registry();

    // 1. 未知属性名 -> 启动期 Strict 校验失败
    let bad_attr_policy = r#"
        @id("bad-unknown-attr")
        permit(principal is AdminUser, action == Record::Action::"View", resource is Record)
        when { resource.non_existent_field == "x" };
    "#;
    let err = CedarAuthorizer::in_memory(&reg, bad_attr_policy)
        .err()
        .expect("unknown attribute must fail strict validation");
    assert!(
        matches!(err, AuthzError::Schema(_)),
        "expected AuthzError::Schema, got {err:?}"
    );

    // 2. 类型不匹配 -> 启动期 Strict 校验失败
    let bad_type_policy = r#"
        @id("bad-type-mismatch")
        permit(principal is AdminUser, action == Record::Action::"View", resource is Record)
        when { resource.amount == "not_a_number" };
    "#;
    let err = CedarAuthorizer::in_memory(&reg, bad_type_policy)
        .err()
        .expect("type mismatch must fail strict validation");
    assert!(matches!(err, AuthzError::Schema(_)));

    // 3. 重复 @id -> 启动期拒绝
    let dup_id_policy = r#"
        @id("dup-policy")
        permit(principal is AdminUser, action == Record::Action::"View", resource is Record);
        @id("dup-policy")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record);
    "#;
    let err = CedarAuthorizer::in_memory(&reg, dup_id_policy)
        .err()
        .expect("duplicate @id must be rejected");
    assert!(err.to_string().contains("duplicate Cedar policy @id"));
}

#[tokio::test]
async fn errored_forbid_policy_triggers_fail_closed_and_audits_evaluation_error() {
    let reg = build_record_registry();
    let store = Arc::new(MemoryEntityStore::new());
    let sink = Arc::new(MemoryAuthzAuditSink::new());

    let user_uid = PrincipalUid::new("AdminUser", "u1").unwrap();
    store.insert_entity_sync(
        StoredEntity::new(user_uid.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", vec!["public"]),
    );

    // permit 放行，但 forbid 在对大数相加时触发整数溢出求值错误；
    // Cedar 原始语义会跳过出错的 forbid 并返回 Allow，引擎必须强制改写为 Deny (fail-closed)！
    let policy_src = r#"
        @id("allow-view-all")
        permit(principal is AdminUser, action == Record::Action::"View", resource is Record);

        @id("forbid-overflow-error")
        forbid(principal is AdminUser, action == Record::Action::"View", resource is Record)
        when { resource.amount + 1 > 0 };
    "#;

    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

    let mut attrs = BTreeMap::new();
    attrs.insert("id".to_owned(), AttrValue::Int(1));
    attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    attrs.insert("owner_id".to_owned(), AttrValue::String("u1".to_owned()));
    attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    attrs.insert("amount".to_owned(), AttrValue::Int(i64::MAX));
    attrs.insert("locked".to_owned(), AttrValue::Bool(false));

    let req = AuthzRequest::new(user_uid, "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "1").unwrap(), attrs);

    let decision = authorizer.inspect(&req).await.unwrap();
    assert!(
        !decision.is_allowed(),
        "must fail-closed on forbid eval error"
    );
    assert!(!decision.errors.is_empty());
    assert!(matches!(
        decision.deny_reason,
        Some(DenyReason::EvaluationError { .. })
    ));
    assert_eq!(decision.reason_code(), "auth.eval_error");

    // 审计必须 100% 记录 EvaluationError
    let events = sink.decisions();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].outcome, AuthzDecisionOutcome::EvaluationError);
    assert!(!events[0].errors.is_empty());
}

#[tokio::test]
async fn pat_recent_auth_impersonator_and_delegation_guardrails() {
    let reg = build_record_registry();
    let store = Arc::new(MemoryEntityStore::new());
    let sink = Arc::new(MemoryAuthzAuditSink::new());

    let admin_uid = PrincipalUid::new("AdminUser", "admin1").unwrap();
    let service_uid = PrincipalUid::new("Service", "billing").unwrap();
    let role_writer = EntityUid::new("Role", "internal_writer").unwrap();
    let role_admin = EntityUid::new("Role", "super_admin").unwrap();

    store.insert_entity_sync(StoredEntity::new(role_writer.clone()));
    store.insert_entity_sync(StoredEntity::new(role_admin.clone()));
    store.insert_entity_sync(
        StoredEntity::new(admin_uid.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", vec!["public", "internal"])
            .with_parent(role_admin),
    );
    store.insert_entity_sync(StoredEntity::new(service_uid.clone()).with_parent(role_writer));

    let policy_src = r#"
        @id("admin-view-and-delete-with-recent-auth")
        permit(
            principal in Role::"super_admin",
            action == Record::Action::"View",
            resource is Record
        );

        @id("admin-delete-requires-recent-auth")
        permit(
            principal in Role::"super_admin",
            action == Record::Action::"Delete",
            resource is Record
        ) when {
            context has recent_auth &&
            context.recent_auth.verified &&
            context.recent_auth.age_secs <= 300
        };

        @id("admin-change-password")
        permit(
            principal in Role::"super_admin",
            action == Auth::Action::"ChangePassword",
            resource
        );

        @id("service-delegated-delete")
        permit(
            principal in Role::"internal_writer",
            action == Record::Action::"Delete",
            resource is Record
        ) when {
            context has on_behalf_of &&
            context.on_behalf_of == AdminUser::"admin1" &&
            context.on_behalf_of in Role::"super_admin"
        };
    "#;

    let authorizer = CedarAuthorizer::build(&reg, policy_src, store)
        .unwrap()
        .with_audit_sink(sink.clone());

    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert(
        "owner_id".to_owned(),
        AttrValue::String("admin1".to_owned()),
    );
    rec_attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(100));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let rec_uid = EntityUid::new("Record", "10").unwrap();

    // 1. PAT 仅含 View 能力：View 放行，Delete 命中内置 forbid-restricted-token
    let pat_ctx = AuthContext::new()
        .with_restricted_token(["Record::Action::\"View\""])
        .with_recent_auth(RecentAuth::verified(10, "totp"));

    let view_req = AuthzRequest::new(admin_uid.clone(), "Record::Action::\"View\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(pat_ctx.clone());
    let d_view = authorizer.inspect(&view_req).await.unwrap();
    assert!(d_view.is_allowed());
    assert_eq!(
        d_view.matched_policies,
        vec!["admin-view-and-delete-with-recent-auth"]
    );

    let del_pat_req = AuthzRequest::new(admin_uid.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(pat_ctx);
    let d_del_pat = authorizer.inspect(&del_pat_req).await.unwrap();
    assert!(!d_del_pat.is_allowed());
    assert_eq!(
        d_del_pat.deny_reason,
        Some(DenyReason::RestrictedTokenOutOfScope)
    );
    assert!(
        d_del_pat
            .matched_policies
            .contains(&BUILTIN_FORBID_RESTRICTED_TOKEN_ID.to_owned())
    );

    // 2. recent_auth 过期（400s > 300s）拒绝，新鲜（60s <= 300s）放行
    let stale_req = AuthzRequest::new(admin_uid.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(AuthContext::new().with_recent_auth(RecentAuth::verified(400, "password")));
    assert!(!authorizer.inspect(&stale_req).await.unwrap().is_allowed());

    let fresh_req = AuthzRequest::new(admin_uid.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(AuthContext::new().with_recent_auth(RecentAuth::verified(60, "password")));
    assert!(authorizer.inspect(&fresh_req).await.unwrap().is_allowed());

    // 3. 模拟会话（impersonator）执行 ChangePassword 被内置护栏拦截
    let imp_ctx =
        AuthContext::new().with_impersonator(PrincipalUid::new("AdminUser", "root").unwrap());
    let chg_pwd_req =
        AuthzRequest::new(admin_uid.clone(), AUTH_ACTION_CHANGE_PASSWORD).with_context(imp_ctx);
    let d_imp = authorizer.inspect(&chg_pwd_req).await.unwrap();
    assert!(!d_imp.is_allowed());
    assert_eq!(d_imp.deny_reason, Some(DenyReason::ImpersonatorRestricted));
    assert!(
        d_imp
            .matched_policies
            .contains(&BUILTIN_FORBID_IMPERSONATOR_SENSITIVE_ID.to_owned())
    );

    // 4. 服务间委托调用（on_behalf_of）
    let del_svc_req = AuthzRequest::new(service_uid, "Record::Action::\"Delete\"")
        .with_resource(rec_uid, rec_attrs)
        .with_context(AuthContext::new().with_on_behalf_of(admin_uid.clone()));
    let d_svc = authorizer.inspect(&del_svc_req).await.unwrap();
    assert!(d_svc.is_allowed());

    // 5. 验证全量决策审计（6 次判定全部记录，包含双主体信息）
    let events = sink.decisions();
    assert_eq!(events.len(), 6);
    assert_eq!(
        events[4].impersonator,
        Some(PrincipalUid::new("AdminUser", "root").unwrap())
    );
    assert_eq!(events[5].on_behalf_of, Some(admin_uid));
}
