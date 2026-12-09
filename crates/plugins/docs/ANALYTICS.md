# 分析与数据湖引擎

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

提供类型化多维聚合查询（`AnalyticsQuery`、`AnalyticsRows`）、原生只读 SQL 防护（`RawQuery`）以及列式分析与只读数据湖引擎（`ClickHouseEngine`、`LakeEngine`）。该模块建立在 [检索插件（`search`）](SEARCH.md) 之上，按需开启，避免纯全文检索应用拉入 OLAP 引擎代码。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `analytics` 特性（需接入 ClickHouse 或 TiDB Cloud Lake 时改开 `analytics-clickhouse`、`analytics-lake`；独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["analytics-clickhouse", "seaorm-sqlite"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "seaorm-sqlite",
    "analytics-clickhouse",
] }
```

开启 `analytics` 后，经 `SearchPlugin` 注入的 `Search` 句柄自动获得 `analyze` 与 `raw` 方法，可直接面向 `AnalyticsQuery` 或 `RawQuery` 执行多维统计：

<!-- 不编译：应用侧经 kxed 主包执行分析查询示例，order 实体由应用定义 -->
```rust,ignore
use kxed::plugins::analytics::{AnalyticsQuery, Dimension, Interval, Metric};
use kxed::plugins::search::{Scope, Searchable};
use kxed::prelude::*;

#[query(name = "orders.daily_gmv", get = "/api/orders/daily-gmv")]
pub async fn daily_gmv(ctx: &AppCtx, tenant: CurrentTenant) -> Result<usize, AppErr> {
    let scope = Scope::tenant("tenant_id", tenant.as_str());
    let query = AnalyticsQuery::new(order::Entity::schema(), scope)
        .group_by(Dimension::time("created_at", Interval::Day))
        .metric(Metric::Count)
        .metric(Metric::Sum("amount".into()));
    let rows = ctx.search()?.analyze(query).await?;
    Ok(rows.rows.len())
}
```

## 核心能力

- **类型化聚合 DSL**：通过 `AnalyticsQuery` 组合维度（`Dimension::Field`、UTC 时间分桶 `Dimension::TimeBucket`）、指标（`Metric::Count`、`CountDistinct`、`Sum`、`Avg`、`Min`、`Max`）、分组过滤（`Having` / `Comparison`）与输出排序（`AnalyticsOrder`），结果以 `AnalyticsRows`（附 `ColumnMeta` / `ColumnRole`）返回。
- **原生只读 SQL**：`RawQuery` 支持参数绑定与流式行数截断（上限 `MAX_ANALYTICS_ROWS`），内置词法只读白名单校验，防止写入语句穿透。
- **ClickHouse 列式引擎**：启用 `analytics-clickhouse` 后可在 `search.engine = "clickhouse"` 下运行，表结构采用 `ReplacingMergeTree(_version, _deleted)` 配合 `FINAL` 去重读取与 `EXCHANGE TABLES` 原子表互换。
- **TiDB Cloud Lake 只读引擎**：启用 `analytics-lake` 并配置 `search.lake.url` 后额外发布只读的 `Search<LakeEngine>`，仅实现检索与分析，编译期不提供索引写入方法。

详细配置键（`search.analytics.*`、`search.clickhouse.*`、`search.lake.*`）与引擎边界见 [检索插件手册](SEARCH.md#config)。
