use crate::log_gate::LogGate;
use kxed_plugin_seaorm::sea_orm::DbErr;
use kxed_plugin_seaorm::ErrorCause;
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

    /// `DbErr` 的 Display 可能带连接串或 SQL，日志与返回值都只保留类别。执行期断连被 SeaORM
    /// 包成 `Query`/`Exec`，按连接层故障归为 `Unavailable`，relay 不因数据库抖动消耗重试次数。
    pub(crate) fn database(operation: &'static str, error: &DbErr) -> Self {
        static GATE: LogGate = LogGate::new();
        let cause = ErrorCause::of(error);
        if let Some(suppressed) = GATE.admit() {
            tracing::warn!(
                kind = cause.kind,
                code = cause.code.as_deref(),
                detail = cause.detail.as_deref(),
                connection = cause.connection,
                operation,
                suppressed,
                "search database call failed"
            );
        }
        if cause.connection {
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

#[cfg(test)]
mod tests {
    use super::SearchError;
    use kxed_plugin_seaorm::sea_orm::{sqlx, ConnAcquireErr, DbErr, RuntimeErr};
    use std::sync::Arc;

    fn sqlx_query(error: sqlx::Error) -> DbErr {
        DbErr::Query(RuntimeErr::SqlxError(Arc::new(error)))
    }

    #[test]
    fn connection_failures_during_a_query_are_unavailable() {
        let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        let exec = DbErr::Exec(RuntimeErr::SqlxError(Arc::new(sqlx::Error::PoolClosed)));
        for error in [
            sqlx_query(sqlx::Error::Io(reset)),
            sqlx_query(sqlx::Error::Protocol("unexpected message".to_owned())),
            sqlx_query(sqlx::Error::PoolTimedOut),
            sqlx_query(sqlx::Error::WorkerCrashed),
            exec,
            DbErr::ConnectionAcquire(ConnAcquireErr::Timeout),
        ] {
            let classified = SearchError::database("test", &error);
            assert_eq!(classified, SearchError::Unavailable, "{error:?}");
        }
    }

    #[test]
    fn statement_failures_stay_engine_errors() {
        for error in [
            sqlx_query(sqlx::Error::RowNotFound),
            sqlx_query(sqlx::Error::ColumnNotFound("title".to_owned())),
            DbErr::Query(RuntimeErr::Internal("bad statement".to_owned())),
            DbErr::RecordNotFound("item".to_owned()),
        ] {
            let classified = SearchError::database("test", &error);
            assert_eq!(
                classified,
                SearchError::Engine("test failed".to_owned()),
                "{error:?}"
            );
        }
    }
}
