use crate::auth::SqlAuthStore;
use sea_orm::{DbErr, RuntimeErr, SqlxError};
use std::borrow::Cow;
use std::error::Error as StdError;
use std::sync::Arc;

/// 只带 SQLSTATE 的数据库错误，等同于服务端在语句执行中返回的错误包。
#[derive(Debug)]
struct Coded(&'static str);

impl std::fmt::Display for Coded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "server error {}", self.0)
    }
}

impl StdError for Coded {}

impl sea_orm::sqlx::error::DatabaseError for Coded {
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

    fn kind(&self) -> sea_orm::sqlx::error::ErrorKind {
        sea_orm::sqlx::error::ErrorKind::Other
    }
}

fn coded(code: &'static str) -> DbErr {
    DbErr::Query(RuntimeErr::SqlxError(Arc::new(SqlxError::Database(
        Box::new(Coded(code)),
    ))))
}

/// PostgreSQL 重启或 `pg_terminate_backend` 使池内连接收到 `57P01` 等连接级中断时交由探测连接复查（与 `SeaOrmPlugin` 的 `ErrorCause` 一致），语句错误与唯一约束冲突直接按失败处理。
#[test]
fn a_server_terminated_connection_is_rechecked_by_the_probe_connection() {
    for code in ["57P01", "57P02", "57P03", "08006", "25006"] {
        assert!(
            SqlAuthStore::rechecks_connection_failure(&coded(code)),
            "{code}"
        );
    }
    for code in ["23505", "42P01", "40001", "57014"] {
        assert!(
            !SqlAuthStore::rechecks_connection_failure(&coded(code)),
            "{code}"
        );
    }
}

/// SQLite 的说明只点名表与列，进日志后能直接看出是哪一列不符；SQLSTATE 后端的驱动文本可能带键值，仍只记错误码。
#[tokio::test]
async fn sqlite_store_query_cause_carries_the_sqlite_message() {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let database = super::schema::memory().await;
    database
        .execute_unprepared(super::schema::OLD_RECORDS)
        .await
        .unwrap();
    let query =
        Statement::from_string(DbBackend::Sqlite, "SELECT idle_secs FROM kxed_auth_records");
    let error = database.query_one_raw(query).await.unwrap_err();
    assert_eq!(
        crate::auth::stateful::store::db_error_cause(&error),
        "database code=1: no such column: idle_secs"
    );
    assert_eq!(
        crate::auth::stateful::store::db_error_cause(&coded("23505")),
        "database code=23505"
    );
}
