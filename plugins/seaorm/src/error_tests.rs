use crate::DbError;
use kxed_core::{AppErr, CallFailure, StatusCode};
use sea_orm::{sqlx, ConnAcquireErr, ConnectOptions, ConnectionTrait, Database, DbErr, RuntimeErr};
use std::sync::Arc;

fn respond(error: DbErr) -> (DbError, AppErr) {
    let wrapped = DbError::from(error.clone());
    (wrapped, AppErr::from(DbError::from(error)))
}

fn sqlx_query(error: sqlx::Error) -> DbErr {
    DbErr::Query(RuntimeErr::SqlxError(Arc::new(error)))
}

#[test]
fn unreachable_database_is_a_retryable_503() {
    for error in [
        DbErr::ConnectionAcquire(ConnAcquireErr::Timeout),
        DbErr::ConnectionAcquire(ConnAcquireErr::ConnectionClosed),
        DbErr::Conn(RuntimeErr::Internal("postgres://user:secret@db/app".into())),
        sqlx_query(sqlx::Error::PoolTimedOut),
    ] {
        let (wrapped, response) = respond(error);
        assert!(wrapped.is_retryable());
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.code(), Some("database_unavailable"));
        assert!(!response.to_string().contains("secret"));
        assert!(!format!("{wrapped:?}").contains("secret"));
    }
}

/// 执行期断连没有拿到回包，语句可能已生效：不能是 503，客户端不能凭状态码盲目重发。
#[test]
fn execution_time_disconnect_is_indeterminate_not_503() {
    let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
    let (wrapped, response) = respond(sqlx_query(sqlx::Error::Io(reset)));
    assert!(wrapped.may_have_executed());
    assert!(!wrapped.is_retryable());
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(response.code(), Some("database_connection_lost"));
}

#[test]
fn missing_records_are_404_and_other_errors_hide_their_text() {
    for error in [
        DbErr::RecordNotFound("notes".into()),
        DbErr::RecordNotUpdated,
    ] {
        let (_, response) = respond(error);
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response.code(), Some("database_not_found"));
    }
    let (wrapped, response) = respond(DbErr::Custom("table secret_notes is broken".into()));
    assert!(!wrapped.is_retryable());
    assert!(wrapped.may_have_executed());
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.code(), Some("database_error"));
    assert!(!response.to_string().contains("secret"));
}

/// 直接返回 `DbError` 与先 `?` 成 `AppErr` 的持久重试与「可能已执行」结论相同：未归类的库错误按退避重试。
#[test]
fn unclassified_errors_keep_the_retry_class_through_app_err() {
    use kxed_core::FailureClass;
    let (wrapped, response) = respond(DbErr::Custom("broken".into()));
    assert_eq!(wrapped.class(), FailureClass::Settled);
    assert_eq!(wrapped.retry_class(), FailureClass::Indeterminate);
    assert_eq!(response.retry_class(), FailureClass::Indeterminate);
    assert!(wrapped.may_have_executed() && response.may_have_executed());
    let (wrapped, response) = respond(DbErr::RecordNotFound("notes".into()));
    assert_eq!(wrapped.retry_class(), FailureClass::Settled);
    assert_eq!(response.retry_class(), FailureClass::Settled);
    assert!(!wrapped.may_have_executed() && !response.may_have_executed());
}

#[test]
fn db_results_convert_with_question_mark_into_app_err() {
    use crate::DbResultExt;
    fn lookup(result: Result<u8, DbErr>) -> Result<u8, AppErr> {
        Ok(result.db()?)
    }
    assert_eq!(lookup(Ok(7)).unwrap(), 7);
    let missing = lookup(Err(DbErr::RecordNotFound("notes".into()))).unwrap_err();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert_eq!(missing.code(), Some("database_not_found"));
}

/// 真实 SQLite 的唯一约束与外键冲突经 `DbErr::sql_err` 识别为 409。
#[tokio::test]
async fn real_constraint_violations_are_409() {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Database::connect(options).await.unwrap();
    for statement in [
        "PRAGMA foreign_keys = ON",
        "CREATE TABLE owners (id INTEGER PRIMARY KEY)",
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, owner INTEGER REFERENCES owners(id))",
        "INSERT INTO owners (id) VALUES (1)",
    ] {
        db.execute_unprepared(statement).await.unwrap();
    }
    let duplicate = db
        .execute_unprepared("INSERT INTO owners (id) VALUES (1)")
        .await
        .unwrap_err();
    let (wrapped, response) = respond(duplicate);
    assert!(!wrapped.is_retryable());
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(response.code(), Some("database_duplicate"));

    let orphan = db
        .execute_unprepared("INSERT INTO notes (id, owner) VALUES (1, 2)")
        .await
        .unwrap_err();
    let (_, response) = respond(orphan);
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(response.code(), Some("database_foreign_key"));
}

/// 另一连接持有写锁时的 `SQLITE_BUSY` 是语句被拒，原样重发可能成功。
#[tokio::test]
async fn a_real_sqlite_busy_is_a_retryable_503() {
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
    transaction.rollback().await.unwrap();

    let (wrapped, response) = respond(DbErr::Exec(RuntimeErr::SqlxError(Arc::new(busy))));
    assert!(wrapped.is_retryable());
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.code(), Some("database_busy"));
}
