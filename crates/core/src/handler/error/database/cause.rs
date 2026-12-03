use sea_orm::sqlx::error::DatabaseError;
use sea_orm::{ConnAcquireErr, DbErr, RuntimeErr, SqlxError};

/// 可写入日志的 `DbErr` 原因，不含连接串与 SQL。只按错误码字符串判定，core 不跟随具体 driver feature。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorCause {
    pub kind: &'static str,
    /// 数据库返回的错误码（SQLSTATE 或 SQLite 扩展码），或 IO 错误的 `ErrorKind`。
    pub code: Option<String>,
    pub detail: Option<String>,
    /// 故障在连接层：取不到连接、建连失败、连接类错误码，或执行中断连、协议错乱、池已关闭。
    /// 执行期断连时语句可能已在服务端生效，只有幂等操作可以直接重试。
    pub connection: bool,
    /// 语句因超时、锁等待、死锁、序列化冲突、资源耗尽或 SQLite BUSY/LOCKED 被拒，连接仍可用。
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
        if let RuntimeErr::SqlxError(error) = error {
            return Self::sqlx(error);
        }
        Self::kind(if matches!(error, RuntimeErr::Internal(_)) {
            "internal"
        } else {
            "driver"
        })
    }

    fn sqlx(error: &SqlxError) -> Self {
        match error {
            SqlxError::Database(error) => Self::database(&**error),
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

    fn database(error: &dyn DatabaseError) -> Self {
        let code = error.code().map(|code| code.into_owned());
        let sqlite = code.as_deref().and_then(sqlite_code);
        let number = if sqlite.is_none() {
            mysql_number(error, code.as_deref())
        } else {
            None
        };
        let (transient, connection) = match sqlite {
            Some(code) => (is_transient_sqlite(code), false),
            None => (
                code.as_deref().is_some_and(is_transient_sqlstate)
                    || number.is_some_and(is_transient_number),
                code.as_deref().is_some_and(is_connection_sqlstate)
                    || number.is_some_and(is_connection_number),
            ),
        };
        let detail = database_detail(code.as_deref(), sqlite, number).map(str::to_owned);
        Self {
            connection,
            transient,
            code,
            detail,
            ..Self::kind("database")
        }
    }

    /// 脱敏且可读的结构化根因摘要，严禁包含密码、连接串或 SQL 原文。
    pub fn summary(&self) -> String {
        match self.kind {
            "io" => match self.code.as_deref() {
                Some("ConnectionRefused") => "connection refused".to_owned(),
                Some("TimedOut") => "timed out".to_owned(),
                Some("NotFound") => "database file or socket not found".to_owned(),
                Some("PermissionDenied") => "permission denied".to_owned(),
                Some("ConnectionReset") => "connection reset by peer".to_owned(),
                Some("UnexpectedEof") => "unexpected EOF".to_owned(),
                Some(code) => format!("io error ({code})"),
                None => "io error".to_owned(),
            },
            "database" => match (&self.detail, &self.code) {
                (Some(detail), Some(code)) => format!("{detail} (code {code})"),
                (Some(detail), None) => detail.clone(),
                (None, Some(code)) => format!("database error (code {code})"),
                (None, None) => "database error".to_owned(),
            },
            "tls" => "TLS handshake failed".to_owned(),
            "pool_timeout" => "timed out acquiring pool connection".to_owned(),
            "pool_closed" => "connection pool closed".to_owned(),
            "protocol" => "protocol error".to_owned(),
            "configuration" => "invalid database configuration".to_owned(),
            other => other.to_owned(),
        }
    }
}

fn database_detail(
    code: Option<&str>,
    sqlite: Option<i32>,
    mysql: Option<u16>,
) -> Option<&'static str> {
    if matches!(code, Some("28P01" | "28000")) || mysql == Some(1045) {
        return Some("authentication failed");
    }
    if code == Some("3D000") || mysql == Some(1049) {
        return Some("database does not exist");
    }
    if code == Some("53300") || mysql == Some(1040) {
        return Some("too many connections");
    }
    if code == Some("57P03") {
        return Some("server is not accepting connections");
    }
    match sqlite {
        Some(14) => Some("cannot open database file"),
        Some(8) => Some("database is read-only"),
        _ => None,
    }
}

/// SQLSTATE 固定 5 位，SQLite 扩展码是不足 5 位的十进制数。
fn sqlite_code(code: &str) -> Option<i32> {
    (code.len() < 5 && code.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| code.parse().ok())
        .flatten()
}

/// MySQL 的 `code()` 只给通用 SQLSTATE，错误号只出现在 Display 开头：有 SQLSTATE 时是 `{number} ({sqlstate}): `，没有时是 `{number}: `。前缀必须与 `code()` 吻合，PostgreSQL 以数字开头的 `RAISE` 文本因此不会被当成错误号。
fn mysql_number(error: &dyn DatabaseError, code: Option<&str>) -> Option<u16> {
    let text = error.to_string();
    let end = text.find(|c: char| !c.is_ascii_digit())?;
    let expected = match code {
        Some(code) => format!(" ({code}): "),
        None => ": ".to_owned(),
    };
    (end > 0 && text[end..].starts_with(&expected))
        .then(|| text[..end].parse().ok())
        .flatten()
}

/// `08` 类是连接异常，PG `57P01`-`57P03` 是服务端关停或尚未接受连接，`57P05` 与 `25P03` 是空闲会话与空闲事务超时后服务端断开；`25006` 是写到了只读节点，主备切换后重连即恢复。
#[doc(hidden)]
pub fn is_connection_sqlstate(code: &str) -> bool {
    code.starts_with("08")
        || matches!(
            code,
            "57P01" | "57P02" | "57P03" | "57P05" | "25P03" | "25006"
        )
}

/// MySQL 1053 是服务端关停，4031 是空闲超时断开，1290 与 1836 是只读节点拒绝写入；
/// TiDB 9001、9002、9005 是 PD、TiKV 超时与 Region 不可用。
#[doc(hidden)]
pub fn is_connection_number(number: u16) -> bool {
    matches!(number, 1053 | 1290 | 1836 | 4031 | 9001 | 9002 | 9005)
}

/// PG `57014` 是语句取消，`55P03` 是 `lock_timeout`，`40001` 与 `40P01` 是序列化冲突与死锁，`53100`、`53200`、`53400` 是磁盘满、内存不足与超出配置限制；MySQL 1213 的 SQLSTATE 同为 `40001`。
#[doc(hidden)]
pub fn is_transient_sqlstate(code: &str) -> bool {
    matches!(
        code,
        "57014" | "55P03" | "40001" | "40P01" | "53100" | "53200" | "53400"
    )
}

/// MySQL 3024、1205、1213、1317、1038、1041 是超时、锁等待、死锁、中断与内存不足；
/// TiDB 9003、9004、9007、8022、8028、8175、8176 是 TiKV 繁忙、解锁超时、写冲突、重试失败、schema 变更与内存上限。
#[doc(hidden)]
pub fn is_transient_number(number: u16) -> bool {
    matches!(
        number,
        3024 | 1205 | 1213 | 1317 | 1038 | 1041 | 9003 | 9004 | 9007 | 8022 | 8028 | 8175 | 8176
    )
}

/// SQLite 扩展码：5、261、517、773 是 `SQLITE_BUSY` 族，6、262 是 `SQLITE_LOCKED` 族。
#[doc(hidden)]
pub fn is_transient_sqlite(code: i32) -> bool {
    matches!(code, 5 | 261 | 517 | 773 | 6 | 262)
}
