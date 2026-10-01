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
    /// 语句因超时、锁等待、死锁、序列化冲突、资源耗尽或 SQLite BUSY/LOCKED 被拒，连接仍可用，稍后重试同一语句可能成功。
    /// 与 `connection` 互相独立：探测池复查只看 `connection`。
    pub transient: bool,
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
            transient: false,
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
                let number = mysql_number(&**error);
                let transient = match sqlite_code(&**error) {
                    Some(code) => transient_sqlite(code),
                    None => {
                        code.as_deref().is_some_and(transient_sqlstate)
                            || number.is_some_and(transient_number)
                    }
                };
                Self {
                    connection: code.as_deref().is_some_and(connection_sqlstate)
                        || number.is_some_and(connection_number),
                    transient,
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

/// `08` 类是连接异常，PG `57P01`-`57P03` 是服务端关停或尚未接受连接，`57P05` 与 `25P03` 是空闲会话与
/// 空闲事务超时后服务端断开；`25006` 是写到了只读节点，主备切换后重连即恢复。
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn connection_sqlstate(code: &str) -> bool {
    code.starts_with("08")
        || matches!(
            code,
            "57P01" | "57P02" | "57P03" | "57P05" | "25P03" | "25006"
        )
}

/// MySQL 1053 是服务端关停，4031 是空闲超时后服务端断开，1290 与 1836 是只读节点拒绝写入；TiDB 9001、
/// 9002、9005 是 PD、TiKV 超时与 Region 不可用。它们的 SQLSTATE 只是通用的 `HY000`，只能按错误号识别。
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
pub(crate) fn connection_number(number: u16) -> bool {
    matches!(number, 1053 | 1290 | 1836 | 4031 | 9001 | 9002 | 9005)
}

/// PG `57014` 是语句被取消（含 `statement_timeout`），`55P03` 是 `lock_timeout`，`40001` 与 `40P01`
/// 是序列化冲突与死锁，`53100`、`53200`、`53400` 是磁盘满、内存不足与超出配置限制；MySQL 1213 的 SQLSTATE 同为 `40001`。
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
fn transient_sqlstate(code: &str) -> bool {
    matches!(
        code,
        "57014" | "55P03" | "40001" | "40P01" | "53100" | "53200" | "53400"
    )
}

/// MySQL 3024 是 `max_execution_time` 超时，1205 是锁等待超时，1213 是死锁，1317 是语句被中断，1038 与 1041 是
/// 排序与服务端内存不足；TiDB 9003 是 TiKV 繁忙，9004 是解锁超时，9007 是写冲突，8022 是事务重试失败，8028 是
/// 执行中 schema 变更，8175 与 8176 是超出 `tidb_mem_quota_query` 与实例内存上限。
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
pub(crate) fn transient_number(number: u16) -> bool {
    matches!(
        number,
        3024 | 1205 | 1213 | 1317 | 1038 | 1041 | 9003 | 9004 | 9007 | 8022 | 8028 | 8175 | 8176
    )
}

/// SQLite 扩展码：5、261、517、773 是 `SQLITE_BUSY` 族，6、262 是 `SQLITE_LOCKED` 族。
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]
pub(crate) fn transient_sqlite(code: i32) -> bool {
    matches!(code, 5 | 261 | 517 | 773 | 6 | 262)
}

/// `SqliteError::code()` 是十进制扩展码；只认真实的 SQLite 错误，避免与其他 backend 的错误码字符串混淆。
#[cfg(feature = "sqlite")]
fn sqlite_code(error: &(dyn sea_orm::sqlx::error::DatabaseError + 'static)) -> Option<i32> {
    use sea_orm::sqlx::error::DatabaseError;
    let error = error.try_downcast_ref::<sea_orm::sqlx::sqlite::SqliteError>()?;
    DatabaseError::code(error)?.parse().ok()
}

#[cfg(all(not(feature = "sqlite"), any(feature = "postgres", feature = "mysql")))]
fn sqlite_code(_: &(dyn sea_orm::sqlx::error::DatabaseError + 'static)) -> Option<i32> {
    None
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
