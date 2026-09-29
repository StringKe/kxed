use kxed_plugin_seaorm::sea_orm::DbErr;
use std::fmt;

/// 搜索调用的稳定错误类别。消息只由本 crate 构造，不携带连接串、SQL 或引擎原始回包。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SearchError {
    /// 引擎或回表数据库暂时不可达；调用方可重试，不影响进程 readiness。
    Unavailable,
    InvalidRequest(String),
    Unsupported(String),
    Engine(String),
}

impl SearchError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidRequest(message.into())
    }

    pub(crate) fn unsupported(message: impl Into<String>) -> Self {
        Self::Unsupported(message.into())
    }

    /// `DbErr` 的 Display 可能带连接串或 SQL，日志与返回值都只保留类别。
    pub(crate) fn database(operation: &'static str, error: &DbErr) -> Self {
        let kind = match error {
            DbErr::ConnectionAcquire(_) | DbErr::Conn(_) => "unavailable",
            DbErr::Exec(_) | DbErr::Query(_) => "query",
            _ => "other",
        };
        tracing::warn!(kind, operation, "search database call failed");
        if kind == "unavailable" {
            Self::Unavailable
        } else {
            Self::Engine(format!("{operation} failed"))
        }
    }
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("search engine is unavailable"),
            Self::InvalidRequest(message) => write!(f, "invalid search request: {message}"),
            Self::Unsupported(message) => write!(f, "unsupported by the search engine: {message}"),
            Self::Engine(message) => write!(f, "search engine error: {message}"),
        }
    }
}

impl std::error::Error for SearchError {}
