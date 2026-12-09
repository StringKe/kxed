//! ClickHouse 引擎集成合同：覆盖检索与分析契约、版本乱序、大批量版本预查、删除墓碑、表互换及只读原生 SQL。
//! 通过 `KXED_TEST_SEARCH_CLICKHOUSE_URL` 指定隔离测试实例，各场景使用独立随机表名前缀并在结束后清理。

mod bulk;
mod raw;

use crate::contract::{analytics_contract, engine_contract, support};
use kxed_plugins::analytics::{
    AnalyticsEngine, AnalyticsQuery, ClickHouseEngine, ClickHouseOptions, Metric, RawQuery,
};
use kxed_plugins::search::{
    ConfiguredSearchEngine, FieldType, IndexOperation, IndexSchema, IndexWriter, OperationOutcome,
    Scope, SearchEngine, SearchError, SearchRequest, Total,
};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const DOCS: &str = "docs";

pub(super) fn engine(prefix: &str) -> ClickHouseEngine {
    let url = std::env::var("KXED_TEST_SEARCH_CLICKHOUSE_URL")
        .expect("set KXED_TEST_SEARCH_CLICKHOUSE_URL");
    let mut options = ClickHouseOptions::new(url);
    options.table_prefix = prefix.to_owned();
    ClickHouseEngine::new(options).unwrap()
}

fn prefix() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let nanos = nanos.as_nanos() % 1_000_000_000_000;
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("kxed_t{}_{nanos}_{next}_", std::process::id())
}

pub(super) async fn isolated<F, Fut>(scenario: F)
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let prefix = prefix();
    let outcome = tokio::spawn(scenario(prefix.clone())).await;
    let cleanup = engine(&prefix);
    let sql = "SELECT name FROM system.tables \
               WHERE database = currentDatabase() AND startsWith(name, {p1:String})";
    let query = RawQuery::new(sql).bind(prefix.as_str());
    for row in cleanup.raw(&query).await.unwrap().rows {
        let name = row[0].as_str().unwrap();
        cleanup.drop_index(&name[prefix.len()..]).await.unwrap();
    }
    if let Err(error) = outcome {
        std::panic::resume_unwind(error.into_panic());
    }
}

async fn contract_fixture(prefix: &str) -> support::Fixture {
    let backend = ConfiguredSearchEngine::ClickHouse(engine(prefix));
    support::fill(support::sqlite().await, backend, support::Kind::External).await
}

macro_rules! contract {
    ($($module:ident::$name:ident),+ $(,)?) => {
        mod contract {
            $(
                #[tokio::test]
                #[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL pointing to an isolated ClickHouse server"]
                async fn $name() {
                    crate::clickhouse::isolated(|prefix| async move {
                        let fixture = crate::clickhouse::contract_fixture(&prefix).await;
                        crate::clickhouse::$module::$name(&fixture).await;
                    })
                    .await;
                }
            )+
        }
    };
}

contract!(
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
    analytics_contract::counts_distinct_values,
    analytics_contract::sums_and_averages_numbers,
    analytics_contract::time_buckets_split_at_utc_boundaries,
    analytics_contract::having_filters_groups,
    analytics_contract::order_and_limit_truncate,
    analytics_contract::scope_is_required_and_applied,
    analytics_contract::empty_sources_return_empty_groups,
);

pub(super) fn schema(index: &str) -> IndexSchema {
    IndexSchema::new(index, "unused", "id")
        .searchable(["title"])
        .filterable(["tenant_id", "published_at"])
        .sortable(["views"])
        .aggregatable(["tenant_id", "views", "published_at"])
        .types([
            ("tenant_id", FieldType::Int),
            ("views", FieldType::Int),
            ("published_at", FieldType::Timestamp),
        ])
}

pub(super) fn document(title: &str, published_at: &str) -> Value {
    json!({"tenant_id": 1, "title": title, "views": 1, "published_at": published_at})
}

pub(super) fn op(key: &str, version: u64, title: &str) -> IndexOperation {
    IndexOperation::Upsert {
        key: key.to_owned(),
        version,
        document: document(title, "2026-09-28T00:00:00Z"),
    }
}

pub(super) async fn write(
    engine: &ClickHouseEngine,
    index: &str,
    ops: Vec<IndexOperation>,
) -> Vec<OperationOutcome> {
    engine.upsert_batch(index, ops).await.unwrap()
}

async fn keys(engine: &ClickHouseEngine, index: &str, text: &str) -> Vec<String> {
    let request = SearchRequest::new(Scope::global()).text(text);
    let hits = engine.search(&schema(index), &request).await.unwrap();
    assert_eq!(hits.total, Total::Exact(hits.keys.len() as u64));
    hits.keys
}

