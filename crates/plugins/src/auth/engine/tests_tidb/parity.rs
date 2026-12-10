use super::dataset::{build_parity_registry, parity_column_mappings, parity_dataset};
use super::policy_suite::{build_parity_store, PARITY_POLICY_SRC};
use super::support::{query_tidb_ids, seed_records_table, with_temp_tidb};
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::filter::filter_plan_to_sea_query;
use kxed_core::auth::{
    AuthContext, Authorizer, AuthzRequest, EntityUid, FilterExpr, FilterOp, FilterPlan,
    FilterRequest, PrincipalUid, RecentAuth,
};
use std::collections::BTreeSet;

#[tokio::test]
#[ignore = "需要本机 TiDB/MySQL（默认 mysql://root@127.0.0.1:4000，可通过 KXED_TEST_TIDB_URL 覆盖）"]
async fn tidb_tpe_to_sea_query_full_parity() {
    with_temp_tidb(|db, _db_name| async move {
        let reg = build_parity_registry();
        let (store, actors) = build_parity_store();
        let authorizer = CedarAuthorizer::build(&reg, PARITY_POLICY_SRC, store).unwrap();
        let rows = parity_dataset();
        seed_records_table(&db, &rows).await;
        let mappings = parity_column_mappings();

        let cases: Vec<(&str, PrincipalUid, AuthContext)> = vec![
            ("alice_multilevel_group", actors.alice.clone(), AuthContext::new()),
            ("carol_multi_group_union", actors.carol.clone(), AuthContext::new()),
            ("bob_empty_set_fold", actors.bob.clone(), AuthContext::new()),
            (
                "dave_tenant_admin_fresh_recent_auth",
                actors.dave.clone(),
                AuthContext::new().with_recent_auth(RecentAuth::verified(60, "totp")),
            ),
            (
                "dave_tenant_admin_stale_recent_auth",
                actors.dave.clone(),
                AuthContext::new().with_recent_auth(RecentAuth::verified(400, "password")),
            ),
            (
                "dave_tenant_admin_no_recent_auth",
                actors.dave.clone(),
                AuthContext::new(),
            ),
            (
                "dave_pat_in_scope_list",
                actors.dave.clone(),
                AuthContext::new()
                    .with_recent_auth(RecentAuth::verified(30, "totp"))
                    .with_restricted_token(["Record::Action::\"List\""]),
            ),
            (
                "dave_pat_out_of_scope_view_only",
                actors.dave.clone(),
                AuthContext::new()
                    .with_recent_auth(RecentAuth::verified(30, "totp"))
                    .with_restricted_token(["Record::Action::\"View\""]),
            ),
            ("eve_owner_only_lowercase", actors.eve.clone(), AuthContext::new()),
            (
                "eve_owner_only_uppercase_case_sensitive",
                actors.eve_upper.clone(),
                AuthContext::new(),
            ),
            ("frank_nullable_3vl_and_forbid", actors.frank.clone(), AuthContext::new()),
            (
                "service_delegated_on_behalf_of_alice",
                actors.billing_svc.clone(),
                AuthContext::new().with_on_behalf_of(actors.alice.clone()),
            ),
            (
                "service_delegated_wrong_actor_bob",
                actors.billing_svc.clone(),
                AuthContext::new().with_on_behalf_of(actors.bob.clone()),
            ),
            (
                "service_no_on_behalf_of",
                actors.billing_svc.clone(),
                AuthContext::new(),
            ),
            (
                "service_pat_out_of_scope",
                actors.billing_svc.clone(),
                AuthContext::new()
                    .with_on_behalf_of(actors.alice.clone())
                    .with_restricted_token(["Record::Action::\"View\""]),
            ),
            (
                "alice_with_impersonator_non_sensitive_list",
                actors.alice.clone(),
                AuthContext::new()
                    .with_impersonator(PrincipalUid::new("AdminUser", "root").unwrap()),
            ),
        ];

        let mut matched_cases = 0usize;
        let total_cases = cases.len();

        for (label, principal, ctx) in &cases {
            let mut expected = BTreeSet::new();
            for r in &rows {
                let req = AuthzRequest::new(principal.clone(), "Record::Action::\"List\"")
                    .with_resource(
                        EntityUid::new("Record", r.id.to_string()).unwrap(),
                        r.to_attrs(),
                    )
                    .with_context(ctx.clone());
                if authorizer.inspect(&req).await.unwrap().is_allowed() {
                    expected.insert(r.id);
                }
            }

            let filter_req = FilterRequest::new(
                principal.clone(),
                "Record::Action::\"List\"",
                "Record",
                mappings.clone(),
                ctx.clone(),
            );
            let plan = authorizer.plan_filter(&filter_req).await.unwrap();
            let sql_plan = filter_plan_to_sea_query(&plan, &mappings).unwrap();
            let (actual, sql_sample) = query_tidb_ids(&db, &sql_plan, &rows).await;

            println!(
                "[tidb-parity] case={label} expected={expected:?} actual={actual:?} sql={sql_sample}"
            );
            assert_eq!(
                actual, expected,
                "TiDB 对拍不一致！case={label}\nexpected={expected:?}\nactual={actual:?}\nsql={sql_sample}"
            );
            matched_cases += 1;
        }

        println!(
            "[tidb-parity] policy parity summary: {matched_cases}/{total_cases} cases matched (100.00%)"
        );
        assert_eq!(matched_cases, total_cases);

        let direct_expr_cases: Vec<(&str, FilterExpr, BTreeSet<i64>)> = vec![
            (
                "not_nullable_eq_preserves_null",
                FilterExpr::negate(FilterExpr::eq("reviewer_tag", "classified")),
                rows.iter()
                    .filter(|r| r.reviewer_tag != Some("classified"))
                    .map(|r| r.id)
                    .collect(),
            ),
            (
                "not_nullable_ne_excludes_null",
                FilterExpr::negate(FilterExpr::ne("reviewer_tag", "ok")),
                rows.iter()
                    .filter(|r| r.reviewer_tag == Some("ok"))
                    .map(|r| r.id)
                    .collect(),
            ),
            (
                "not_nullable_in_preserves_null",
                FilterExpr::negate(FilterExpr::in_values(
                    "reviewer_tag",
                    vec!["classified", "blocked"],
                )),
                rows.iter()
                    .filter(|r| !matches!(r.reviewer_tag, Some("classified" | "blocked")))
                    .map(|r| r.id)
                    .collect(),
            ),
            (
                "not_or_with_nullable_eq_preserves_null",
                FilterExpr::negate(FilterExpr::or([
                    FilterExpr::eq("locked", true),
                    FilterExpr::eq("reviewer_tag", "classified"),
                ])),
                rows.iter()
                    .filter(|r| !r.locked && r.reviewer_tag != Some("classified"))
                    .map(|r| r.id)
                    .collect(),
            ),
            (
                "not_nullable_lt_preserves_null",
                FilterExpr::negate(FilterExpr::compare("audit_level", FilterOp::Lt, 0_i64)),
                rows.iter()
                    .filter(|r| !matches!(r.audit_level, Some(v) if v < 0))
                    .map(|r| r.id)
                    .collect(),
            ),
            (
                "raw_empty_in_never_emits_invalid_mysql_in_empty",
                FilterExpr::In {
                    column: "scope".to_owned(),
                    values: Vec::new(),
                },
                BTreeSet::new(),
            ),
        ];

        let mut direct_matched = 0usize;
        let direct_total = direct_expr_cases.len();
        for (label, expr, expected) in direct_expr_cases {
            let plan = FilterPlan::Filter(expr);
            let sql_plan = filter_plan_to_sea_query(&plan, &mappings).unwrap();
            let (actual, sql_sample) = query_tidb_ids(&db, &sql_plan, &rows).await;
            println!(
                "[tidb-parity-direct] case={label} expected={expected:?} actual={actual:?} sql={sql_sample}"
            );
            assert_eq!(
                actual, expected,
                "TiDB FilterExpr 边界回归失败！case={label}\nexpected={expected:?}\nactual={actual:?}\nsql={sql_sample}"
            );
            direct_matched += 1;
        }
        println!(
            "[tidb-parity] direct expr summary: {direct_matched}/{direct_total} cases matched (100.00%)"
        );
        assert_eq!(direct_matched, direct_total);
    })
    .await;
}
