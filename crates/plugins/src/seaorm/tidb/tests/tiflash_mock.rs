use super::super::tiflash::{extract_tidb_error_number, is_tiflash_unavailable_error};
use super::super::{TiDbMigrationTarget, TiFlashOutcome, ensure_tiflash_replica};
use sea_orm::sqlx::error::{DatabaseError, ErrorKind};
use sea_orm::{
    ConnectionTrait, Database, DbBackend, DbErr, ExecResult, QueryResult, RuntimeErr, SqlxError,
    Statement,
};
use std::borrow::Cow;
use std::collections::VecDeque;
use std::error::Error as StdError;
use std::fmt;
use std::sync::Mutex;

#[derive(Debug)]
struct FakeDbError {
    code: Option<String>,
    message: String,
}

impl fmt::Display for FakeDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl StdError for FakeDbError {}

impl DatabaseError for FakeDbError {
    fn message(&self) -> &str {
        &self.message
    }

    fn code(&self) -> Option<Cow<'_, str>> {
        self.code.as_deref().map(Cow::Borrowed)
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

fn db_exec_err(code: Option<String>, message: String) -> DbErr {
    DbErr::Exec(RuntimeErr::SqlxError(
        SqlxError::Database(Box::new(FakeDbError { code, message })).into(),
    ))
}

struct FakeTiDbConn {
    version: &'static str,
    alter_results: Mutex<VecDeque<Result<(), DbErr>>>,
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
            alter_results: Mutex::new(VecDeque::from([alter_result])),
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
        let result = self
            .alter_results
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(()));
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

fn replica_count_error(requested: u8) -> String {
    format!(
        "the tiflash replica count: {requested} should be less than the total tiflash server count: 0"
    )
}

fn wire_errors(code: u16, message: &str) -> [DbErr; 3] {
    [
        db_exec_err(Some(code.to_string()), message.to_owned()),
        db_exec_err(
            Some("HY000".to_owned()),
            format!("{code} (HY000): [ddl] {message}"),
        ),
        db_exec_err(None, format!("{code}: {message}")),
    ]
}

const REQUESTED: [u8; 7] = [1, 2, 3, 9, 10, 100, u8::MAX];
const UNRELATED: [&str; 5] = [
    "PD server timeout",
    "Information schema is out of date",
    "Unsupported DDL operation: temporary table does not support TiFlash",
    "Table 'prod.an_events' doesn't exist",
    "ALTER command denied",
];

#[test]
fn error_code_classifier_accepts_only_tidb_1105_with_exact_replica_count_message() {
    for requested in REQUESTED {
        let count = replica_count_error(requested);
        for code in [1105, 8200, 1146, 1142] {
            for message in std::iter::once(count.as_str()).chain(UNRELATED) {
                let skip = code == 1105 && message == count;
                for error in wire_errors(code, message) {
                    assert_eq!(extract_tidb_error_number(&error), Some(code), "{error}");
                    assert_eq!(is_tiflash_unavailable_error(&error), skip, "{error}");
                }
            }
        }
    }
    let timeout = DbErr::Exec(RuntimeErr::SqlxError(SqlxError::PoolTimedOut.into()));
    assert!(!is_tiflash_unavailable_error(&timeout));
}

async fn assert_ddl_error(requested: u8, code: u16, message: &str, skip: bool) {
    for error in wire_errors(code, message) {
        let conn = FakeTiDbConn::new("8.0.11-TiDB-v8.5.8", Err(error), None);
        let result = ensure_tiflash_replica(&conn, "an_events", requested).await;
        if skip {
            assert_eq!(result.unwrap(), TiFlashOutcome::SkippedNoTiFlashNodes);
        } else {
            assert_eq!(extract_tidb_error_number(&result.unwrap_err()), Some(code));
        }
        let sqls = conn.executed.lock().unwrap();
        assert!(sqls.iter().all(|s| !s.contains("CLUSTER_INFO")));
        assert!(sqls.contains(&format!(
            "ALTER TABLE `an_events` SET TIFLASH REPLICA {requested}"
        )));
    }
}

#[tokio::test]
async fn tidb_propagates_unrelated_1105_and_8200_errors() {
    for code in [1105, 8200] {
        for message in UNRELATED {
            assert_ddl_error(1, code, message, false).await;
        }
    }
}

#[tokio::test]
async fn tidb_without_tiflash_nodes_skips_on_error_1105_without_querying_cluster_info() {
    for requested in REQUESTED {
        let count = replica_count_error(requested);
        for code in [1105, 8200, 1146, 1142] {
            assert_ddl_error(requested, code, &count, code == 1105).await;
        }
    }
}

#[tokio::test]
async fn tidb_propagates_non_tiflash_errors() {
    for code in [1146, 1142] {
        for message in UNRELATED {
            assert_ddl_error(1, code, message, false).await;
        }
    }
}

#[tokio::test]
async fn tidb_reads_back_effective_replica_count_from_tiflash_replica_table() {
    for requested in [0, 1, 2, u8::MAX] {
        for actual in [1, 2, u8::MAX] {
            let conn = FakeTiDbConn::new("8.0.11-TiDB-v8.5.8", Ok(()), Some(actual.into()));
            let result = ensure_tiflash_replica(&conn, "an_events", requested).await;
            assert_eq!(
                result.unwrap(),
                TiFlashOutcome::Applied { replicas: actual }
            );
        }
    }
}

#[tokio::test]
async fn tidb_zero_replica_accepts_empty_readback_and_nonzero_rejects_empty_readback() {
    for requested in [0, 1, 2, u8::MAX] {
        for actual in [None, Some(-1), Some(0)] {
            let conn = FakeTiDbConn::new("8.0.11-TiDB-v8.5.8", Ok(()), actual);
            let result = ensure_tiflash_replica(&conn, "an_events", requested).await;
            if requested == 0 && actual != Some(-1) {
                assert_eq!(result.unwrap(), TiFlashOutcome::Applied { replicas: 0 });
            } else {
                assert!(result.is_err(), "{requested} / {actual:?}");
            }
        }
    }
}

#[tokio::test]
async fn plain_mysql_skips_as_unsupported_dialect() {
    let conn = FakeTiDbConn::new("8.0.36", Ok(()), Some(1));
    let outcome = ensure_tiflash_replica(&conn, "an_events", 1).await.unwrap();
    assert_eq!(outcome, TiFlashOutcome::SkippedUnsupportedDialect);
}

#[tokio::test]
async fn replica_readback_rejects_negative_counts_and_never_wraps() {
    for requested in [0, 1, u8::MAX] {
        for actual in [i64::MIN, -1, 256, 257, 65536, i64::MAX] {
            let conn = FakeTiDbConn::new("8.0.11-TiDB-v8.5.8", Ok(()), Some(actual));
            let result = ensure_tiflash_replica(&conn, "events", requested).await;
            if actual < 0 {
                let error = result.unwrap_err();
                assert!(error.to_string().contains(&actual.to_string()), "{error}");
            } else {
                assert_eq!(
                    result.unwrap(),
                    TiFlashOutcome::Applied { replicas: u8::MAX }
                );
            }
            let sql = conn.executed.lock().unwrap();
            assert_eq!(sql.len(), 3);
            assert!(sql[0].contains("VERSION()"));
            assert_eq!(
                sql[1],
                format!("ALTER TABLE `events` SET TIFLASH REPLICA {requested}")
            );
            assert!(sql[2].contains("information_schema.tiflash_replica"));
        }
    }
}

#[tokio::test]
async fn only_decimal_replica_counts_allow_a_missing_node_result() {
    let mut samples = vec![("12", "2", true)];
    for invalid in ["", "-1", "+1", " 1", "三", "0x", "1.0", "12件", "0 1"] {
        samples.extend([(invalid, "2", false), ("12", invalid, false)]);
    }
    for (requested, available, valid) in samples {
        let message = format!(
            "the tiflash replica count: {requested} should be less than the total tiflash server count: {available}"
        );
        for code in [1105, 8200] {
            for error in wire_errors(code, &message) {
                let expected = error.to_string();
                let conn = FakeTiDbConn::new("8.0.11-TiDB-v8.5.8", Err(error), Some(12));
                let result = ensure_tiflash_replica(&conn, "events", 12).await;
                if code == 1105 && valid {
                    assert_eq!(result.unwrap(), TiFlashOutcome::SkippedNoTiFlashNodes);
                } else {
                    let Err(error) = result else {
                        panic!("应透传 {code} {expected}")
                    };
                    assert_eq!(error.to_string(), expected);
                }
                assert_eq!(conn.executed.lock().unwrap().len(), 2);
            }
        }
    }
}

const SCHEMA_CHANGED: &str = "Information schema is changed during the execution of the statement";

async fn alter_after_schema_changed(
    masked: usize,
    then: Result<(), DbErr>,
) -> (Result<TiFlashOutcome, DbErr>, usize) {
    let conn = FakeTiDbConn::new("8.0.11-TiDB-v8.5.8", Ok(()), Some(1));
    let errors = (0..masked)
        .map(|_| {
            Err(db_exec_err(
                Some("8028".to_string()),
                SCHEMA_CHANGED.to_string(),
            ))
        })
        .chain([then])
        .collect();
    *conn.alter_results.lock().unwrap() = errors;
    let result = ensure_tiflash_replica(&conn, "events", 1).await;
    let sqls = conn.executed.lock().unwrap();
    let alters = sqls.iter().filter(|s| s.starts_with("ALTER TABLE")).count();
    (result, alters)
}

#[tokio::test]
async fn schema_changed_error_is_reissued_until_the_real_result_shows() {
    for masked in 1..=4 {
        let count = db_exec_err(Some("1105".to_string()), replica_count_error(1));
        let (result, alters) = alter_after_schema_changed(masked, Err(count)).await;
        assert_eq!(result.unwrap(), TiFlashOutcome::SkippedNoTiFlashNodes);
        assert_eq!(alters, masked + 1);

        let (result, alters) = alter_after_schema_changed(masked, Ok(())).await;
        assert_eq!(result.unwrap(), TiFlashOutcome::Applied { replicas: 1 });
        assert_eq!(alters, masked + 1);

        let denied = db_exec_err(Some("1142".to_string()), "ALTER command denied".to_string());
        let (result, alters) = alter_after_schema_changed(masked, Err(denied)).await;
        assert_eq!(extract_tidb_error_number(&result.unwrap_err()), Some(1142));
        assert_eq!(alters, masked + 1);
    }
}

#[tokio::test]
async fn persistent_schema_changed_error_is_returned_after_five_attempts() {
    let (result, alters) = alter_after_schema_changed(5, Ok(())).await;
    assert_eq!(extract_tidb_error_number(&result.unwrap_err()), Some(8028));
    assert_eq!(alters, 5);
}
