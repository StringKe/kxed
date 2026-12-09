use super::support::{tenant, Article, Fixture, Kind, TABLE};
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::seaorm::SqlDialect;
use kxed_plugins::analytics::{
    AnalyticsQuery, AnalyticsRows, ColumnRole, Comparison, Dimension, Interval, Metric, RawQuery,
};
use kxed_plugins::search::{Filter, Scope, SearchError, SearchLimits, Searchable, SortOrder};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const WRITER: &str = "kxed_search_bump_views";
/// 被测合同的唯一可观测结果就是耗时：截断调用与服务端产出一亿行都没有声明期限，上界远小于产出一亿行的耗时。
const LIMITED_CALL: Duration = Duration::from_secs(2);

fn query(scope: Scope) -> AnalyticsQuery {
    AnalyticsQuery::new(Article::schema(), scope)
}

async fn rows(fixture: &Fixture, query: AnalyticsQuery) -> AnalyticsRows {
    fixture.search.analyze(query).await.unwrap()
}

fn values(rows: &AnalyticsRows) -> Value {
    json!(rows.rows)
}

pub async fn groups_count_rows(fixture: &Fixture) {
    let result = rows(
        fixture,
        query(tenant(1))
            .group_by(Dimension::field("status"))
            .metric(Metric::Count),
    )
    .await;
    let names: Vec<(&str, ColumnRole)> = result
        .columns
        .iter()
        .map(|column| (column.name.as_str(), column.role))
        .collect();
    assert_eq!(
        names,
        [
            ("status", ColumnRole::Dimension),
            ("count", ColumnRole::Metric)
        ]
    );
    assert_eq!(values(&result), json!([["draft", 1], ["published", 3]]));
    assert!(!result.truncated);
    assert_eq!(result.value(1, "count"), Some(&json!(3)));
}

/// 截断发生在按查询排序之后：默认按维度升序取前 N，按计数降序时取计数最多的 N 个。
pub async fn grouped_counts_truncate_after_ordering(fixture: &Fixture) {
    let grouped = query(tenant(1))
        .group_by(Dimension::field("status"))
        .metric(Metric::Count);
    let first = rows(fixture, grouped.clone().limit(1)).await;
    assert_eq!(values(&first), json!([["draft", 1]]));
    assert!(first.truncated);
    let top = rows(fixture, grouped.order_by("count", SortOrder::Desc).limit(1)).await;
    assert_eq!(values(&top), json!([["published", 3]]));
    assert!(top.truncated);
}

pub async fn counts_distinct_values(fixture: &Fixture) {
    let result = rows(
        fixture,
        query(Scope::global()).metric(Metric::CountDistinct("tenant_id".to_owned())),
    )
    .await;
    assert_eq!(values(&result), json!([[2]]));
    let per_tenant = rows(
        fixture,
        query(tenant(1)).metric(Metric::CountDistinct("status".to_owned())),
    )
    .await;
    assert_eq!(values(&per_tenant), json!([[2]]));
}

pub async fn sums_and_averages_numbers(fixture: &Fixture) {
    let result = rows(
        fixture,
        query(tenant(1))
            .metric(Metric::Sum("views".to_owned()))
            .metric(Metric::Avg("views".to_owned()))
            .metric(Metric::Min("views".to_owned()))
            .metric(Metric::Max("views".to_owned())),
    )
    .await;
    assert_eq!(values(&result), json!([[110.0, 27.5, 10.0, 50.0]]));
}

/// id 1 在 UTC 午夜前 30 分钟，id 2 在午夜后 10 分钟，必须落在不同的日桶；2026-09-27 是周日。
pub async fn time_buckets_split_at_utc_boundaries(fixture: &Fixture) {
    let days = rows(
        fixture,
        query(tenant(1))
            .group_by(Dimension::time("published_at", Interval::Day))
            .metric(Metric::Count),
    )
    .await;
    assert_eq!(days.columns[0].name, "published_at_day");
    assert_eq!(
        values(&days),
        json!([
            ["2026-09-27T00:00:00Z", 1],
            ["2026-09-28T00:00:00Z", 2],
            ["2026-09-29T00:00:00Z", 1]
        ])
    );
    let weeks = rows(
        fixture,
        query(tenant(1))
            .group_by(Dimension::time("published_at", Interval::Week))
            .metric(Metric::Count),
    )
    .await;
    assert_eq!(
        values(&weeks),
        json!([["2026-09-21T00:00:00Z", 1], ["2026-09-28T00:00:00Z", 3]])
    );
    let hours = rows(
        fixture,
        query(tenant(1))
            .filter(Filter::eq("status", "draft"))
            .group_by(Dimension::time("published_at", Interval::Hour))
            .group_by(Dimension::time("published_at", Interval::Month))
            .metric(Metric::Count),
    )
    .await;
    assert_eq!(
        values(&hours),
        json!([["2026-09-28T00:00:00Z", "2026-09-01T00:00:00Z", 1]])
    );
}

