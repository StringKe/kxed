# 聚合查询与数据湖

按天汇总订单时，用 `AnalyticsQuery` 声明维度和指标。已有报表 SQL 时用 `RawQuery`。按关键词查订单见[全文检索](SEARCH.md)。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "seaorm-sqlite",
    "analytics",
] }
```

注册 [SearchPlugin](SEARCH.md#快速接入)，为订单实体实现 `Searchable`。将 `created_at` 声明为可分组的时间字段，`amount` 声明为可聚合的数值字段。

<!-- 不编译：应用侧经 kxed 主包执行分析查询示例，order 实体由应用定义 -->
```rust,ignore
use kxed::plugins::analytics::{AnalyticsQuery, AnalyticsRows, Dimension, Interval, Metric};
use kxed::plugins::search::{Scope, Searchable};
use kxed::prelude::*;

pub async fn daily_gmv(ctx: &AppCtx, tenant: CurrentTenant) -> Result<AnalyticsRows, AppErr> {
    let scope = Scope::tenant("tenant_id", tenant.as_str());
    let query = AnalyticsQuery::new(order::Entity::schema(), scope)
        .group_by(Dimension::time("created_at", Interval::Day))
        .metric(Metric::Count)
        .metric(Metric::Sum("amount".into()));
    ctx.search()?.analyze(query).await.map_err(Into::into)
}
```

结果每个 UTC 日一行。用 `rows.value(0, "count")` 和 `rows.value(0, "sum_amount")` 读取首行订单数和总金额。`rows.rows.len()` 只表示分组数。

## 聚合结果与只读 SQL

| 要做的事 | 接口 |
| --- | --- |
| 按列或时间分组 | `Dimension::Field`、`Dimension::TimeBucket` |
| 计数、去重计数 | `Metric::Count`、`CountDistinct` |
| 汇总数值 | `Sum`、`Avg`、`Min`、`Max` |
| 筛选分组、排序 | `Having` 和 `Comparison`、`AnalyticsOrder` |
| 识别列和截断 | `AnalyticsRows.columns` 中的 `ColumnMeta`、`ColumnRole`，以及 `truncated` |

执行[原生只读 SQL](SEARCH.md#原生只读-sql) 时，在查询中写明租户条件，用 `RawQuery::bind` 绑定可信租户 ID。`MAX_ANALYTICS_ROWS` 限制返回行数，查询仍可能扫描整张表。

按数据源选[配置](SEARCH.md#config)。

- 关系库启用 `analytics`，默认复用业务连接。只读副本填 `search.analytics.url`。
- ClickHouse 启用 `analytics-clickhouse`，设 `search.engine = "clickhouse"`。`ReplacingMergeTree(_version, _deleted)` 配合 `FINAL` 去重，换表用 `EXCHANGE TABLES`。
- TiDB Cloud Lake 启用 `analytics-lake`，填 `search.lake.url`。额外注入的 `Search<LakeEngine>` 只提供检索与分析。
