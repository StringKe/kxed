use super::super::tiflash::{extract_tidb_error_number, is_tiflash_unavailable_error};
use super::super::{ensure_tiflash_replica, TiDbMigrationTarget, TiFlashOutcome};
use sea_orm::sqlx::error::{DatabaseError, ErrorKind};
use sea_orm::{
    ConnectionTrait, Database, DbBackend, DbErr, ExecResult, QueryResult, RuntimeErr, SqlxError,
    Statement,
};
use std::borrow::Cow;
use std::error::Error as StdError;
use std::fmt;
use std::sync::Mutex;

#[derive(Debug)]
struct FakeDbError {
    code: Option<&'static str>,
    message: &'static str,
}

impl fmt::Display for FakeDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl StdError for FakeDbError {}

impl DatabaseError for FakeDbError {
    fn message(&self) -> &str {
        self.message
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
        ErrorKind::Other
    }
}

fn db_exec_err(code: Option<&'static str>, message: &'static str) -> DbErr {
    DbErr::Exec(RuntimeErr::SqlxError(
        SqlxError::Database(Box::new(FakeDbError { code, message })).into(),
    ))
}

struct FakeTiDbConn {
    version: &'static str,
    alter_result: Mutex<Option<Result<(), DbErr>>>,
    readback_count: Option<i64>,
    executed: Mutex<Vec<String>>,
}

impl FakeTiDbConn {
    fn new(
        version: &'static str,
        alter_result: Result<(), DbErr>,
        readback_count: Option<i64>,
    ) -> Self {
        Self {
            version,
            alter_result: Mutex::new(Some(alter_result)),
            readback_count,
            executed: Mutex::new(Vec::new()),
        }
    }
}

impl TiDbMigrationTarget for FakeTiDbConn {
    type Conn = Self;

    fn tidb_connection(&self) -> &Self::Conn {
        self
    }
}

#[sea_orm::prelude::async_trait::async_trait]
impl ConnectionTrait for FakeTiDbConn {
    fn get_database_backend(&self) -> DbBackend {
        DbBackend::MySql
    }

    async fn execute_raw(&self, _stmt: Statement) -> Result<ExecResult, DbErr> {
        unimplemented!("not used in tiflash tests")
    }

    async fn execute_unprepared(&self, sql: &str) -> Result<ExecResult, DbErr> {
        self.executed.lock().unwrap().push(sql.to_owned());
        let result = self.alter_result.lock().unwrap().take().unwrap_or(Ok(()));
        result?;
        let mem = Database::connect("sqlite::memory:").await?;
        mem.execute_unprepared("SELECT 1").await
    }

    async fn query_one_raw(&self, stmt: Statement) -> Result<Option<QueryResult>, DbErr> {
        let sql = stmt.sql.as_str();
        self.executed.lock().unwrap().push(sql.to_owned());
        if sql.contains("VERSION()") {
            let mem = Database::connect("sqlite::memory:").await?;
            return mem
                .query_one_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    format!("SELECT '{}' AS version", self.version),
                ))
                .await;
        }
        if sql.contains("information_schema.tiflash_replica") {
            let Some(count) = self.readback_count else {
                return Ok(None);
            };
            let mem = Database::connect("sqlite::memory:").await?;
            return mem
                .query_one_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    format!("SELECT {count} AS REPLICA_COUNT"),
                ))
                .await;
        }
        panic!("unexpected query in FakeTiDbConn (CLUSTER_INFO must not be queried): {sql}");
    }

    async fn query_all_raw(&self, _stmt: Statement) -> Result<Vec<QueryResult>, DbErr> {
        unimplemented!("not used in tiflash tests")
    }
}

#[test]
fn error_code_classifier_accepts_only_tidb_1105_with_exact_replica_count_message() {
    let e1105_numeric = db_exec_err(
        Some("1105"),
        "the tiflash replica count: 1 should be less than the total tiflash server count: 0",
    );
    assert_eq!(extract_tidb_error_number(&e1105_numeric), Some(1105));
    assert!(is_tiflash_unavailable_error(&e1105_numeric));

    let e1105_sqlstate = db_exec_err(
        Some("HY000"),
        "1105 (HY000): [ddl] the tiflash replica count: 2 should be less than the total tiflash server count: 0",
    );
    assert_eq!(extract_tidb_error_number(&e1105_sqlstate), Some(1105));
    assert!(is_tiflash_unavailable_error(&e1105_sqlstate));

    // 其他原因的 1105（PD 超时、DDL 冲突、泛化内部错误）绝不能被吞成跳过
    let e1105_pd_timeout = db_exec_err(Some("1105"), "PD server timeout");
    assert_eq!(extract_tidb_error_number(&e1105_pd_timeout), Some(1105));
    assert!(!is_tiflash_unavailable_error(&e1105_pd_timeout));

    let e1105_ddl_conflict = db_exec_err(
        Some("HY000"),
        "1105 (HY000): Information schema is out of date",
    );
    assert_eq!(extract_tidb_error_number(&e1105_ddl_conflict), Some(1105));
    assert!(!is_tiflash_unavailable_error(&e1105_ddl_conflict));

    // 8200（ErrUnsupportedDDLOperation）表示表/列不支持该 DDL，必须向上抛
    let e8200 = db_exec_err(Some("8200"), "Unsupported DDL operation");
    assert_eq!(extract_tidb_error_number(&e8200), Some(8200));
    assert!(!is_tiflash_unavailable_error(&e8200));

    let e1146 = db_exec_err(Some("1146"), "Table 'db.an_events' doesn't exist");
    assert_eq!(extract_tidb_error_number(&e1146), Some(1146));
    assert!(!is_tiflash_unavailable_error(&e1146));

    let e1142 = db_exec_err(Some("1142"), "ALTER command denied");
    assert!(!is_tiflash_unavailable_error(&e1142));

    let timeout = DbErr::Exec(RuntimeErr::SqlxError(SqlxError::PoolTimedOut.into()));
    assert!(!is_tiflash_unavailable_error(&timeout));
}

