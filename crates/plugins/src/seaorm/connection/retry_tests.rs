use std::borrow::Cow;
use std::error::Error as StdError;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use sea_orm::sqlx::error::{DatabaseError, ErrorKind};
use sea_orm::{DbErr, RuntimeErr, SqlxError};

use super::retry::{
    TxRetryConfig, is_retryable_tx_conflict, is_unique_violation, with_tx_retry,
    with_tx_retry_with_config,
};

#[derive(Debug)]
struct FakeDbError {
    display: &'static str,
    code: Option<&'static str>,
    kind: ErrorKind,
}

impl std::fmt::Display for FakeDbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.display)
    }
}

impl StdError for FakeDbError {}

impl DatabaseError for FakeDbError {
    fn message(&self) -> &str {
        self.display
    }

    fn code(&self) -> Option<Cow<'_, str>> {
        self.code.map(Cow::Borrowed)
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

    fn kind(&self) -> ErrorKind {
        match self.kind {
            ErrorKind::UniqueViolation => ErrorKind::UniqueViolation,
            ErrorKind::ForeignKeyViolation => ErrorKind::ForeignKeyViolation,
            ErrorKind::NotNullViolation => ErrorKind::NotNullViolation,
            ErrorKind::CheckViolation => ErrorKind::CheckViolation,
            _ => ErrorKind::Other,
        }
    }
}

fn db_err(display: &'static str, code: Option<&'static str>, kind: ErrorKind) -> DbErr {
    DbErr::Exec(RuntimeErr::SqlxError(Arc::new(SqlxError::Database(
        Box::new(FakeDbError {
            display,
            code,
            kind,
        }),
    ))))
}

#[test]
fn classifies_unique_violations_across_mysql_tidb_postgres_and_sqlite() {
    let cases = [
        db_err(
            "1062 (23000): Duplicate entry 'k1' for key 'PRIMARY'",
            Some("23000"),
            ErrorKind::UniqueViolation,
        ),
        db_err(
            "1062 (23000): Duplicate entry 'k1' for key 'uk_name'",
            Some("23000"),
            ErrorKind::Other,
        ),
        db_err(
            "duplicate key value violates unique constraint \"users_email_key\"",
            Some("23505"),
            ErrorKind::Other,
        ),
        db_err(
            "UNIQUE constraint failed: items.code",
            Some("2067"),
            ErrorKind::Other,
        ),
        db_err(
            "PRIMARY KEY constraint failed",
            Some("1555"),
            ErrorKind::Other,
        ),
        DbErr::Custom(
            "Execution Error: error returned from database: 1062 (23000): Duplicate entry 'a' for key 'uk_a'"
                .to_owned(),
        ),
        DbErr::Custom("UNIQUE constraint failed: orders.external_id".to_owned()),
    ];

    for err in &cases {
        assert!(is_unique_violation(err), "expected unique violation: {err}");
        assert!(
            !is_retryable_tx_conflict(err),
            "unique violation must not be retryable tx conflict: {err}"
        );
    }

    // 键值字符串恰好含 1213/9007 的唯一键冲突绝不能被误判为可重试事务冲突。
    let tricky = DbErr::Custom(
        "Execution Error: error returned from database: 1062 (23000): Duplicate entry 'u_1213:900700' for key 'uk_idem'"
            .to_owned(),
    );
    assert!(is_unique_violation(&tricky));
    assert!(!is_retryable_tx_conflict(&tricky));

    for non_unique in [
        DbErr::Custom("user_idx=106200".to_owned()),
        DbErr::Custom("FOREIGN KEY constraint failed".to_owned()),
        DbErr::RecordNotFound("missing".to_owned()),
    ] {
        assert!(
            !is_unique_violation(&non_unique),
            "must not match unique violation: {non_unique}"
        );
    }
}

