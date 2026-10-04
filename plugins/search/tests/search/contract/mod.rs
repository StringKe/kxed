//! 检索与分析引擎的合同。内存引擎与 SQLite 数据库引擎默认运行；PostgreSQL、MySQL 与 TiDB
//! 在 `KXED_TEST_SEARCH_DATABASE_URL` 指向的隔离测试库上依次运行同一组场景。

pub(crate) mod analytics_contract;
pub(crate) mod engine_contract;
pub(crate) mod fixture;
mod writer;

type Scenario = for<'a> fn(
    &'a fixture::Fixture,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>>;

macro_rules! contract {
    ($($module:ident::$name:ident),+ $(,)?) => {
        mod memory {
            $(
                #[tokio::test]
                async fn $name() {
                    let fixture = crate::contract::fixture::memory().await;
                    crate::contract::$module::$name(&fixture).await;
                }
            )+
        }

        mod sqlite {
            $(
                #[tokio::test]
                async fn $name() {
                    let fixture = crate::contract::fixture::sqlite_engine().await;
                    crate::contract::$module::$name(&fixture).await;
                }
            )+
        }

        #[tokio::test]
        #[ignore = "requires KXED_TEST_SEARCH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
        async fn shared_database_contract() {
            // 逐个装箱后在同一个 await 点执行：内联全部场景时 debug 构建的 poll 帧累加每个场景 future，测试线程栈溢出。
            let scenarios: Vec<Scenario> = vec![$(|fixture| Box::pin($module::$name(fixture))),+];
            for scenario in scenarios {
                let fixture = fixture::shared().await;
                scenario(&fixture).await;
                fixture::drop_table(&fixture.db).await;
                fixture.db.close_by_ref().await.unwrap();
            }
        }
    };
}

contract!(
    engine_contract::text_matches_within_the_scope,
    engine_contract::filters_combine_with_and,
    engine_contract::pages_are_capped,
    engine_contract::pages_accept_the_cap,
    engine_contract::scope_is_required_and_whitelisted,
    engine_contract::soft_deleted_rows_are_not_hydrated,
    engine_contract::force_deleted_rows_count_as_stale,
    engine_contract::hydrate_keeps_engine_order,
    engine_contract::cjk_text_matches_substrings,
    analytics_contract::groups_count_rows,
    analytics_contract::grouped_counts_truncate_after_ordering,
    analytics_contract::counts_distinct_values,
    analytics_contract::sums_and_averages_numbers,
    analytics_contract::time_buckets_split_at_utc_boundaries,
    analytics_contract::having_filters_groups,
    analytics_contract::order_and_limit_truncate,
    analytics_contract::scope_is_required_and_applied,
    analytics_contract::empty_sources_return_empty_groups,
    analytics_contract::raw_sql_is_read_only,
    analytics_contract::raw_writes_rejected_by_the_read_only_transaction_are_invalid,
    analytics_contract::raw_rows_stop_at_the_limit,
    analytics_contract::raw_limit_bounds_the_call_on_a_large_result,
    analytics_contract::analytics_and_raw_limits_are_capped,
);
