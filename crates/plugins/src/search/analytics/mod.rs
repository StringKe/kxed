//! 分析查询的类型化 DSL 与结果形状，各引擎把它编译成自己的聚合语句。

pub(crate) mod guard;
mod query;
mod rows;

pub use query::{
    AnalyticsOrder, AnalyticsQuery, Comparison, Dimension, Having, Interval, Metric,
    DEFAULT_ANALYTICS_ROWS, MAX_ANALYTICS_ROWS,
};
pub use rows::{AnalyticsRows, ColumnMeta, ColumnRole, RawQuery};
