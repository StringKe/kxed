//! ClickHouse 引擎在真实服务器上的合同：复用 `tests/integration/contract` 的检索与分析场景，另测版本乱序、大批量版本预查、墓碑、
//! 表互换、服务端只读的原生 SQL 与 UTC 分桶。`KXED_TEST_SEARCH_CLICKHOUSE_URL` 指向隔离的测试服务器，
//! 例如根 `compose.yaml` 的 `http://default:pass@127.0.0.1:25123`；每个场景使用随机表名前缀，结束时删除该前缀下的全部表。

mod bulk;

use crate::contract::{analytics_contract, engine_contract, support};
use kxed_plugin_search::{
    AnalyticsEngine, AnalyticsQuery, ClickHouseEngine, ClickHouseOptions, ConfiguredSearchEngine,
    Dimension, FieldType, Filter, FilterValue, IndexOperation, IndexSchema, IndexWriter, Interval,
    Metric, OperationOutcome, RawQuery, Scope, SearchEngine, SearchError, SearchRequest, Total,
};
use serde_json::{json, Value};
use std::future::Future;
use std::ops::Bound;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const DOCS: &str = "docs";

fn engine(prefix: &str) -> ClickHouseEngine {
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

/// 场景在独立任务里运行，断言失败时也先删表再把 panic 传出去。
async fn isolated<F, Fut>(scenario: F)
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

fn schema(index: &str) -> IndexSchema {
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

fn document(title: &str, published_at: &str) -> Value {
    json!({"tenant_id": 1, "title": title, "views": 1, "published_at": published_at})
}

fn op(key: &str, version: u64, title: &str) -> IndexOperation {
    IndexOperation::Upsert {
        key: key.to_owned(),
        version,
        document: document(title, "2026-09-28T00:00:00Z"),
    }
}

async fn write(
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

async fn prepared(prefix: &str, indexes: &[&str]) -> ClickHouseEngine {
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

        // 两个进程并发写同一 key 时预查可能都看不到对方，最终仍由 `_version` 最大者胜出。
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
        write(&engine, "live", vec![op("1", 1, "old")]).await;
        write(&engine, "next", vec![op("2", 1, "new")]).await;

        let previous = engine.swap_alias("live", "next").await.unwrap();
        assert_eq!(previous.as_deref(), Some("next"));
        assert_eq!(keys(&engine, "live", "new").await, ["2"]);
        assert_eq!(keys(&engine, "next", "old").await, ["1"]);
        let again = engine.swap_alias("live", "next").await.unwrap();
        assert_eq!(again.as_deref(), Some("next"));
        assert_eq!(keys(&engine, "live", "new").await, ["2"]);
        let written = write(&engine, "live", vec![op("3", 1, "new")]).await;
        assert_eq!(written, [OperationOutcome::Applied]);
        engine.drop_index("next").await.unwrap();

        assert_eq!(engine.swap_alias("fresh", "live").await.unwrap(), None);
        assert_eq!(keys(&engine, "fresh", "new").await, ["2", "3"]);
        let request = SearchRequest::new(Scope::global());
        let gone = engine.search(&schema("live"), &request).await.unwrap_err();
        assert!(matches!(gone, SearchError::InvalidRequest(_)), "{gone}");
    })
    .await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL pointing to an isolated ClickHouse server"]
async fn raw_results_stop_on_the_server_after_the_limit() {
    isolated(|prefix| async move {
        let engine = prepared(&prefix, &[DOCS]).await;
        let sql = "SELECT number FROM numbers(10000000)";
        let rows = engine.raw(&RawQuery::new(sql).limit(3)).await.unwrap();
        assert_eq!(rows.rows.len(), 3);
        assert_eq!(rows.rows[0][0], serde_json::json!(0));
        assert!(rows.truncated);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL pointing to an isolated ClickHouse server"]
async fn raw_sql_is_read_only_on_the_server() {
    isolated(|prefix| async move {
        let engine = prepared(&prefix, &[DOCS]).await;
        write(&engine, DOCS, vec![op("1", 1, "a"), op("2", 1, "b")]).await;
        let table = format!("{prefix}{DOCS}");
        for sql in [
            format!("INSERT INTO {table} (_key) VALUES ('9')"),
            format!("ALTER TABLE {table} DELETE WHERE 1"),
            format!("SELECT 1; DROP TABLE {table}"),
            format!("OPTIMIZE TABLE {table} FINAL"),
        ] {
            let error = engine.raw(&RawQuery::new(sql)).await.unwrap_err();
            assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");
        }
        // 词法预检放行、由服务端 `readonly=1` 拒绝的语句：改设置与需要临时表权限的表函数。
        for sql in [
            "SELECT 1 SETTINGS readonly = 0",
            "SELECT * FROM url('http://127.0.0.1:9/x.csv', CSV, 'a String')",
        ] {
            let error = engine.raw(&RawQuery::new(sql)).await.unwrap_err();
            assert!(!matches!(error, SearchError::Unavailable), "{error}");
        }
        let sql = format!(
            "SELECT tenant_id, count() AS total FROM {table} FINAL \
             WHERE tenant_id = {{p1:Int64}} AND _deleted = 0 GROUP BY tenant_id"
        );
        let rows = engine.raw(&RawQuery::new(sql).bind(1_i64)).await.unwrap();
        let names: Vec<&str> = rows.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["tenant_id", "total"]);
        assert_eq!(rows.rows, [[json!(1), json!(2)]]);
        let first = format!("SELECT _key FROM {table} FINAL ORDER BY _key");
        let first = engine.raw(&RawQuery::new(first).limit(1)).await.unwrap();
        assert_eq!(
            (first.rows, first.truncated),
            (vec![vec![json!("1")]], true)
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL pointing to an isolated ClickHouse server"]
async fn time_buckets_use_utc() {
    isolated(|prefix| async move {
        let engine = prepared(&prefix, &[DOCS]).await;
        // 本地日期与 UTC 日期不同：key 1 是 UTC 周一 01:30，key 2 是 UTC 周日 16:10。
        let at = |key: &str, published_at| IndexOperation::Upsert {
            key: key.to_owned(),
            version: 1,
            document: document("event", published_at),
        };
        let ops = vec![
            at("1", "2026-09-27T23:30:00-02:00"),
            at("2", "2026-09-28T00:10:00+08:00"),
        ];
        write(&engine, DOCS, ops).await;
        let bucket = |interval| {
            AnalyticsQuery::new(schema(DOCS), Scope::global())
                .group_by(Dimension::time("published_at", interval))
                .metric(Metric::Count)
        };
        let days = engine.analyze(&bucket(Interval::Day)).await.unwrap();
        let expected = json!([["2026-09-27T00:00:00Z", 1], ["2026-09-28T00:00:00Z", 1]]);
        assert_eq!(json!(days.rows), expected);
        let weeks = engine.analyze(&bucket(Interval::Week)).await.unwrap();
        let expected = json!([["2026-09-21T00:00:00Z", 1], ["2026-09-28T00:00:00Z", 1]]);
        assert_eq!(json!(weeks.rows), expected);

        let since = FilterValue::from("2026-09-28T00:00:00Z");
        let after = Filter::range("published_at", Bound::Included(since), Bound::Unbounded);
        let request = SearchRequest::new(Scope::global()).filter(after);
        let hits = engine.search(&schema(DOCS), &request).await.unwrap();
        assert_eq!(hits.keys, ["1"]);
    })
    .await;
}
