pub use kxed_plugins::analytics::{
    AnalyticsEngine, AnalyticsOrder, AnalyticsQuery, AnalyticsRows, ColumnMeta, ColumnRole,
    Comparison, Dimension, Having, Interval, Metric, RawQuery, DEFAULT_ANALYTICS_ROWS,
    MAX_ANALYTICS_ROWS,
};
#[cfg(feature = "analytics-clickhouse")]
#[cfg_attr(docsrs, doc(cfg(feature = "analytics-clickhouse")))]
pub use kxed_plugins::analytics::{ClickHouseConfig, ClickHouseEngine, ClickHouseOptions};
#[cfg(feature = "analytics-lake")]
#[cfg_attr(docsrs, doc(cfg(feature = "analytics-lake")))]
pub use kxed_plugins::analytics::{
    LakeConfig, LakeEngine, LakeTable, TextMatch, TextMatchSetting, DEFAULT_LAKE_QUERY_TIMEOUT,
    MAX_LAKE_QUERY_TIMEOUT,
};
