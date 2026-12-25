//! OLAP 与数据湖分析层：提供类型化多维聚合查询 DSL（`AnalyticsQuery`）、只读原生 SQL 校验及 ClickHouse、TiDB Cloud Lake 列式引擎。

#[cfg(feature = "analytics-clickhouse")]
mod clickhouse;
mod engine;
pub(crate) mod guard;
#[cfg(feature = "analytics-lake")]
pub(crate) mod lake;
mod query;
mod rows;

#[cfg(feature = "analytics-clickhouse")]
#[cfg_attr(docsrs, doc(cfg(feature = "analytics-clickhouse")))]
pub use clickhouse::{ClickHouseConfig, ClickHouseEngine, ClickHouseOptions};
pub use engine::AnalyticsEngine;
#[cfg(feature = "analytics-lake")]
#[cfg_attr(docsrs, doc(cfg(feature = "analytics-lake")))]
pub use lake::{
    DEFAULT_LAKE_QUERY_TIMEOUT, LakeConfig, LakeEngine, LakeTable, MAX_LAKE_QUERY_TIMEOUT,
    TextMatch, TextMatchSetting,
};
pub use query::{
    AnalyticsOrder, AnalyticsQuery, Comparison, DEFAULT_ANALYTICS_ROWS, Dimension, Having,
    Interval, MAX_ANALYTICS_ROWS, Metric,
};
pub use rows::{AnalyticsRows, ColumnMeta, ColumnRole, RawQuery};
