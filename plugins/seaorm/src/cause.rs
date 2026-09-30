use sea_orm::{ConnAcquireErr, DbErr, RuntimeErr};

/// 返回给调用方的错误只有稳定类别，排障需要的原因只进日志。`DbErr` 的 Display 可能带连接串
/// （例如未编译 driver 的报错），所以日志只写错误类别、数据库错误码与 IO/TLS 的系统描述。
pub(crate) fn warn(message: &'static str, error: &DbErr) {
    let cause = ErrorCause::of(error);
    tracing::warn!(
        kind = cause.kind,
        code = cause.code.as_deref(),
        detail = cause.detail.as_deref(),
        "{message}"
    );
}

pub(crate) fn debug(message: &'static str, error: &DbErr) {
    let cause = ErrorCause::of(error);
    tracing::debug!(
        kind = cause.kind,
        code = cause.code.as_deref(),
        detail = cause.detail.as_deref(),
        "{message}"
    );
}

/// 可写入日志的 `DbErr` 原因，不含连接串与 SQL。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorCause {
    pub kind: &'static str,
    /// 数据库返回的错误码，或 IO 错误的 `ErrorKind`。
    pub code: Option<String>,
    pub detail: Option<String>,
    /// 故障在连接层：取不到连接、建连失败，或连接在语句执行中断开、协议错乱、池已关闭。
    /// SeaORM 把执行期的这类 sqlx 错误包成 `Query`/`Exec`，调用方应按暂时不可用处理，而不是语句错误。
    pub connection: bool,
}

impl ErrorCause {
    pub fn of(error: &DbErr) -> Self {
        let mut cause = match error {
            DbErr::ConnectionAcquire(ConnAcquireErr::Timeout) => Self::kind("pool_timeout"),
            DbErr::ConnectionAcquire(ConnAcquireErr::ConnectionClosed) => Self::kind("pool_closed"),
            DbErr::Conn(error) | DbErr::Exec(error) | DbErr::Query(error) => Self::runtime(error),
            _ => Self::kind("other"),
        };
        cause.connection = matches!(error, DbErr::ConnectionAcquire(_) | DbErr::Conn(_))
            || matches!(
                cause.kind,
                "io" | "tls" | "protocol" | "pool_timeout" | "pool_closed" | "worker_crashed"
            );
        cause
    }

    fn kind(kind: &'static str) -> Self {
        Self {
            kind,
            code: None,
            detail: None,
            connection: false,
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
                code: error.code().map(|code| code.into_owned()),
                ..Self::kind("database")
            },
            SqlxError::Io(error) => Self {
                code: Some(format!("{:?}", error.kind())),
                detail: Some(error.to_string()),
                ..Self::kind("io")
            },
            SqlxError::Tls(error) => Self {
                detail: Some(error.to_string()),
                ..Self::kind("tls")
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
