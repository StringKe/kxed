# 聚合查询与数据湖

按天汇总订单时，用 `AnalyticsQuery` 声明维度和指标。已有报表 SQL 时用 `RawQuery`。按关键词查订单见[全文检索](SEARCH.md)。

## 快速接入

`analytics` 需要当前源码。下例假设应用与 `kxed` 仓库在同一父目录，路径和本地补丁见[源码接入](../../../docs/how-to/UPGRADING.md#在独立项目试用当前源码)。

```toml
[dependencies]
kxed = { path = "../kxed/crates/kxed", features = [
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

结果按 UTC 日分组。时间列名为 `created_at_day`，值为该日开始时刻的 RFC 3339 文本。用 `rows.value(0, "count")` 和 `rows.value(0, "sum_amount")` 读取首行订单数和总金额。`rows.rows.len()` 表示返回的分组数。要按营业日出报表，先确认业务时区和 UTC 的边界。

查询返回 400 时，按[校验逻辑](../src/analytics/query.rs)检查以下条件。

- 至少选一个维度或指标。时间分组支持 `Minute`、`Hour`、`Day`、`Week`、`Month`，参与分组和计算的源字段均需声明可聚合。
- 输出列名不能重复。`having` 只能引用已经选中的指标，`order_by` 要填结果列名，例如 `sum_amount`。
- `limit` 至少为 1，不能超过 `search.analytics.max_rows`。配置默认 10,000，框架上限为 100,000。

## 聚合结果与只读 SQL

| 要做的事 | 接口 |
| --- | --- |
| 按列或时间分组 | `Dimension::Field`、`Dimension::TimeBucket` |
| 计数、去重计数 | `Metric::Count`、`CountDistinct` |
| 汇总数值 | `Sum`、`Avg`、`Min`、`Max` |
| 筛选分组、排序 | `Having` 和 `Comparison`、`AnalyticsOrder` |
| 识别列和截断 | `AnalyticsRows.columns` 中的 `ColumnMeta`、`ColumnRole`，以及 `truncated` |

执行[原生只读 SQL](SEARCH.md#原生只读-sql) 时，应用负责写明租户条件。下面在 SQLite 中用 `RawQuery::bind` 绑定已认证租户，PostgreSQL 将占位符换为 `$1`。

<!-- 不编译：沿用上文的 ctx、tenant 和应用的 orders 表 -->
```rust,ignore
use kxed::plugins::analytics::RawQuery;

let query = RawQuery::new("SELECT COUNT(*) AS total FROM orders WHERE tenant_id = ?")
    .bind(tenant.as_str())
    .limit(1);
let rows = ctx.search()?.raw(query).await?;
```

返回行数的限制不能控制扫描量。处理分组结果时检查 `truncated`，截断后先缩小查询范围，再计算整份报表。原生 SQL 入口只接受应用维护的语句，数据库使用只读账号。

按数据源选[配置](SEARCH.md#config)。

- 关系库启用 `analytics`，默认复用业务连接。只读副本填 `search.analytics.url`。
- ClickHouse 启用 `analytics-clickhouse`，设 `search.engine = "clickhouse"`。`ReplacingMergeTree(_version, _deleted)` 配合 `FINAL` 去重，换表用 `EXCHANGE TABLES`。
- TiDB Cloud Lake 启用 `analytics-lake`，填 `search.lake.url`。额外注入的 `Search<LakeEngine>` 只提供检索与分析。

### 从同一进程查询 Lake

把应用主引擎留在 `search.engine`。数据湖连接单独使用 `lake://<用户>:<密码>@<地址>:443/<数据库>?warehouse=<仓库>` 格式，默认 HTTPS。通过配置的密钥来源提供完整连接串，凭据中的特殊字符需做 URL 编码。可选参数由 [DSN 解析器](../src/analytics/lake/dsn.rs) 校验，未知参数会报错。

<!-- 不编译：需要 analytics-lake 和已配置的 Lake 连接，query 为上文的 AnalyticsQuery -->
```rust,ignore
use kxed::plugins::analytics::LakeEngine;
use kxed::plugins::search::Search;

let lake = ctx.require_state::<Search<LakeEngine>>()?;
let rows = lake.analyze(query).await?;
```

`ctx.search()?` 仍用主引擎。取不到 Lake 句柄时先检查特性、连接串和 `SearchPlugin` 注册。查询默认总期限为 30 秒，见 [Lake 配置](SEARCH.md#config)。
