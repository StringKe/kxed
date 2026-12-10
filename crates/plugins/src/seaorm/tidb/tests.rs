use super::{
    create_table_with_options, ensure_tiflash_replica, render_create_table, ColumnCommentExt,
    RangePartition, TiDbTableOptions, TiFlashOutcome,
};
use kxed_core::audit::SqlDialect;
use sea_orm::sea_query::{Alias, ColumnDef, Index, Table};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};

fn sample_events_table(dialect: SqlDialect) -> sea_orm::sea_query::TableCreateStatement {
    let mut id_col = ColumnDef::new(Alias::new("id"));
    id_col
        .big_integer()
        .not_null()
        .primary_key()
        .comment_for_dialect(dialect, "雪花主键");

    let mut created_col = ColumnDef::new(Alias::new("created_at"));
    created_col
        .big_integer()
        .not_null()
        .comment_for_dialect(dialect, "事件时间戳（毫秒）");

    Table::create()
        .table(Alias::new("an_events"))
        .if_not_exists()
        .col(&mut id_col)
        .col(&mut created_col)
        .to_owned()
}

fn full_options() -> TiDbTableOptions {
    TiDbTableOptions::new()
        .with_charset_utf8mb4()
        .with_nonclustered_pk()
        .with_shard_row_id_bits(4)
        .with_pre_split_regions(4)
        .with_ttl("created_at", "180 DAY")
        .with_range_partition(
            "created_at",
            &[
                RangePartition::less_than("p_202601", "1769904000000"),
                RangePartition::less_than("p_202602", "1772323200000"),
                RangePartition::max_value("p_max"),
            ],
        )
        .with_table_comment("分析事件明细表（高并发写入）")
}

#[test]
fn tidb_renders_full_native_ddl_with_nonclustered_shard_ttl_comment_and_range_partition() {
    let stmt = sample_events_table(SqlDialect::TiDb);
    let sql = render_create_table(&stmt, SqlDialect::TiDb, &full_options()).unwrap();
    assert!(
        sql.contains("PRIMARY KEY /*T![clustered_index] NONCLUSTERED */"),
        "{sql}"
    );
    assert!(
        sql.contains("ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"),
        "{sql}"
    );
    assert!(sql.contains("SHARD_ROW_ID_BITS = 4"), "{sql}");
    assert!(sql.contains("PRE_SPLIT_REGIONS = 4"), "{sql}");
    assert!(
        sql.contains(
            "/*T![ttl] TTL = `created_at` + INTERVAL 180 DAY */ /*T![ttl] TTL_ENABLE = 'ON' */"
        ),
        "{sql}"
    );
    assert!(
        sql.contains("COMMENT = '分析事件明细表（高并发写入）'"),
        "{sql}"
    );
    assert!(sql.contains("COMMENT '雪花主键'"), "{sql}");
    assert!(
        sql.ends_with(
            "PARTITION BY RANGE (created_at) (PARTITION `p_202601` VALUES LESS THAN (1769904000000), PARTITION `p_202602` VALUES LESS THAN (1772323200000), PARTITION `p_max` VALUES LESS THAN MAXVALUE)"
        ),
        "{sql}"
    );
}

#[test]
fn tidb_injects_nonclustered_after_table_level_composite_primary_key() {
    let stmt = Table::create()
        .table(Alias::new("an_daily_rollups"))
        .if_not_exists()
        .col(ColumnDef::new(Alias::new("id")).big_integer().not_null())
        .col(
            ColumnDef::new(Alias::new("day_key"))
                .integer()
                .not_null(),
        )
        .primary_key(
            Index::create()
                .col(Alias::new("id"))
                .col(Alias::new("day_key")),
        )
        .to_owned();
    let opts = TiDbTableOptions::new()
        .with_nonclustered_pk()
        .with_shard_row_id_bits(4);
    let sql = render_create_table(&stmt, SqlDialect::TiDb, &opts).unwrap();
    assert!(
        sql.contains("PRIMARY KEY (`id`, `day_key`) /*T![clustered_index] NONCLUSTERED */"),
        "{sql}"
    );
}

