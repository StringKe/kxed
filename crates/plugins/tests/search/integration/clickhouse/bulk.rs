use crate::clickhouse::{DOCS, document, isolated, prepared, schema, write};
use kxed_plugins::analytics::{AnalyticsEngine, AnalyticsQuery, Metric};
use kxed_plugins::search::{
    Filter, IndexOperation, OperationOutcome, Scope, SearchEngine, SearchRequest, Total,
};
use serde_json::json;

fn ops(version: u64) -> Vec<IndexOperation> {
    let keys = (0..2_500).map(|n| format!("k{n}"));
    keys.chain(["a'b\\c\td".to_owned()])
        .map(|key| IndexOperation::Upsert {
            key,
            version,
            document: document("bulk", "2026-09-28T00:00:00Z"),
        })
        .collect()
}

/// 一次写入 2501 个不同 key：版本预查按数组参数匹配到每个已存 key，含引号、反斜杠与制表符的 key 也不例外。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL pointing to an isolated ClickHouse server"]
async fn large_batches_look_up_every_stored_version() {
    isolated(|prefix| async move {
        let engine = prepared(&prefix, &[DOCS]).await;
        let applied = write(&engine, DOCS, ops(2)).await;
        assert!(
            applied
                .iter()
                .all(|outcome| *outcome == OperationOutcome::Applied)
        );
        let stale = write(&engine, DOCS, ops(1)).await;
        assert_eq!(stale.len(), 2_501);
        assert!(
            stale
                .iter()
                .all(|outcome| *outcome == OperationOutcome::Ignored)
        );

        let count = AnalyticsQuery::new(schema(DOCS), Scope::global()).metric(Metric::Count);
        assert_eq!(engine.analyze(&count).await.unwrap().rows, [[json!(2_501)]]);
        let tenants = Filter::any_of("tenant_id", 0..1_000);
        let request = SearchRequest::new(Scope::global()).filter(tenants);
        let hits = engine.search(&schema(DOCS), &request).await.unwrap();
        assert_eq!(hits.total, Total::Exact(2_501));
    })
    .await;
}
