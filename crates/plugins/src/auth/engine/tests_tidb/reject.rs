use super::dataset::{build_parity_registry, parity_column_mappings, parity_dataset};
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{MemoryEntityStore, StoredEntity};
use kxed_core::auth::{
    AuthContext, Authorizer, AuthzError, AuthzRequest, EntityUid, FilterRequest, PrincipalUid,
};
use std::sync::Arc;

#[tokio::test]
#[ignore = "需要本机 TiDB/MySQL（默认 mysql://root@127.0.0.1:4000，可通过 KXED_TEST_TIDB_URL 覆盖）"]
async fn tidb_untranslatable_residuals_and_errored_forbid_fail_closed() {
    let reg = build_parity_registry();
    let mappings = parity_column_mappings();
    let alice = PrincipalUid::new("AdminUser", "alice").unwrap();

    let make_store = || {
        let store = Arc::new(MemoryEntityStore::new());
        store.insert_entity_sync(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_scopes", vec!["public"])
                .with_attr("allowed_regions", vec!["us"]),
        );
        store
    };

    // 1. LIKE 表达式拒译
    let like_policy = r#"
        @id("reject-like")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record)
        when { resource.scope like "pub*" };
    "#;
    let authz_like = CedarAuthorizer::build(&reg, like_policy, make_store()).unwrap();
    let req = FilterRequest::new(
        alice.clone(),
        "Record::Action::\"List\"",
        "Record",
        mappings.clone(),
        AuthContext::new(),
    );
    let err = authz_like
        .plan_filter(&req)
        .await
        .expect_err("LIKE 必须拒译");
    assert!(matches!(err, AuthzError::FilterTranslation(_)));
    println!("[tidb-reject] LIKE rejected: {err}");

    // 2. 未映射属性拒译
    let unmapped_policy = r#"
        @id("reject-unmapped")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record)
        when { resource has unmapped_note && resource.unmapped_note == "secret" };
    "#;
    let authz_unmapped = CedarAuthorizer::build(&reg, unmapped_policy, make_store()).unwrap();
    let err = authz_unmapped
        .plan_filter(&req)
        .await
        .expect_err("未映射属性必须拒译");
    assert!(matches!(err, AuthzError::FilterTranslation(_)));
    println!("[tidb-reject] unmapped attr rejected: {err}");

    // 3. 算术残差拒译
    let arith_policy = r#"
        @id("reject-arithmetic")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record)
        when { resource.amount + 1 > 100 };
    "#;
    let authz_arith = CedarAuthorizer::build(&reg, arith_policy, make_store()).unwrap();
    let err = authz_arith
        .plan_filter(&req)
        .await
        .expect_err("算术残差必须拒译");
    assert!(matches!(err, AuthzError::FilterTranslation(_)));
    println!("[tidb-reject] arithmetic residual rejected: {err}");

    // 4. 运行期出错 forbid（常量整数溢出导致 TPE error_forbids 非空）fail-closed 拒译
    let err_forbid_policy = r#"
        @id("allow-list-all")
        permit(principal is AdminUser, action == Record::Action::"List", resource is Record);

        @id("forbid-tpe-overflow")
        forbid(principal is AdminUser, action == Record::Action::"List", resource is Record)
        when { 9223372036854775807 + 1 > 0 };
    "#;
    let authz_err_forbid = CedarAuthorizer::build(&reg, err_forbid_policy, make_store()).unwrap();
    let err = authz_err_forbid
        .plan_filter(&req)
        .await
        .expect_err("出错 forbid 必须 fail-closed 拒译");
    assert!(matches!(err, AuthzError::FilterTranslation(_)));
    println!("[tidb-reject] errored forbid rejected: {err}");

    // 同时确认同一策略在单条 inspect 上也 fail-closed 拒绝
    let row = &parity_dataset()[0];
    let inspect_req = AuthzRequest::new(alice, "Record::Action::\"List\"").with_resource(
        EntityUid::new("Record", row.id.to_string()).unwrap(),
        row.to_attrs(),
    );
    let decision = authz_err_forbid.inspect(&inspect_req).await.unwrap();
    assert!(
        !decision.is_allowed(),
        "出错 forbid 单条 inspect 也必须 fail-closed 拒绝"
    );
}