#[test]
fn mysql_keeps_standard_options_and_strips_tidb_only_extensions() {
    let stmt = sample_events_table(SqlDialect::MySql);
    let sql = render_create_table(&stmt, SqlDialect::MySql, &full_options()).unwrap();
    assert!(!sql.contains("NONCLUSTERED"), "{sql}");
    assert!(!sql.contains("SHARD_ROW_ID_BITS"), "{sql}");
    assert!(!sql.contains("PRE_SPLIT_REGIONS"), "{sql}");
    assert!(!sql.contains("TTL"), "{sql}");
    assert!(
        sql.contains("ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"),
        "{sql}"
    );
    assert!(
        sql.contains("COMMENT = '分析事件明细表（高并发写入）'"),
        "{sql}"
    );
    assert!(sql.contains("PARTITION BY RANGE (created_at)"), "{sql}");
}

#[test]
fn sqlite_and_postgres_degrade_safely_without_mysql_or_tidb_clauses() {
    for dialect in [SqlDialect::Sqlite, SqlDialect::Postgres] {
        let stmt = sample_events_table(dialect);
        let sql = render_create_table(&stmt, dialect, &full_options()).unwrap();
        assert!(!sql.contains("ENGINE=InnoDB"), "{dialect:?}: {sql}");
        assert!(!sql.contains("NONCLUSTERED"), "{dialect:?}: {sql}");
        assert!(!sql.contains("SHARD_ROW_ID_BITS"), "{dialect:?}: {sql}");
        assert!(!sql.contains("TTL"), "{dialect:?}: {sql}");
        assert!(!sql.contains("PARTITION BY RANGE"), "{dialect:?}: {sql}");
        assert!(!sql.contains("COMMENT"), "{dialect:?}: {sql}");
    }
}

#[test]
fn options_validation_rejects_invalid_bits_ttl_and_partitions() {
    assert!(TiDbTableOptions::new()
        .with_shard_row_id_bits(16)
        .validate()
        .is_err());
    assert!(TiDbTableOptions::new()
        .with_shard_row_id_bits(2)
        .with_pre_split_regions(4)
        .validate()
        .is_err());
    assert!(TiDbTableOptions::new()
        .with_ttl("created_at", "0 DAY")
        .validate()
        .is_err());
    assert!(TiDbTableOptions::new()
        .with_ttl("created_at; DROP TABLE x", "180 DAY")
        .validate()
        .is_err());
    assert!(TiDbTableOptions::new()
        .with_range_partition("created_at", &[])
        .validate()
        .is_err());
    assert!(TiDbTableOptions::new()
        .with_range_partition(
            "created_at",
            &[
                RangePartition::max_value("p_max"),
                RangePartition::less_than("p_after", "100"),
            ],
        )
        .validate()
        .is_err());
}

#[tokio::test]
async fn sqlite_executes_create_table_with_options_and_skips_tiflash_replica() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let stmt = sample_events_table(SqlDialect::Sqlite);
    create_table_with_options(&db, &stmt, &full_options())
        .await
        .unwrap();

    // 验证表真实创建且可读写
    db.execute_unprepared("INSERT INTO an_events (id, created_at) VALUES (100001, 1769900000000)")
        .await
        .unwrap();
    let row = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT COUNT(*) AS c FROM an_events",
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<i64>("", "c").unwrap(), 1);

    // SQLite 下 ensure_tiflash_replica 安全跳过
    let outcome = ensure_tiflash_replica(&db, "an_events", 1).await.unwrap();
    assert_eq!(outcome, TiFlashOutcome::SkippedUnsupportedDialect);

    // 非法表名即使在 SQLite 下也立即拒绝
    assert!(ensure_tiflash_replica(&db, "an_events; DROP TABLE x", 1)
        .await
        .is_err());
}

#[cfg(feature = "seaorm-migration")]
#[tokio::test]
async fn schema_manager_supports_create_table_with_options_and_ensure_tiflash_replica() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let manager = sea_orm_migration::SchemaManager::new(&db);
    let stmt = sample_events_table(SqlDialect::Sqlite);
    create_table_with_options(&manager, &stmt, &full_options())
        .await
        .unwrap();
    let outcome = ensure_tiflash_replica(&manager, "an_events", 1)
        .await
        .unwrap();
    assert_eq!(outcome, TiFlashOutcome::SkippedUnsupportedDialect);
}

mod tiflash_mock {
    use super::super::tiflash::{extract_tidb_error_number, is_tiflash_unavailable_error};
    use super::super::{ensure_tiflash_replica, TiDbMigrationTarget, TiFlashOutcome};
    use sea_orm::sqlx::error::{DatabaseError, ErrorKind};
    use sea_orm::{
        ConnectionTrait, Database, DbBackend, DbErr, ExecResult, QueryResult, RuntimeErr,
        SqlxError, Statement,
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
            let result = self
                .alter_result
                .lock()
                .unwrap()
                .take()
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
}
