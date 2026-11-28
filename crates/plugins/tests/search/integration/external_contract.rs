//! Meilisearch 与 Typesense 在真实服务器上复用 `tests/integration/contract` 的检索场景和各自支持的分析场景。
//! 每个场景使用随机索引前缀，结束时删除该前缀下的 `articles`；环境变量与 `tests/integration/meilisearch.rs`、`tests/integration/typesense.rs` 相同。

use crate::contract::{analytics_contract, engine_contract, support};
use kxed_plugins::search::{
    ConfiguredSearchEngine, MeilisearchEngine, Searchable, TypesenseEngine,
};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn prefix() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let nanos = nanos.as_nanos() % 1_000_000_000_000;
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("kxed_c{}_{nanos}_{next}_", std::process::id())
}

fn meilisearch(prefix: &str) -> MeilisearchEngine {
    let url = env("KXED_TEST_SEARCH_MEILISEARCH_URL");
    let key = std::env::var("KXED_TEST_SEARCH_MEILISEARCH_KEY").unwrap_or_default();
    MeilisearchEngine::new(&url, &key, Duration::from_secs(10))
        .unwrap()
        .with_index_prefix(prefix)
        .unwrap()
}

fn typesense(prefix: &str) -> TypesenseEngine {
    let url = env("KXED_TEST_SEARCH_TYPESENSE_URL");
    let key = std::env::var("KXED_TEST_SEARCH_TYPESENSE_KEY").unwrap_or_default();
    TypesenseEngine::new(&url, &key, Duration::from_secs(10))
        .unwrap()
        .with_index_prefix(prefix)
        .unwrap()
        .with_locale("zh")
        .unwrap()
}

/// 场景在独立任务里运行，断言失败时也先删索引再把 panic 传出去。
async fn isolated<F, Fut>(backend: fn(&str) -> ConfiguredSearchEngine, scenario: F)
where
    F: FnOnce(ConfiguredSearchEngine) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let prefix = prefix();
    let outcome = tokio::spawn(scenario(backend(&prefix))).await;
    match backend(&prefix) {
        ConfiguredSearchEngine::Meilisearch(engine) => {
            engine.delete_index(support::Article::INDEX).await
        }
        ConfiguredSearchEngine::Typesense(engine) => {
            engine.delete_index(support::Article::INDEX).await
        }
        _ => unreachable!(),
    }
    .unwrap();
    if let Err(error) = outcome {
        std::panic::resume_unwind(error.into_panic());
    }
}

async fn contract_fixture(backend: ConfiguredSearchEngine) -> support::Fixture {
    support::fill(support::sqlite().await, backend, support::Kind::External).await
}

macro_rules! contract {
    ($engine:ident, $variant:ident, $env:literal, $($module:ident::$name:ident),+ $(,)?) => {
        mod $engine {
            $(
                #[tokio::test]
                #[ignore = concat!("requires ", $env, " pointing to a disposable server")]
                async fn $name() {
                    let backend = |prefix: &str| {
                        kxed_plugins::search::ConfiguredSearchEngine::$variant(
                            crate::external_contract::$engine(prefix),
                        )
                    };
                    crate::external_contract::isolated(backend, |backend| async move {
                        let fixture = crate::external_contract::contract_fixture(backend).await;
                        crate::external_contract::$module::$name(&fixture).await;
                    })
                    .await;
                }
            )+
        }
    };
}

contract!(
    meilisearch,
    Meilisearch,
    "KXED_TEST_SEARCH_MEILISEARCH_URL",
    engine_contract::text_matches_within_the_scope,
    engine_contract::filters_combine_with_and,
    engine_contract::pages_are_capped,
    engine_contract::scope_is_required_and_whitelisted,
    engine_contract::soft_deleted_rows_are_not_hydrated,
    engine_contract::force_deleted_rows_count_as_stale,
    engine_contract::hydrate_keeps_engine_order,
    engine_contract::cjk_text_matches_substrings,
    analytics_contract::groups_count_rows,
    analytics_contract::grouped_counts_truncate_after_ordering,
    analytics_contract::raw_sql_is_read_only,
);

contract!(
    typesense,
    Typesense,
    "KXED_TEST_SEARCH_TYPESENSE_URL",
    engine_contract::text_matches_within_the_scope,
    engine_contract::filters_combine_with_and,
    engine_contract::pages_are_capped,
    engine_contract::scope_is_required_and_whitelisted,
    engine_contract::soft_deleted_rows_are_not_hydrated,
    engine_contract::force_deleted_rows_count_as_stale,
    engine_contract::hydrate_keeps_engine_order,
    engine_contract::cjk_text_matches_substrings,
    analytics_contract::groups_count_rows,
    analytics_contract::grouped_counts_truncate_after_ordering,
    analytics_contract::sums_and_averages_numbers,
    analytics_contract::scope_is_required_and_applied,
    analytics_contract::empty_sources_return_empty_groups,
    analytics_contract::raw_sql_is_read_only,
);
