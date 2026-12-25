use super::SqlDialect;
use super::pool::release::{MYSQL_SESSION_TIME_ZONE_SQL, TIDB_RESET_SNAPSHOT_SQL};
use super::session_whitelist::{
    MYSQL_TIDB_SESSION_STATEMENTS, SessionDialect, session_statements_for,
};

#[test]
fn whitelist_covers_core_statements_and_excludes_forbidden_transaction_set() {
    let sqls: Vec<&str> = MYSQL_TIDB_SESSION_STATEMENTS
        .iter()
        .map(|stmt| stmt.probe_sql)
        .collect();
    assert!(sqls.contains(&MYSQL_SESSION_TIME_ZONE_SQL));
    assert!(sqls.contains(&TIDB_RESET_SNAPSHOT_SQL));
    assert!(sqls.iter().any(|sql| sql.contains("max_execution_time")));
    assert!(
        sqls.iter()
            .any(|sql| sql.contains("tidb_idle_transaction_timeout"))
    );
    assert!(sqls.iter().any(|sql| sql.contains("lock_wait_timeout")));
    for sql in &sqls {
        let upper = sql.to_ascii_uppercase();
        assert!(
            !upper.contains("SET TRANSACTION ISOLATION LEVEL"),
            "TiDB Cloud Essential rejects SET TRANSACTION ISOLATION LEVEL: {sql}"
        );
        assert!(
            !upper.contains("SET TRANSACTION READ ONLY"),
            "TiDB rejects SET TRANSACTION READ ONLY: {sql}"
        );
    }
}

#[test]
fn statements_filter_accurately_by_sql_dialect() {
    let mysql = session_statements_for(SqlDialect::MySql);
    assert!(mysql.iter().all(|stmt| matches!(
        stmt.dialect,
        SessionDialect::MysqlAndTidb | SessionDialect::MysqlOnly
    )));
    assert!(mysql.iter().all(|stmt| !stmt.probe_sql.contains("tidb_")));

    let tidb = session_statements_for(SqlDialect::TiDb);
    assert!(tidb.iter().all(|stmt| matches!(
        stmt.dialect,
        SessionDialect::MysqlAndTidb | SessionDialect::TidbOnly
    )));
    assert!(
        tidb.iter()
            .any(|stmt| stmt.probe_sql == TIDB_RESET_SNAPSHOT_SQL)
    );
    assert!(
        tidb.iter()
            .all(|stmt| !stmt.probe_sql.contains("lock_wait_timeout = 31536000"))
    );

    assert!(session_statements_for(SqlDialect::Postgres).is_empty());
    assert!(session_statements_for(SqlDialect::Sqlite).is_empty());
}

#[cfg(feature = "seaorm-sqlite")]
mod preflight_tests {
    use super::super::SqlDialect;
    use super::super::session_whitelist::{
        preflight_session_statements_with, session_statements_for,
    };
    use sea_orm::{
        ConnectionTrait, Database, DbBackend, DbErr, ExecResult, QueryResult, Statement,
    };
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct FakeSessionConn {
        outcomes: Mutex<VecDeque<Result<(), DbErr>>>,
        executed: Mutex<Vec<String>>,
    }

    impl FakeSessionConn {
        fn new(outcomes: Vec<Result<(), DbErr>>) -> Self {
            Self {
                outcomes: Mutex::new(outcomes.into()),
                executed: Mutex::new(Vec::new()),
            }
        }
    }

    #[sea_orm::prelude::async_trait::async_trait]
    impl ConnectionTrait for FakeSessionConn {
        fn get_database_backend(&self) -> DbBackend {
            DbBackend::MySql
        }

        async fn execute_raw(&self, _stmt: Statement) -> Result<ExecResult, DbErr> {
            unimplemented!("not used in session whitelist preflight tests")
        }

        async fn execute_unprepared(&self, sql: &str) -> Result<ExecResult, DbErr> {
            self.executed.lock().unwrap().push(sql.to_owned());
            let next = self.outcomes.lock().unwrap().pop_front().unwrap_or(Ok(()));
            next?;
            let mem = Database::connect("sqlite::memory:").await?;
            mem.execute_unprepared("SELECT 1").await
        }

        async fn query_one_raw(&self, _stmt: Statement) -> Result<Option<QueryResult>, DbErr> {
            unimplemented!("not used in session whitelist preflight tests")
        }

        async fn query_all_raw(&self, _stmt: Statement) -> Result<Vec<QueryResult>, DbErr> {
            unimplemented!("not used in session whitelist preflight tests")
        }
    }

    #[tokio::test]
    async fn preflight_passes_when_every_tidb_session_statement_succeeds() {
        let expected = session_statements_for(SqlDialect::TiDb);
        let conn = FakeSessionConn::new((0..expected.len()).map(|_| Ok(())).collect());

        let report = preflight_session_statements_with(&conn, SqlDialect::TiDb).await;
        assert_eq!(report.dialect, SqlDialect::TiDb);
        assert!(report.is_ok());
        assert_eq!(report.results.len(), expected.len());
        assert_eq!(report.failed().count(), 0);
        assert_eq!(conn.executed.lock().unwrap().len(), expected.len());
    }

    #[tokio::test]
    async fn preflight_collects_every_rejected_statement_without_short_circuiting() {
        let expected = session_statements_for(SqlDialect::TiDb);
        assert_eq!(expected.len(), 4);
        let conn = FakeSessionConn::new(vec![
            Ok(()),
            Err(DbErr::Custom(
                "ERROR 1227 (42000): Access denied; you need SUPER privilege".to_owned(),
            )),
            Ok(()),
            Err(DbErr::Custom(
                "ERROR 1193 (HY000): Unknown system variable".to_owned(),
            )),
        ]);

        let report = preflight_session_statements_with(&conn, SqlDialect::TiDb).await;
        assert!(!report.is_ok());
        assert_eq!(report.results.len(), expected.len());
        let failed: Vec<&str> = report.failed().map(|item| item.statement.id).collect();
        assert_eq!(
            failed,
            vec!["seaorm.max_execution_time", "task_sql.tidb_session_limits"]
        );
        assert!(
            report.results[1]
                .error
                .as_deref()
                .is_some_and(|msg| msg.contains("1227"))
        );
    }
}
