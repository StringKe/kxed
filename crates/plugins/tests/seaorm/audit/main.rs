//! 审计实体的写入、软删除与查询合同。SQLite 内存库默认运行；PostgreSQL、MySQL 与 TiDB 在 `KXED_TEST_SEAORM_DATABASE_URL` 指向的隔离测试库上依次运行同一组场景。
#![cfg(any(
    feature = "seaorm-sqlite",
    feature = "seaorm-postgres",
    feature = "seaorm-mysql"
))]

mod batch;
mod entities;
mod schema;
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
        async fn shared_database_audit_contract() {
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
    writes::insert_stamps_the_current_actor,
    writes::update_writes_only_the_updated_columns,
    writes::active_model_delete_is_rejected,
    writes::actor_ids_follow_the_entity_id_type,
    writes::unconvertible_actors_fail_the_write,
    writes::raw_rows_take_the_column_defaults,
    batch::soft_delete_hits_only_visible_rows,
    batch::any_conditions_stay_within_the_deletion_state,
    batch::restore_clears_the_deletion,
    batch::queries_split_visible_and_deleted_rows,
    batch::batch_writes_stamp_the_current_actor,
    batch::batch_updates_reject_audit_column_assignments,
    schema::add_columns_backfill_an_existing_table,
    schema::add_columns_is_all_or_nothing,
    schema::columns_with_options_support_nullable_actors,
);
