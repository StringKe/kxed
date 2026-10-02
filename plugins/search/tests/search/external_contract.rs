//! Meilisearch 与 Typesense 在真实服务器上复用 `tests/search/contract` 的检索场景和各自支持的分析场景。
//! 每个场景使用随机索引前缀，结束时删除该前缀下的 `articles`；环境变量与 `tests/search/meilisearch.rs`、`tests/search/typesense.rs` 相同。

#[allow(dead_code)]
#[path = "contract/analytics_contract.rs"]
mod analytics_contract;
#[allow(dead_code)]
#[path = "contract/engine_contract.rs"]
mod engine_contract;
#[allow(dead_code)]
#[path = "contract/fixture.rs"]
mod fixture;

use kxed_plugin_search::{MeilisearchEngine, SearchBackend, Searchable, TypesenseEngine};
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
async fn isolated<F, Fut>(backend: fn(&str) -> SearchBackend, scenario: F)
where
    F: FnOnce(SearchBackend) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let prefix = prefix();
    let outcome = tokio::spawn(scenario(backend(&prefix))).await;
    match backend(&prefix) {
        SearchBackend::Meilisearch(engine) => engine.delete_index(fixture::Article::INDEX).await,
        SearchBackend::Typesense(engine) => engine.delete_index(fixture::Article::INDEX).await,
        _ => unreachable!(),
    }
    .unwrap();
    if let Err(error) = outcome {
        std::panic::resume_unwind(error.into_panic());
    }
}

async fn contract_fixture(backend: SearchBackend) -> fixture::Fixture {
    fixture::fill(fixture::sqlite().await, backend, fixture::Kind::External).await
}

macro_rules! contract {
    ($engine:ident, $variant:ident, $env:literal, $($module:ident::$name:ident),+ $(,)?) => {
        mod $engine {
            $(
                #[tokio::test]
                #[ignore = concat!("requires ", $env, " pointing to a disposable server")]
                async fn $name() {
                    let backend = |prefix: &str| {
                        kxed_plugin_search::SearchBackend::$variant(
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
