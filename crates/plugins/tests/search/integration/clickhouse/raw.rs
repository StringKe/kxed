use super::{document, isolated, op, prepared, schema, write, DOCS};
use kxed_plugins::analytics::{
    AnalyticsEngine, AnalyticsQuery, Dimension, Interval, Metric, RawQuery,
};
use kxed_plugins::search::{
    Filter, FilterValue, IndexOperation, Scope, SearchEngine, SearchError, SearchRequest,
};
use serde_json::json;
use std::ops::Bound;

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
        // 词法预检放行后由服务端 `readonly=1` 拦截的语句：修改设置与需要临时表权限的表函数。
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