pub async fn having_filters_groups(fixture: &Fixture) {
    let result = rows(
        fixture,
        query(tenant(1))
            .group_by(Dimension::field("status"))
            .metric(Metric::Count)
            .having(Metric::Count, Comparison::Gte, 2.0),
    )
    .await;
    assert_eq!(values(&result), json!([["published", 3]]));
}

pub async fn order_and_limit_truncate(fixture: &Fixture) {
    let top = query(tenant(1))
        .group_by(Dimension::field("status"))
        .metric(Metric::Sum("views".to_owned()))
        .order_by("sum_views", SortOrder::Desc);
    let first = rows(fixture, top.clone().limit(1)).await;
    assert_eq!(values(&first), json!([["published", 90.0]]));
    assert!(first.truncated);
    let all = rows(fixture, top.limit(2)).await;
    assert_eq!(values(&all), json!([["published", 90.0], ["draft", 20.0]]));
    assert!(!all.truncated);
}

pub async fn scope_is_required_and_applied(fixture: &Fixture) {
    let other = rows(fixture, query(tenant(2)).metric(Metric::Count)).await;
    assert_eq!(values(&other), json!([[1]]));
    for invalid in [
        query(Scope::filters(Vec::new())).metric(Metric::Count),
        query(Scope::tenant("title", "Rust")).metric(Metric::Count),
        query(tenant(1)),
        query(tenant(1)).metric(Metric::Sum("title".to_owned())),
        query(tenant(1))
            .metric(Metric::Count)
            .order_by("views", SortOrder::Asc),
        query(tenant(1))
            .group_by(Dimension::field("status"))
            .having(Metric::Count, Comparison::Gt, 1.0),
        query(tenant(1)).metric(Metric::Count).limit(0),
    ] {
        let error = fixture.search.analyze(invalid).await.unwrap_err();
        assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");
    }
}

pub async fn empty_sources_return_empty_groups(fixture: &Fixture) {
    let grouped = rows(
        fixture,
        query(tenant(99))
            .group_by(Dimension::field("status"))
            .metric(Metric::Count),
    )
    .await;
    assert!(grouped.rows.is_empty());
    assert!(!grouped.truncated);
    let totals = rows(
        fixture,
        query(tenant(99))
            .metric(Metric::Count)
            .metric(Metric::Sum("views".to_owned())),
    )
    .await;
    assert_eq!(values(&totals), json!([[0, null]]));
}

/// 语句没写 `LIMIT` 时只取回 `limit` 行并置 `truncated`。
pub async fn raw_rows_stop_at_the_limit(fixture: &Fixture) {
    if !fixture.search.capabilities().raw_sql {
        return;
    }
    let result = fixture
        .search
        .raw(RawQuery::new(fixture.raw_series_sql()).limit(3))
        .await
        .unwrap();
    assert_eq!(values(&result), json!([[1], [2], [3]]));
    assert!(result.truncated);
}

/// 一亿行的结果集上 `limit` 约束调用耗时：调用不等服务端产出或传完其余行。
pub async fn raw_limit_bounds_the_call_on_a_large_result(fixture: &Fixture) {
    if !fixture.search.capabilities().raw_sql {
        return;
    }
    let digits = "(SELECT 0 AS n UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9)";
    let joins: Vec<String> = (2..=8)
        .map(|i| format!("CROSS JOIN {digits} d{i}"))
        .collect();
    let sql = format!("SELECT d1.n FROM {digits} d1 {}", joins.join(" "));
    let started = Instant::now();
    let result = fixture
        .search
        .raw(RawQuery::new(sql).limit(10))
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert!(elapsed < LIMITED_CALL, "{elapsed:?}");
    assert_eq!(result.rows.len(), 10);
    assert!(result.truncated);
}

