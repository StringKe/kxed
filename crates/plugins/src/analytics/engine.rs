use crate::analytics::{AnalyticsQuery, AnalyticsRows, RawQuery};
use crate::search::{Engine, SearchError};
use std::future::Future;

/// 分析面：不回表，直接返回聚合结果行。
pub trait AnalyticsEngine: Engine {
    fn analyze(
        &self,
        query: &AnalyticsQuery,
    ) -> impl Future<Output = Result<AnalyticsRows, SearchError>> + Send;

    /// 原生只读 SQL。租户条件完全由调用方写进 SQL，框架不追加 scope。
    fn raw(
        &self,
        _query: &RawQuery,
    ) -> impl Future<Output = Result<AnalyticsRows, SearchError>> + Send {
        std::future::ready(Err(SearchError::unsupported("raw SQL")))
    }
}