#[tokio::test]
async fn tidb_propagates_unrelated_1105_and_8200_errors() {
    let conn_1105 = FakeTiDbConn::new(
        "8.0.11-TiDB-v8.5.8",
        Err(db_exec_err(Some("1105"), "PD server timeout")),
        None,
    );
    let err = ensure_tiflash_replica(&conn_1105, "an_events", 1)
        .await
        .expect_err("unrelated 1105 must propagate");
    assert_eq!(extract_tidb_error_number(&err), Some(1105));

    let conn_8200 = FakeTiDbConn::new(
        "8.0.11-TiDB-v8.5.8",
        Err(db_exec_err(
            Some("8200"),
            "Unsupported DDL operation: temporary table does not support TiFlash",
        )),
        None,
    );
    let err = ensure_tiflash_replica(&conn_8200, "an_events", 1)
        .await
        .expect_err("8200 unsupported DDL must propagate");
    assert_eq!(extract_tidb_error_number(&err), Some(8200));
}

#[tokio::test]
async fn tidb_without_tiflash_nodes_skips_on_error_1105_without_querying_cluster_info() {
    let conn = FakeTiDbConn::new(
        "8.0.11-TiDB-v8.5.8",
        Err(db_exec_err(
            Some("1105"),
            "the tiflash replica count: 1 should be less than the total tiflash server count: 0",
        )),
        None,
    );
    let outcome = ensure_tiflash_replica(&conn, "an_events", 1).await.unwrap();
    assert_eq!(outcome, TiFlashOutcome::SkippedNoTiFlashNodes);
    let sqls = conn.executed.lock().unwrap();
    assert!(sqls.iter().all(|s| !s.contains("CLUSTER_INFO")));
    assert!(sqls
        .iter()
        .any(|s| s == "ALTER TABLE `an_events` SET TIFLASH REPLICA 1"));
}

#[tokio::test]
async fn tidb_propagates_non_tiflash_errors() {
    let conn = FakeTiDbConn::new(
        "8.0.11-TiDB-v8.5.8",
        Err(db_exec_err(
            Some("1146"),
            "Table 'prod.an_events' doesn't exist",
        )),
        None,
    );
    let err = ensure_tiflash_replica(&conn, "an_events", 1)
        .await
        .expect_err("table not found must propagate");
    assert_eq!(extract_tidb_error_number(&err), Some(1146));
}

#[tokio::test]
async fn tidb_reads_back_effective_replica_count_from_tiflash_replica_table() {
    // 模拟 TiDB Cloud Starter/Essential：请求 1，服务端自动调整为 2，读回 2
    let conn = FakeTiDbConn::new("8.0.11-TiDB-v8.5.8", Ok(()), Some(2));
    let outcome = ensure_tiflash_replica(&conn, "an_events", 1).await.unwrap();
    assert_eq!(outcome, TiFlashOutcome::Applied { replicas: 2 });
}

#[tokio::test]
async fn tidb_zero_replica_accepts_empty_readback_and_nonzero_rejects_empty_readback() {
    let clear_conn = FakeTiDbConn::new("8.0.11-TiDB-v8.5.8", Ok(()), None);
    let cleared = ensure_tiflash_replica(&clear_conn, "an_events", 0)
        .await
        .unwrap();
    assert_eq!(cleared, TiFlashOutcome::Applied { replicas: 0 });

    let missing_conn = FakeTiDbConn::new("8.0.11-TiDB-v8.5.8", Ok(()), None);
    assert!(ensure_tiflash_replica(&missing_conn, "an_events", 1)
        .await
        .is_err());
}

#[tokio::test]
async fn plain_mysql_skips_as_unsupported_dialect() {
    let conn = FakeTiDbConn::new("8.0.36", Ok(()), Some(1));
    let outcome = ensure_tiflash_replica(&conn, "an_events", 1).await.unwrap();
    assert_eq!(outcome, TiFlashOutcome::SkippedUnsupportedDialect);
}
