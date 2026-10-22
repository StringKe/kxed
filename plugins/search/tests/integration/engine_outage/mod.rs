//! 引擎整体中断：每个引擎在专用容器上依次 `docker stop` 后 `docker start`、`docker pause` 后 `docker unpause`。
//! 停机时端口不再监听（拒绝连接），冻结时连接挂起；两种情况下查询与写入都在客户端期限内返回 `Unavailable`，
//! 恢复后同一个引擎实例不重建就照常读写。

mod container;

use crate::support::EVENT_LIMIT;
use container::{Dedicated, Fault};
use kxed_core::testing::geometric_midpoint;
use kxed_plugin_search::{
    ClickHouseEngine, ClickHouseOptions, ElasticsearchEngine, ElasticsearchOptions, FieldType,
    Filter, IndexOperation, IndexSchema, IndexWriter, MeilisearchEngine, OpenSearchEngine,
    OpenSearchOptions, OperationOutcome, Scope, SearchEngine, SearchError, SearchRequest,
    TypesenseEngine,
};
use serde_json::json;
use std::time::Duration;

const INDEX: &str = "kxed_outage_items";
/// 每次请求的客户端期限；冻结的引擎上请求按它超时。
const CLIENT_TIMEOUT: Duration = Duration::from_secs(1);
/// 专用容器冷启动与停机后重启的上限，JVM 引擎在本机并发启动时要几十秒。
const ENGINE_START: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(250);

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn schema() -> IndexSchema {
    IndexSchema::new(INDEX, INDEX, "id")
        .searchable(["title"])
        .filterable(["rev"])
        .types([("rev", FieldType::Int), ("title", FieldType::Text)])
}

fn upsert(rev: u64) -> Vec<IndexOperation> {
    vec![IndexOperation::Upsert {
        key: "1".to_owned(),
        version: rev,
        document: json!({"id": 1, "rev": rev, "title": "outage"}),
    }]
}

fn by_rev(rev: u64) -> SearchRequest {
    SearchRequest::new(Scope::global()).filter(Filter::eq("rev", rev as i64))
}

/// 写入版本 `rev` 并按它查回；引擎刚启动或刚恢复时前几次可能失败，轮询到成功为止。
async fn round_trip<E: SearchEngine + IndexWriter>(engine: &E, rev: u64, what: &str) {
    let schema = schema();
    let written = tokio::time::timeout(ENGINE_START, async {
        loop {
            if engine.ensure_index(&schema).await.is_ok() {
                let outcome = engine.upsert_batch(INDEX, upsert(rev)).await;
                let applied = matches!(&outcome, Ok(outcomes) if outcomes.iter().all(|outcome| matches!(outcome, OperationOutcome::Applied | OperationOutcome::Ignored)));
                if applied && engine.flush(INDEX).await.is_ok() {
                    if let Ok(hits) = engine.search(&schema, &by_rev(rev)).await {
                        if hits.keys == ["1"] {
                            return;
                        }
                    }
                }
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    written.unwrap_or_else(|_| panic!("{what}: the engine never wrote and read rev {rev}"));
}

/// `limit` 是这个引擎一次调用的客户端期限；断言的上界取它与 `EVENT_LIMIT` 的几何中点，没有客户端期限的调用会一直挂到后者。
async fn survives_outages<E: SearchEngine + IndexWriter>(
    dedicated: &Dedicated,
    engine: &E,
    limit: Duration,
) {
    let bound = geometric_midpoint(limit, EVENT_LIMIT);
    let schema = schema();
    round_trip(engine, 1, "before the outages").await;
    for (fault, rev) in [(Fault::Stop, 2), (Fault::Pause, 3)] {
        dedicated.inject(fault);
        let searched = tokio::time::timeout(bound, engine.search(&schema, &by_rev(1))).await;
        let searched =
            searched.unwrap_or_else(|_| panic!("{fault:?}: a search outlived {bound:?}"));
        assert!(
            matches!(searched, Err(SearchError::Unavailable)),
            "{fault:?}: {:?}",
            searched.map(|hits| hits.keys)
        );
        let written = tokio::time::timeout(bound, engine.upsert_batch(INDEX, upsert(rev))).await;
        let written = written.unwrap_or_else(|_| panic!("{fault:?}: a write outlived {bound:?}"));
        assert_eq!(written, Err(SearchError::Unavailable), "{fault:?}");
        dedicated.restore(fault);
        round_trip(engine, rev, &format!("after {fault:?}")).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEARCH_ELASTICSEARCH_URL and docker"]
async fn elasticsearch_answers_unavailable_while_stopped_or_paused_and_recovers() {
    let dedicated = Dedicated::of("kxed-test-elasticsearch");
    let url = dedicated.url(&env("KXED_TEST_SEARCH_ELASTICSEARCH_URL"));
    let options = ElasticsearchOptions::new().with_timeout(CLIENT_TIMEOUT);
    let engine = ElasticsearchEngine::new(&url, options).unwrap();
    survives_outages(&dedicated, &engine, CLIENT_TIMEOUT).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEARCH_OPENSEARCH_URL and docker"]
async fn opensearch_answers_unavailable_while_stopped_or_paused_and_recovers() {
    let dedicated = Dedicated::of("kxed-test-opensearch");
    let url = dedicated.url(&env("KXED_TEST_SEARCH_OPENSEARCH_URL"));
    let options = OpenSearchOptions::new().with_timeout(CLIENT_TIMEOUT);
    let engine = OpenSearchEngine::new(&url, options).unwrap();
    survives_outages(&dedicated, &engine, CLIENT_TIMEOUT).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL and docker"]
async fn clickhouse_answers_unavailable_while_stopped_or_paused_and_recovers() {
    let dedicated = Dedicated::of("kxed-test-clickhouse");
    let mut options =
        ClickHouseOptions::new(dedicated.url(&env("KXED_TEST_SEARCH_CLICKHOUSE_URL")));
    options.timeout = CLIENT_TIMEOUT;
    let engine = ClickHouseEngine::new(options).unwrap();
    survives_outages(&dedicated, &engine, CLIENT_TIMEOUT).await;
}

/// 一次写入可能等两个 task，整次写入以 `timeout + task_timeout` 为界。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEARCH_MEILISEARCH_URL, KXED_TEST_SEARCH_MEILISEARCH_KEY and docker"]
async fn meilisearch_answers_unavailable_while_stopped_or_paused_and_recovers() {
    let dedicated = Dedicated::of("kxed-test-meili");
    let url = dedicated.url(&env("KXED_TEST_SEARCH_MEILISEARCH_URL"));
    let engine = MeilisearchEngine::new(
        &url,
        &env("KXED_TEST_SEARCH_MEILISEARCH_KEY"),
        CLIENT_TIMEOUT,
    )
    .unwrap()
    .with_task_timeout(CLIENT_TIMEOUT);
    survives_outages(&dedicated, &engine, CLIENT_TIMEOUT * 2).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL, KXED_TEST_SEARCH_TYPESENSE_KEY and docker"]
async fn typesense_answers_unavailable_while_stopped_or_paused_and_recovers() {
    let dedicated = Dedicated::of("kxed-test-typesense");
    let url = dedicated.url(&env("KXED_TEST_SEARCH_TYPESENSE_URL"));
    let engine =
        TypesenseEngine::new(&url, &env("KXED_TEST_SEARCH_TYPESENSE_KEY"), CLIENT_TIMEOUT).unwrap();
    survives_outages(&dedicated, &engine, CLIENT_TIMEOUT).await;
}
