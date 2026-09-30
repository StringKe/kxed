use crate::ErrorCause;
use sea_orm::{sqlx, ConnAcquireErr, DbErr, RuntimeErr};
use std::sync::Arc;

fn query(error: sqlx::Error) -> DbErr {
    DbErr::Query(RuntimeErr::SqlxError(Arc::new(error)))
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
