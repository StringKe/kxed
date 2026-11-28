use crate::seaorm::ErrorCause;
use kxed_core::database::{is_connection_number, is_transient_number, is_transient_sqlite};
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
        "57P01", "57P02", "57P03", "57P05", "25P03", "08006", "08P01", "08S01", "25006",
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
    for number in [1053, 1290, 1836, 4031, 9001, 9002, 9005] {
        assert!(is_connection_number(number), "{number}");
    }
    for number in [1062, 1205, 1213, 1235, 9007] {
        assert!(!is_connection_number(number), "{number}");
    }
}

#[test]
fn timeouts_locks_and_serialization_conflicts_are_transient_not_connection() {
    for code in [
        "57014", "55P03", "40001", "40P01", "53100", "53200", "53400", "5", "261",
    ] {
        let cause = ErrorCause::of(&coded(code));
        assert_eq!((cause.transient, cause.connection), (true, false), "{code}");
    }
    for code in ["23505", "42P01", "57P01", "08006", "HY000", "19", "2067"] {
        assert!(!ErrorCause::of(&coded(code)).transient, "{code}");
    }
    for number in [
        3024, 1205, 1213, 1317, 1038, 1041, 9003, 9004, 9007, 8022, 8028, 8175, 8176,
    ] {
        assert!(is_transient_number(number), "{number}");
    }
    for number in [1053, 1062, 1290, 9001] {
        assert!(!is_transient_number(number), "{number}");
    }
    for code in [5, 261, 517, 773, 6, 262] {
        assert!(is_transient_sqlite(code), "{code}");
    }
    for code in [1, 11, 14, 19, 2067] {
        assert!(!is_transient_sqlite(code), "{code}");
    }
}

/// 另一连接持有写锁时，`busy_timeout = 0` 的写入立刻得到真实的 `SQLITE_BUSY`。
#[tokio::test]
async fn a_real_sqlite_busy_is_transient() {
    use sea_orm::sqlx::sqlite::SqliteConnectOptions;
    use sea_orm::sqlx::{Connection, SqliteConnection};
    let root = tempfile::tempdir().unwrap();
    let options = SqliteConnectOptions::new()
        .filename(root.path().join("busy.db"))
        .create_if_missing(true)
        .busy_timeout(std::time::Duration::ZERO);
    let mut holder = SqliteConnection::connect_with(&options).await.unwrap();
    sqlx::query("CREATE TABLE notes (body TEXT)")
        .execute(&mut holder)
        .await
        .unwrap();
    let mut writer = SqliteConnection::connect_with(&options).await.unwrap();
    let mut transaction = holder.begin().await.unwrap();
    sqlx::query("INSERT INTO notes (body) VALUES ('held')")
        .execute(&mut *transaction)
        .await
        .unwrap();

    let busy = sqlx::query("INSERT INTO notes (body) VALUES ('blocked')")
        .execute(&mut writer)
        .await
        .unwrap_err();
    let cause = ErrorCause::of(&DbErr::Exec(RuntimeErr::SqlxError(Arc::new(busy))));
    transaction.rollback().await.unwrap();
    assert_eq!((cause.kind, cause.code.as_deref()), ("database", Some("5")));
    assert_eq!((cause.transient, cause.connection), (true, false));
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
