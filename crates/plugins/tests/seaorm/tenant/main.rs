//! `#[tenant]` 实体的租户作用域合同。SQLite 内存库默认运行；PostgreSQL、MySQL 与 TiDB 在 `KXED_TEST_SEAORM_DATABASE_URL` 指向的隔离测试库上依次运行同一组场景。
#![cfg(any(
    feature = "seaorm-sqlite",
    feature = "seaorm-postgres",
    feature = "seaorm-mysql"
))]

mod conflicts;
mod entities;
mod found;
mod scope;
mod shadows;
mod writes;

#[cfg(any(feature = "seaorm-postgres", feature = "seaorm-mysql"))]
type Scenario = for<'a> fn(
    &'a sea_orm::DatabaseConnection,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>>;

macro_rules! scenarios {
    ($($module:ident::$name:ident),+ $(,)?) => {
        $(
            #[cfg(feature = "seaorm-sqlite")]
            #[tokio::test]
            async fn $name() {
                $module::$name(&entities::sqlite().await).await;
            }
        )+

        #[cfg(any(feature = "seaorm-postgres", feature = "seaorm-mysql"))]
        #[tokio::test]
        #[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
        async fn shared_database_tenant_contract() {
            // 逐个装箱后在同一个 await 点执行：内联全部场景时 debug 构建的 poll 帧累加每个场景 future，测试线程栈溢出。
            let scenarios: Vec<Scenario> = vec![$(|db| Box::pin($module::$name(db))),+];
            let db = entities::shared().await;
            for scenario in scenarios {
                entities::create(&db).await;
                scenario(&db).await;
            }
            entities::drop_tables(&db).await;
            db.close().await.unwrap();
        }
    };
}

scenarios!(
    scope::tenants_do_not_see_each_other,
    scope::the_request_identity_scopes_like_a_trusted_tenant,
    scope::requests_without_a_tenant_are_refused_before_any_statement,
    scope::integer_tenant_columns_accept_only_the_canonical_form,
    scope::tenant_conditions_compose_with_audit_queries,
    writes::insert_in_stamps_the_tenant_over_the_caller_value,
    writes::update_in_cannot_reach_rows_of_another_tenant,
    writes::update_in_cannot_move_a_row_out_of_its_tenant,
    writes::delete_in_removes_only_rows_of_the_tenant,
    writes::bulk_updates_and_deletes_stay_inside_the_tenant,
    writes::bulk_updates_reject_tenant_column_assignments,
    writes::upserts_do_not_rewrite_rows_of_another_tenant,
    writes::upserts_reject_tenant_column_updates,
    conflicts::skipped_inserts_are_settled_conflicts,
    conflicts::cross_tenant_upserts_are_settled_conflicts,
    writes::delete_in_keeps_the_audit_refusal,
    writes::update_in_keeps_the_audit_stamp_rules,
    shadows::active_model_writes_take_the_tenant,
    shadows::entity_builders_take_the_tenant,
    shadows::stale_lock_versions_are_refused,
    found::found_binds_only_rows_of_the_current_tenant,
    found::found_refuses_to_guess_among_several_path_parameters,
    found::found_binds_each_entity_by_its_declared_parameter,
    found::found_skips_soft_deleted_rows_of_audited_entities,
);