#[test]
fn classifies_retryable_tx_conflicts_across_mysql_tidb_postgres_and_sqlite() {
    let retryable = [
        db_err(
            "1213 (40001): Deadlock found when trying to get lock; try restarting transaction",
            Some("40001"),
            ErrorKind::Other,
        ),
        db_err(
            "1205 (HY000): Lock wait timeout exceeded; try restarting transaction",
            Some("HY000"),
            ErrorKind::Other,
        ),
        db_err(
            "9007 (HY000): Write conflict, txnStartTS=1, conflictStartTS=2",
            Some("HY000"),
            ErrorKind::Other,
        ),
        db_err(
            "8002 (HY000): can not retry select for update statement",
            Some("HY000"),
            ErrorKind::Other,
        ),
        db_err("deadlock detected", Some("40P01"), ErrorKind::Other),
        db_err("database is locked", Some("5"), ErrorKind::Other),
        db_err("database table is locked", Some("6"), ErrorKind::Other),
        DbErr::Custom(
            "Execution Error: error returned from database: 1213 (40001): Deadlock found"
                .to_owned(),
        ),
        DbErr::Custom(
            "Execution Error: error returned from database: 1205 (HY000): Lock wait timeout exceeded"
                .to_owned(),
        ),
        DbErr::Custom(
            "Execution Error: error returned from database: 9007 (HY000): Write conflict"
                .to_owned(),
        ),
        DbErr::Custom("error returned from database: (code: 5) database is locked".to_owned()),
    ];

    for err in &retryable {
        assert!(
            is_retryable_tx_conflict(err),
            "expected retryable tx conflict: {err}"
        );
    }

    for non_retryable in [
        DbErr::Custom(
            "Execution Error: error returned from database: 1054 (42S22): Unknown column 'x'"
                .to_owned(),
        ),
        DbErr::Custom("user_idx=12139007".to_owned()),
        DbErr::RecordNotFound("row".to_owned()),
        db_err("syntax error", Some("42601"), ErrorKind::Other),
    ] {
        assert!(
            !is_retryable_tx_conflict(&non_retryable),
            "must not be retryable: {non_retryable}"
        );
    }
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn with_tx_retry_replays_conflicts_and_stops_immediately_on_non_retryable_errors() {
    use sea_orm::{ConnectOptions, ConnectionTrait, Database};

    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Database::connect(options).await.unwrap();
    db.execute_unprepared("CREATE TABLE kv (k TEXT NOT NULL PRIMARY KEY, v INTEGER NOT NULL)")
        .await
        .unwrap();

    // 1. 前两次返回可重试写冲突（TiDB 9007 / SQLite locked），第三次成功提交，中途写入已回滚。
    let attempts = Arc::new(AtomicU32::new(0));
    let attempts_ref = Arc::clone(&attempts);
    let value = with_tx_retry_with_config(
        &db,
        TxRetryConfig::new(4)
            .with_initial_backoff(Duration::from_millis(1))
            .with_max_backoff(Duration::from_millis(4)),
        move |txn| {
            let attempts = Arc::clone(&attempts_ref);
            async move {
                let n = attempts.fetch_add(1, Ordering::SeqCst) + 1;
                txn.execute_unprepared(&format!("INSERT INTO kv (k, v) VALUES ('a', {n})"))
                    .await?;
                if n == 1 {
                    return Err(DbErr::Custom(
                        "9007 (HY000): Write conflict, txnStartTS=1".to_owned(),
                    ));
                }
                if n == 2 {
                    return Err(DbErr::Custom("database is locked".to_owned()));
                }
                Ok(n)
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(value, 3);
    assert_eq!(attempts.load(Ordering::SeqCst), 3);

    // 2. 真实 SQLite 唯一键冲突：不重试，直接返回且 is_unique_violation 为 true。
    let dup_attempts = Arc::new(AtomicU32::new(0));
    let dup_ref = Arc::clone(&dup_attempts);
    let dup_err = with_tx_retry(&db, move |txn| {
        let dup = Arc::clone(&dup_ref);
        async move {
            dup.fetch_add(1, Ordering::SeqCst);
            txn.execute_unprepared("INSERT INTO kv (k, v) VALUES ('a', 99)")
                .await?;
            Ok(())
        }
    })
    .await
    .unwrap_err();
    assert_eq!(dup_attempts.load(Ordering::SeqCst), 1);
    assert!(is_unique_violation(&dup_err));
    assert!(!is_retryable_tx_conflict(&dup_err));

    // 3. 持续冲突耗尽 max_attempts 后返回最后一次错误。
    let exhausted_attempts = Arc::new(AtomicU32::new(0));
    let exhausted_ref = Arc::clone(&exhausted_attempts);
    let err = with_tx_retry_with_config(
        &db,
        TxRetryConfig::new(3)
            .with_initial_backoff(Duration::from_millis(1))
            .with_max_backoff(Duration::from_millis(2)),
        move |_txn| {
            let count = Arc::clone(&exhausted_ref);
            async move {
                count.fetch_add(1, Ordering::SeqCst);
                Err::<(), _>(DbErr::Custom("1213 (40001): Deadlock found".to_owned()))
            }
        },
    )
    .await
    .unwrap_err();
    assert_eq!(exhausted_attempts.load(Ordering::SeqCst), 3);
    assert!(is_retryable_tx_conflict(&err));
}
