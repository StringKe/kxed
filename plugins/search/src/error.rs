use crate::log_gate::LogGate;
use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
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

    /// `DbErr` 的 Display 可能带连接串或 SQL，日志与返回值都只保留类别。连接层故障与语句超时、锁等待、
    /// BUSY 这类暂时性错误都归为 `Unavailable`，relay 不因数据库抖动或慢盘消耗重试次数。
    pub(crate) fn database(operation: &'static str, error: &DbErr) -> Self {
        static GATE: LogGate = LogGate::new();
        let cause = ErrorCause::of(error);
        if let Some(suppressed) = GATE.admit() {
            tracing::warn!(
                kind = cause.kind,
                code = cause.code.as_deref(),
                detail = cause.detail.as_deref(),
                connection = cause.connection,
                transient = cause.transient,
                operation,
                suppressed,
                "search database call failed"
            );
        }
        if cause.connection || cause.transient {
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

impl CallFailure for SearchError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "search_unavailable",
            Self::InvalidRequest(_) => "search_invalid_request",
            Self::Unsupported(_) => "search_unsupported",
            Self::Engine(_) => "search_failed",
        }
    }

    /// 索引写入带版本、回表只读，不可达时原样重发是安全的。
    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable => FailureClass::NotExecuted,
            _ => FailureClass::Settled,
        }
    }
}

/// `InvalidRequest` 的说明给调用方改请求用；`Engine` 可能带引擎内部细节，响应体固定、原文只写日志。
impl From<SearchError> for AppErr {
    #[track_caller]
    fn from(error: SearchError) -> Self {
        match &error {
            SearchError::InvalidRequest(message) => {
                AppErr::new(StatusCode::BAD_REQUEST, message.clone())
                    .with_code(error.code())
                    .with_failure(&error)
            }
            SearchError::Engine(_) => AppErr::internal(&error)
                .with_code(error.code())
                .with_failure(&error),
            SearchError::Unsupported(_) => {
                call_failure_error_of(&error, StatusCode::NOT_IMPLEMENTED)
            }
            SearchError::Unavailable => {
                call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE)
            }
        }
    }
}

/// `Plugin::start` 里建索引直接 `?`；消息只由本 crate 构造，可以原样作为启动错误。
impl From<SearchError> for kxed_core::plugin::PluginError {
    fn from(error: SearchError) -> Self {
        error.to_string().into()
    }
}

#[cfg(test)]
mod tests {
    use super::SearchError;
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
    use kxed_plugin_seaorm::sea_orm::{sqlx, ConnAcquireErr, DbErr, RuntimeErr};
    use std::sync::Arc;

    fn sqlx_query(error: sqlx::Error) -> DbErr {
        DbErr::Query(RuntimeErr::SqlxError(Arc::new(error)))
    }

    fn coded(code: &'static str) -> DbErr {
        sqlx_query(sqlx::Error::Database(Box::new(Coded(code))))
    }

    /// 连接层故障、服务端关停与连接异常的 SQLSTATE，以及语句超时、锁等待、死锁与序列化冲突，
    /// 都按不可用退避，不消耗 relay 的 attempts。
    #[test]
    fn connection_failures_during_a_query_are_unavailable() {
        let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        let exec = DbErr::Exec(RuntimeErr::SqlxError(Arc::new(sqlx::Error::PoolClosed)));
        let mut errors = vec![
            sqlx_query(sqlx::Error::Io(reset)),
            sqlx_query(sqlx::Error::Protocol("unexpected message".to_owned())),
            sqlx_query(sqlx::Error::PoolTimedOut),
            sqlx_query(sqlx::Error::WorkerCrashed),
            exec,
            DbErr::ConnectionAcquire(ConnAcquireErr::Timeout),
        ];
        errors.extend(
            [
                "57P01", "08006", "08S01", "25006", "57014", "55P03", "40001", "40P01", "53100",
                "53200", "53400",
            ]
            .map(coded),
        );
        for error in errors {
            let classified = SearchError::database("test", &error);
            assert_eq!(classified, SearchError::Unavailable, "{error:?}");
        }
    }

    /// 服务端在执行中返回的错误包，只带 SQLSTATE。
    #[derive(Debug)]
    struct Coded(&'static str);

    impl std::fmt::Display for Coded {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "server error {}", self.0)
        }
    }

    impl std::error::Error for Coded {}

    impl sqlx::error::DatabaseError for Coded {
        fn message(&self) -> &str {
            "server error"
        }

        fn code(&self) -> Option<std::borrow::Cow<'_, str>> {
            Some(std::borrow::Cow::Borrowed(self.0))
        }

        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> sqlx::error::ErrorKind {
            sqlx::error::ErrorKind::Other
        }
    }

    #[test]
    fn search_errors_map_by_their_failure_class() {
        let invalid = AppErr::from(SearchError::invalid("limit must be between 1 and 1000"));
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_eq!(invalid.code(), Some("search_invalid_request"));
        assert_eq!(invalid.to_string(), "limit must be between 1 and 1000");
        assert_eq!(invalid.class(), FailureClass::Settled);

        let engine = SearchError::Engine("index users_v3 at 10.0.0.7 failed".to_owned());
        assert_eq!(engine.class(), FailureClass::Settled);
        assert!(!engine.may_have_executed());
        let engine = AppErr::from(engine);
        assert_eq!(engine.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(engine.code(), Some("search_failed"));
        assert_eq!(engine.to_string(), "internal error");
        assert_eq!(engine.class(), FailureClass::Settled);
        let handler = || -> Result<(), AppErr> { Err(SearchError::Engine("x".to_owned()))? };
        assert_eq!(handler().unwrap_err().class(), FailureClass::Settled);

        let unsupported = AppErr::from(SearchError::unsupported("alias swap"));
        assert_eq!(unsupported.status(), StatusCode::NOT_IMPLEMENTED);
        assert_eq!(unsupported.code(), Some("search_unsupported"));

        assert_eq!(SearchError::Unavailable.class(), FailureClass::NotExecuted);
        let unavailable = AppErr::from(SearchError::Unavailable);
        assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.code(), Some("search_unavailable"));
    }

    #[test]
    fn statement_failures_stay_engine_errors() {
        for error in [
            sqlx_query(sqlx::Error::RowNotFound),
            sqlx_query(sqlx::Error::ColumnNotFound("title".to_owned())),
            DbErr::Query(RuntimeErr::Internal("bad statement".to_owned())),
            DbErr::RecordNotFound("item".to_owned()),
            coded("23505"),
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
