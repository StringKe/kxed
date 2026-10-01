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
    /// 故障在连接层：取不到连接、建连失败、连接类错误码，或执行中断连、协议错乱、池已关闭，按暂时不可用处理。
    /// SeaORM 把执行期的这类 sqlx 错误包成 `Query`/`Exec`；执行期断连时语句可能已在服务端生效，
    /// 只有幂等操作可以直接重试，其余先核对结果。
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
        cause.connection = cause.connection
            || matches!(error, DbErr::ConnectionAcquire(_) | DbErr::Conn(_))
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
            SqlxError::Database(error) => {
                let code = error.code().map(|code| code.into_owned());
                Self {
                    connection: code.as_deref().is_some_and(connection_sqlstate)
                        || mysql_number(&**error).is_some_and(connection_number),
                    code,
                    ..Self::kind("database")
                }
            }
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

/// `08` 类是连接异常，PG `57P01`-`57P03` 是服务端关停或尚未接受连接；`25006` 是写到了只读节点，
/// 主备切换后重连即恢复。
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn connection_sqlstate(code: &str) -> bool {
    code.starts_with("08") || matches!(code, "57P01" | "57P02" | "57P03" | "25006")
}

/// MySQL 1053 是服务端关停，1290 与 1836 是只读节点拒绝写入；TiDB 9001、9002、9005 是 PD、TiKV 超时与
/// Region 不可用。它们的 SQLSTATE 只是通用的 `HY000`，只能按错误号识别。
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
pub(crate) fn connection_number(number: u16) -> bool {
    matches!(number, 1053 | 1290 | 1836 | 9001 | 9002 | 9005)
}

#[cfg(feature = "mysql")]
fn mysql_number(error: &(dyn sea_orm::sqlx::error::DatabaseError + 'static)) -> Option<u16> {
    error
        .try_downcast_ref::<sea_orm::sqlx::mysql::MySqlDatabaseError>()
        .map(|error| error.number())
}

#[cfg(all(not(feature = "mysql"), any(feature = "postgres", feature = "sqlite")))]
fn mysql_number(_: &(dyn sea_orm::sqlx::error::DatabaseError + 'static)) -> Option<u16> {
    None
}
