use crate::cause::connection_number;
use crate::ErrorCause;
use sea_orm::{sqlx, ConnAcquireErr, DbErr, RuntimeErr};
use std::borrow::Cow;
use std::error::Error as StdError;
use std::sync::Arc;

fn query(error: sqlx::Error) -> DbErr {
    DbErr::Query(RuntimeErr::SqlxError(Arc::new(error)))
}

/// 只带 SQLSTATE 的数据库错误，等同于服务端在语句执行中返回的错误包。
#[derive(Debug)]
struct Coded(&'static str);

impl std::fmt::Display for Coded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "server error {}", self.0)
    }
}

impl StdError for Coded {}

impl sqlx::error::DatabaseError for Coded {
    fn message(&self) -> &str {
        "server error"
    }

    fn code(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.0))
    }

    fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
        self
    }

    fn as_error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
        self
    }

    fn into_error(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
        self
    }

    fn kind(&self) -> sqlx::error::ErrorKind {
        sqlx::error::ErrorKind::Other
    }
}

fn coded(code: &'static str) -> DbErr {
    query(sqlx::Error::Database(Box::new(Coded(code))))
}

/// 服务端关停、连接异常与只读节点在语句执行中以数据库错误返回，同样属于连接层故障。
#[test]
fn connection_class_sqlstates_are_connection_failures() {
    for code in [
        "57P01", "57P02", "57P03", "08006", "08P01", "08S01", "25006",
    ] {
        let cause = ErrorCause::of(&coded(code));
        assert_eq!(
            (cause.kind, cause.code.as_deref()),
            ("database", Some(code))
        );
        assert!(cause.connection, "{code}");
    }
    for code in ["23505", "40001", "40P01", "57014", "42P01", "HY000"] {
        let cause = ErrorCause::of(&coded(code));
        assert!(!cause.connection, "{code}");
    }
}

/// MySQL 与 TiDB 的这类错误 SQLSTATE 只是 `HY000`，按错误号识别。
#[test]
fn connection_class_mysql_error_numbers_are_recognised() {
    for number in [1053, 1290, 1836, 9001, 9002, 9005] {
        assert!(connection_number(number), "{number}");
    }
    for number in [1062, 1205, 1213, 1235, 9007] {
        assert!(!connection_number(number), "{number}");
    }
}

#[test]
fn execution_time_disconnects_are_connection_failures() {
    let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
    let cause = ErrorCause::of(&query(sqlx::Error::Io(reset)));
    assert_eq!(
        (cause.kind, cause.code.as_deref()),
        ("io", Some("ConnectionReset"))
    );
    assert!(cause.connection);
    for (error, kind) in [
        (
            query(sqlx::Error::Protocol("desync".to_owned())),
            "protocol",
        ),
        (query(sqlx::Error::PoolTimedOut), "pool_timeout"),
        (query(sqlx::Error::PoolClosed), "pool_closed"),
        (query(sqlx::Error::WorkerCrashed), "worker_crashed"),
        (
            DbErr::ConnectionAcquire(ConnAcquireErr::Timeout),
            "pool_timeout",
        ),
    ] {
        let cause = ErrorCause::of(&error);
        assert_eq!(cause.kind, kind);
        assert!(cause.connection, "{kind}");
    }
}

#[test]
fn statement_errors_are_not_connection_failures() {
    for (error, kind) in [
        (query(sqlx::Error::RowNotFound), "driver"),
        (
            DbErr::Exec(RuntimeErr::Internal("bad".to_owned())),
            "internal",
        ),
        (DbErr::RecordNotFound("row".to_owned()), "other"),
    ] {
        let cause = ErrorCause::of(&error);
        assert_eq!((cause.kind, cause.connection), (kind, false));
        assert_eq!(cause.detail, None);
    }
}