pub(super) async fn prepared(prefix: &str, indexes: &[&str]) -> ClickHouseEngine {
    let engine = engine(prefix);
    for index in indexes {
        engine.ensure_index(&schema(index)).await.unwrap();
    }
    engine
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL pointing to an isolated ClickHouse server"]
async fn out_of_order_versions_keep_the_highest() {
    isolated(|prefix| async move {
        let engine = prepared(&prefix, &[DOCS]).await;
        let first = write(
            &engine,
            DOCS,
            vec![op("1", 3, "third"), op("1", 1, "first")],
        )
        .await;
        assert_eq!(
            first,
            [OperationOutcome::Applied, OperationOutcome::Ignored]
        );
        let late = write(&engine, DOCS, vec![op("1", 2, "second")]).await;
        assert_eq!(late, [OperationOutcome::Ignored]);
        assert_eq!(keys(&engine, DOCS, "third").await, ["1"]);
        assert!(keys(&engine, DOCS, "second").await.is_empty());

        let other = crate::clickhouse::engine(&prefix);
        for key in ["2", "3", "4", "5"] {
            let (high, low) = tokio::join!(
                write(&engine, DOCS, vec![op(key, 9, "newest")]),
                write(&other, DOCS, vec![op(key, 8, "stale")]),
            );
            assert_eq!(high, [OperationOutcome::Applied]);
            assert!(matches!(
                low[0],
                OperationOutcome::Applied | OperationOutcome::Ignored
            ));
        }
        let newest = ["2", "3", "4", "5"];
        assert_eq!(keys(&engine, DOCS, "newest").await, newest);
        assert!(keys(&engine, DOCS, "stale").await.is_empty());
        engine.optimize(DOCS).await.unwrap();
        assert_eq!(keys(&engine, DOCS, "newest").await, newest);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL pointing to an isolated ClickHouse server"]
async fn tombstones_hide_deleted_keys() {
    isolated(|prefix| async move {
        let engine = prepared(&prefix, &[DOCS]).await;
        let shared = &engine;
        let upsert = move |key: &'static str, version| {
            let doc = document("kept", "2026-09-28T00:00:00Z");
            shared.upsert(DOCS, key, version, doc)
        };
        assert_eq!(upsert("1", 1).await.unwrap(), OperationOutcome::Applied);
        assert_eq!(upsert("2", 1).await.unwrap(), OperationOutcome::Applied);
        assert_eq!(
            engine.delete(DOCS, "1", 2).await.unwrap(),
            OperationOutcome::Applied
        );
        assert_eq!(keys(&engine, DOCS, "kept").await, ["2"]);

        assert_eq!(upsert("1", 2).await.unwrap(), OperationOutcome::Ignored);
        assert_eq!(
            engine.delete(DOCS, "2", 0).await.unwrap(),
            OperationOutcome::Ignored
        );
        let count = AnalyticsQuery::new(schema(DOCS), Scope::global()).metric(Metric::Count);
        assert_eq!(engine.analyze(&count).await.unwrap().rows, [[json!(1)]]);

        assert_eq!(upsert("1", 3).await.unwrap(), OperationOutcome::Applied);
        assert_eq!(keys(&engine, DOCS, "kept").await, ["1", "2"]);
        engine.flush(DOCS).await.unwrap();
        let missing = engine.flush("absent").await.unwrap_err();
        assert!(
            matches!(missing, SearchError::InvalidRequest(_)),
            "{missing}"
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL pointing to an isolated ClickHouse server"]
async fn exchange_tables_swaps_the_alias() {
    isolated(|prefix| async move {
        let engine = prepared(&prefix, &["live", "next"]).await;
        write(&engine, "live", vec![op("1", 1, "alpha")]).await;
        write(&engine, "next", vec![op("2", 1, "beta")]).await;

        let previous = engine.swap_alias("live", "next").await.unwrap();
        assert_eq!(previous.as_deref(), Some("next"));
        assert_eq!(keys(&engine, "live", "beta").await, ["2"]);
        assert_eq!(keys(&engine, "next", "alpha").await, ["1"]);
        let again = engine.swap_alias("live", "next").await.unwrap();
        assert_eq!(again.as_deref(), Some("next"));
        assert_eq!(keys(&engine, "live", "beta").await, ["2"]);
        let written = write(&engine, "live", vec![op("3", 1, "beta")]).await;
        assert_eq!(written, [OperationOutcome::Applied]);
        engine.drop_index("next").await.unwrap();

        assert_eq!(engine.swap_alias("fresh", "live").await.unwrap(), None);
        assert_eq!(keys(&engine, "fresh", "beta").await, ["2", "3"]);
        let request = SearchRequest::new(Scope::global());
        let gone = engine.search(&schema("live"), &request).await.unwrap_err();
        assert!(matches!(gone, SearchError::InvalidRequest(_)), "{gone}");
    })
    .await;
}
