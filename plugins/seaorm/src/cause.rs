use sea_orm::{ConnAcquireErr, DbErr, RuntimeErr};

/// 返回给调用方的错误只有稳定类别，排障需要的原因只进日志。`DbErr` 的 Display 可能带连接串
/// （例如未编译 driver 的报错），所以日志只写错误类别、数据库错误码与 IO/TLS 的系统描述。
pub(crate) fn warn(message: &'static str, error: &DbErr) {
    let cause = Cause::of(error);
    tracing::warn!(
        kind = cause.kind,
        code = cause.code.as_deref(),
        detail = cause.detail.as_deref(),
        "{message}"
    );
}

pub(crate) fn debug(message: &'static str, error: &DbErr) {
    let cause = Cause::of(error);
    tracing::debug!(
        kind = cause.kind,
        code = cause.code.as_deref(),
        detail = cause.detail.as_deref(),
        "{message}"
    );
}

struct Cause {
    kind: &'static str,
    code: Option<String>,
    detail: Option<String>,
}

impl Cause {
    fn of(error: &DbErr) -> Self {
        match error {
            DbErr::ConnectionAcquire(ConnAcquireErr::Timeout) => Self::kind("pool_timeout"),
            DbErr::ConnectionAcquire(ConnAcquireErr::ConnectionClosed) => Self::kind("pool_closed"),
            DbErr::Conn(error) | DbErr::Exec(error) | DbErr::Query(error) => Self::runtime(error),
            _ => Self::kind("other"),
        }
    }

    fn kind(kind: &'static str) -> Self {
        Self {
            kind,
            code: None,
            detail: None,
        }
    }

    fn runtime(error: &RuntimeErr) -> Self {
        #[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
        if let RuntimeErr::SqlxError(error) = error {
            return Self::sqlx(error);
        }
        Self::kind(if matches!(error, RuntimeErr::Internal(_)) {
            "internal"
        } else {
            "driver"
        })
    }

    #[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
    fn sqlx(error: &sea_orm::SqlxError) -> Self {
        use sea_orm::SqlxError;
        match error {
            SqlxError::Database(error) => Self {
                kind: "database",
                code: error.code().map(|code| code.into_owned()),
                detail: None,
            },
            SqlxError::Io(error) => Self {
                kind: "io",
                code: Some(format!("{:?}", error.kind())),
                detail: Some(error.to_string()),
            },
            SqlxError::Tls(error) => Self {
                kind: "tls",
                code: None,
                detail: Some(error.to_string()),
            },
            SqlxError::Configuration(_) => Self::kind("configuration"),
            SqlxError::Protocol(_) => Self::kind("protocol"),
            SqlxError::PoolTimedOut => Self::kind("pool_timeout"),
            SqlxError::PoolClosed => Self::kind("pool_closed"),
            SqlxError::WorkerCrashed => Self::kind("worker_crashed"),
            _ => Self::kind("driver"),
        }
    }
}