/// 夹具使用默认 `max_rows`（10000）：恰好等于上限被接受，加 1 被拒。
pub async fn analytics_and_raw_limits_are_capped(fixture: &Fixture) {
    let max_rows = SearchLimits::default().max_rows;
    let grouped = query(tenant(1))
        .group_by(Dimension::field("status"))
        .metric(Metric::Count);
    let accepted = rows(fixture, grouped.clone().limit(max_rows)).await;
    assert!(!accepted.truncated);
    let error = fixture
        .search
        .analyze(grouped.limit(max_rows + 1))
        .await
        .unwrap_err();
    assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");

    if !fixture.search.capabilities().raw_sql {
        return;
    }
    let accepted = fixture
        .search
        .raw(RawQuery::new(fixture.raw_series_sql()).limit(max_rows))
        .await
        .unwrap();
    assert_eq!(accepted.rows.len(), 900);
    assert!(!accepted.truncated);
    let error = fixture
        .search
        .raw(RawQuery::new(fixture.raw_series_sql()).limit(max_rows + 1))
        .await
        .unwrap_err();
    assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");
}

/// 原生 SQL 只接受单条只读语句；不支持原生 SQL 的引擎返回 `Unsupported`。
pub async fn raw_sql_is_read_only(fixture: &Fixture) {
    let writes = [
        format!("INSERT INTO {TABLE} (id) VALUES (9)"),
        format!("DELETE FROM {TABLE}"),
        format!("UPDATE {TABLE} SET views = 0"),
        format!("SELECT 1; DELETE FROM {TABLE}"),
        format!("WITH gone AS (DELETE FROM {TABLE} RETURNING id) SELECT * FROM gone"),
        format!("SELECT * FROM {TABLE} FOR UPDATE"),
        format!("DROP TABLE {TABLE}"),
    ];
    for sql in writes {
        let error = fixture.search.raw(RawQuery::new(sql)).await.unwrap_err();
        if fixture.search.capabilities().raw_sql {
            assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");
        } else {
            assert!(matches!(error, SearchError::Unsupported(_)), "{error}");
        }
    }
    if !fixture.search.capabilities().raw_sql {
        return;
    }
    let sql = fixture.raw_status_sql();
    let result = fixture
        .search
        .raw(RawQuery::new(sql).bind(1_i64).limit(1))
        .await
        .unwrap();
    let names: Vec<&str> = result.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["status", "total"]);
    assert!(result.columns.iter().all(|c| c.role == ColumnRole::Raw));
    assert_eq!(values(&result), json!([["draft", 1]]));
    assert!(result.truncated);
}

/// 词法检查放过的写库函数在 PostgreSQL 与 MySQL 的只读事务里被拒，按请求错误返回，不是可重试的不可用。
pub async fn raw_writes_rejected_by_the_read_only_transaction_are_invalid(fixture: &Fixture) {
    let create = match fixture.kind {
        Kind::Database(SqlDialect::Postgres) => format!(
            "CREATE OR REPLACE FUNCTION {WRITER}() RETURNS integer LANGUAGE sql AS $$ UPDATE {TABLE} SET views = views + 1 RETURNING 1 $$"
        ),
        Kind::Database(SqlDialect::MySql) => format!(
            "CREATE FUNCTION {WRITER}() RETURNS BIGINT DETERMINISTIC MODIFIES SQL DATA BEGIN UPDATE {TABLE} SET views = views + 1; RETURN 1; END"
        ),
        _ => return,
    };
    let drop = format!("DROP FUNCTION IF EXISTS {WRITER}");
    fixture.db.execute_unprepared(&drop).await.unwrap();
    fixture.db.execute_unprepared(&create).await.unwrap();
    let sql = format!("SELECT {WRITER}() AS bumped");
    let error = fixture.search.raw(RawQuery::new(sql)).await.unwrap_err();
    fixture.db.execute_unprepared(&drop).await.unwrap();
    assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");
}
