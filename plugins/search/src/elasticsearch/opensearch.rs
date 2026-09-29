use super::{Cluster, Flavor, OpenSearchOptions};
use crate::SearchError;

/// OpenSearch 2.x/3.x。检索、写入、聚合与别名与 Elasticsearch 共用实现，
/// 原生 SQL 走 SQL plugin 的 `_plugins/_sql`。
pub struct OpenSearchEngine(Cluster);

impl OpenSearchEngine {
    /// `url` 可带 `user:password@`，会被移到 Basic 认证头；`options.auth` 优先。
    pub fn new(url: &str, options: OpenSearchOptions) -> Result<Self, SearchError> {
        Cluster::new(Flavor::OpenSearch, url, options).map(Self)
    }
}

super::delegate_engine!(OpenSearchEngine);
